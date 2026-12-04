use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::config::Durability;
use crate::error::{Error, Result};
use crate::storage::page::btree::catalog::Catalog;
use crate::storage::page::btree::node::{
    BTreeConfig, InternalEntry, LeafEntry, Node, child_index_for_key, cmp_keys, lower_bound_leaf,
};
use crate::storage::page::buffer::{BufferPool, BufferPoolConfig};
use crate::storage::page::format::PAGE_PAYLOAD_LEN;
use crate::storage::page::id::PageId;
use crate::storage::page::manager::{PageManager, PageManagerConfig};

pub const FILE_CATALOG_PAGE: PageId = PageId(1);

pub const MIN_POOL_FRAMES: usize = 4;

pub(crate) struct BTreeState {
    catalog_page: PageId,
    catalog: Catalog,
}

pub struct BTree {
    pool: Arc<BufferPool>,
    state: Mutex<BTreeState>,
}

impl fmt::Debug for BTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Ok(g) = self.state.lock() else {
            return f.write_str("BTree { <poisoned> }");
        };
        f.debug_struct("BTree")
            .field("catalog_page", &g.catalog_page)
            .field("root", &g.catalog.root)
            .field("height", &g.catalog.height)
            .field("entry_count", &g.catalog.entry_count)
            .field("config", &g.catalog.config)
            .finish_non_exhaustive()
    }
}

impl BTree {
    pub fn create(pool: Arc<BufferPool>, config: BTreeConfig) -> Result<Self> {
        config.validate()?;
        if pool.capacity() < MIN_POOL_FRAMES {
            return Err(Error::invalid_config(format!(
                "buffer pool capacity {} < minimum {MIN_POOL_FRAMES} for b-tree splits",
                pool.capacity()
            )));
        }

        let catalog_page = pool.allocate()?;
        let root = pool.allocate()?;

        let leaf = Node::empty_leaf();
        write_node(&pool, root, &leaf, &config)?;

        let catalog = Catalog {
            root,
            height: 1,
            config,
            entry_count: 0,
        };
        write_catalog(&pool, catalog_page, &catalog)?;
        pool.flush_all()?;

        Ok(Self {
            pool,
            state: Mutex::new(BTreeState {
                catalog_page,
                catalog,
            }),
        })
    }

    pub fn open(pool: Arc<BufferPool>, catalog_page: PageId) -> Result<Self> {
        if pool.capacity() < MIN_POOL_FRAMES {
            return Err(Error::invalid_config(format!(
                "buffer pool capacity {} < minimum {MIN_POOL_FRAMES} for b-tree splits",
                pool.capacity()
            )));
        }
        let catalog = read_catalog(&pool, catalog_page)?;
        let tree = Self {
            pool,
            state: Mutex::new(BTreeState {
                catalog_page,
                catalog,
            }),
        };
        tree.validate()?;
        Ok(tree)
    }

    pub fn create_file<P: AsRef<Path>>(
        path: P,
        durability: Durability,
        btree_cfg: BTreeConfig,
        pool_frames: usize,
    ) -> Result<Self> {
        let manager = PageManager::create(path, PageManagerConfig::with_durability(durability))?;
        let pool = Arc::new(BufferPool::new(
            manager,
            BufferPoolConfig::with_capacity(pool_frames),
        )?);
        let tree = Self::create(pool, btree_cfg)?;
        let catalog_page = tree.state.lock().unwrap().catalog_page;
        if catalog_page != FILE_CATALOG_PAGE {
            return Err(Error::InvalidPageOp {
                reason: format!(
                    "expected catalog at {FILE_CATALOG_PAGE}, got {catalog_page} \
                     (file was not empty / first allocate)"
                ),
            });
        }
        Ok(tree)
    }

    pub fn open_file<P: AsRef<Path>>(
        path: P,
        durability: Durability,
        pool_frames: usize,
    ) -> Result<Self> {
        let manager = PageManager::open(path, PageManagerConfig::with_durability(durability))?;
        let pool = Arc::new(BufferPool::new(
            manager,
            BufferPoolConfig::with_capacity(pool_frames),
        )?);
        Self::open(pool, FILE_CATALOG_PAGE)
    }

    pub fn catalog_page(&self) -> PageId {
        self.state.lock().unwrap().catalog_page
    }

    pub fn root(&self) -> PageId {
        self.state.lock().unwrap().catalog.root
    }

    pub fn pool(&self) -> &Arc<BufferPool> {
        &self.pool
    }

    pub fn config(&self) -> BTreeConfig {
        self.state.lock().unwrap().catalog.config
    }

    pub fn len(&self) -> u64 {
        self.state.lock().unwrap().catalog.entry_count
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.check_key(key)?;
        let g = self.state.lock().unwrap();
        let leaf_id = self.find_leaf(&g, key)?;
        let node = read_node(&self.pool, leaf_id, &g.catalog.config)?;
        match node {
            Node::Leaf { entries, .. } => {
                let i = lower_bound_leaf(&entries, key);
                if i < entries.len() && cmp_keys(&entries[i].key, key).is_eq() {
                    Ok(Some(entries[i].value.clone()))
                } else {
                    Ok(None)
                }
            }
            Node::Internal { .. } => Err(Error::CorruptBTree {
                reason: format!("find_leaf returned internal page {leaf_id}"),
            }),
        }
    }

    pub fn scan_prefix(&self, prefix: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let g = self.state.lock().unwrap();
        let cfg = g.catalog.config;
        let mut leaf_id = self.find_leaf(&g, prefix)?;
        let mut out = Vec::new();
        let mut first_leaf = true;

        loop {
            let node = read_node(&self.pool, leaf_id, &cfg)?;
            let (entries, right_sibling) = match node {
                Node::Leaf {
                    entries,
                    right_sibling,
                } => (entries, right_sibling),
                Node::Internal { .. } => {
                    return Err(Error::CorruptBTree {
                        reason: format!("scan_prefix expected leaf, got internal {leaf_id}"),
                    });
                }
            };

            let start = if first_leaf {
                first_leaf = false;
                lower_bound_leaf(&entries, prefix)
            } else {
                0
            };

            for ent in entries.iter().skip(start) {
                if prefix.is_empty() || ent.key.starts_with(prefix) {
                    out.push((ent.key.clone(), ent.value.clone()));
                } else {
                    return Ok(out);
                }
            }

            if right_sibling.as_u32() == 0 {
                break;
            }
            leaf_id = right_sibling;
        }

        Ok(out)
    }

    pub fn insert(&self, key: &[u8], value: &[u8]) -> Result<()> {
        self.check_key(key)?;
        self.check_val(value)?;
        let mut g = self.state.lock().unwrap();
        let catalog_snap = g.catalog.clone();

        let result = (|| {
            let path = self.find_path(&g, key)?;
            let leaf_id = *path.last().expect("path includes root");
            let mut leaf = read_node(&self.pool, leaf_id, &g.catalog.config)?;
            let Node::Leaf {
                ref mut entries,
                right_sibling,
            } = leaf
            else {
                return Err(Error::CorruptBTree {
                    reason: format!("path leaf {leaf_id} is not a leaf"),
                });
            };

            let i = lower_bound_leaf(entries, key);
            if i < entries.len() && cmp_keys(&entries[i].key, key).is_eq() {
                entries[i].value = value.to_vec();
                let node = Node::Leaf {
                    entries: entries.clone(),
                    right_sibling,
                };
                write_node(&self.pool, leaf_id, &node, &g.catalog.config)?;
                self.pool.flush_all()?;
                return Ok(());
            }

            let entry = LeafEntry {
                key: key.to_vec(),
                value: value.to_vec(),
            };
            if entries.len() < g.catalog.config.leaf_capacity() {
                entries.insert(i, entry);
                let node = Node::Leaf {
                    entries: entries.clone(),
                    right_sibling,
                };
                write_node(&self.pool, leaf_id, &node, &g.catalog.config)?;
                g.catalog.entry_count =
                    g.catalog
                        .entry_count
                        .checked_add(1)
                        .ok_or_else(|| Error::InvalidPageOp {
                            reason: "b-tree entry_count overflow".into(),
                        })?;
                write_catalog(&self.pool, g.catalog_page, &g.catalog)?;
                self.pool.flush_all()?;
                return Ok(());
            }

            entries.insert(i, entry);
            let mid = entries.len() / 2;
            let right_entries: Vec<LeafEntry> = entries.drain(mid..).collect();
            let promote = right_entries[0].key.clone();
            let old_right = right_sibling;

            let right_id = self.pool.allocate().map_err(map_alloc_err)?;
            let left_node = Node::Leaf {
                entries: entries.clone(),
                right_sibling: right_id,
            };
            let right_node = Node::Leaf {
                entries: right_entries,
                right_sibling: old_right,
            };

            write_node(&self.pool, right_id, &right_node, &g.catalog.config)?;
            if let Err(e) = self.insert_into_parent(&mut g, &path, promote, right_id) {
                let _ = self.pool.free(right_id);
                return Err(e);
            }
            write_node(&self.pool, leaf_id, &left_node, &g.catalog.config)?;

            g.catalog.entry_count =
                g.catalog
                    .entry_count
                    .checked_add(1)
                    .ok_or_else(|| Error::InvalidPageOp {
                        reason: "b-tree entry_count overflow".into(),
                    })?;
            write_catalog(&self.pool, g.catalog_page, &g.catalog)?;
            self.pool.flush_all()?;
            Ok(())
        })();

        if result.is_err() {
            g.catalog = catalog_snap;
        }
        result
    }

    pub fn delete(&self, key: &[u8]) -> Result<bool> {
        self.check_key(key)?;
        let mut g = self.state.lock().unwrap();
        let catalog_snap = g.catalog.clone();

        let result = (|| {
            let path = self.find_path(&g, key)?;
            let leaf_id = *path.last().expect("path includes root");
            let mut leaf = read_node(&self.pool, leaf_id, &g.catalog.config)?;
            let Node::Leaf {
                ref mut entries,
                right_sibling,
            } = leaf
            else {
                return Err(Error::CorruptBTree {
                    reason: format!("path leaf {leaf_id} is not a leaf"),
                });
            };

            let i = lower_bound_leaf(entries, key);
            if i >= entries.len() || !cmp_keys(&entries[i].key, key).is_eq() {
                return Ok(false);
            }
            entries.remove(i);
            let node = Node::Leaf {
                entries: entries.clone(),
                right_sibling,
            };
            write_node(&self.pool, leaf_id, &node, &g.catalog.config)?;
            g.catalog.entry_count = g.catalog.entry_count.saturating_sub(1);
            write_catalog(&self.pool, g.catalog_page, &g.catalog)?;
            self.pool.flush_all()?;
            Ok(true)
        })();

        if result.is_err() {
            g.catalog = catalog_snap;
        }
        result
    }

    pub fn flush(&self) -> Result<()> {
        let _g = self.state.lock().unwrap();
        self.pool.flush_all()
    }

    pub fn compact_to(&self, dest: &Path) -> Result<crate::storage::page::compact::CompactReport> {
        let g = self.state.lock().unwrap();
        crate::storage::page::compact::compact_btree_to_locked(self, &g, dest)
    }

    pub fn validate(&self) -> Result<()> {
        let g = self.state.lock().unwrap();
        self.validate_with_state(&g)
    }

    pub(crate) fn validate_with_state(&self, g: &BTreeState) -> Result<()> {
        let cfg = g.catalog.config;
        let root = g.catalog.root;
        let expected_height = g.catalog.height;
        let mut seen = HashSet::new();
        let mut leaf_count_keys = 0u64;
        self.validate_node(
            g,
            root,
            None,
            None,
            1,
            expected_height,
            &mut seen,
            &mut leaf_count_keys,
            &cfg,
        )?;
        if leaf_count_keys != g.catalog.entry_count {
            return Err(Error::CorruptBTree {
                reason: format!(
                    "catalog entry_count {} != scanned leaf keys {leaf_count_keys}",
                    g.catalog.entry_count
                ),
            });
        }

        let free = self.pool.with_manager_mut(|m| m.free_list_pages())?;
        for id in free {
            if seen.contains(&id.as_u32()) {
                return Err(Error::CorruptBTree {
                    reason: format!("page {id} is both reachable and on the free list"),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn catalog_page_locked(g: &BTreeState) -> PageId {
        g.catalog_page
    }

    fn check_key(&self, key: &[u8]) -> Result<()> {
        let g = self.state.lock().unwrap();
        if key.is_empty() {
            return Err(Error::InvalidPageOp {
                reason: "b-tree key must be non-empty".into(),
            });
        }
        if key.len() > g.catalog.config.max_key_len as usize {
            return Err(Error::KeyTooLarge {
                size: key.len(),
                max: g.catalog.config.max_key_len as usize,
            });
        }
        Ok(())
    }

    fn check_val(&self, value: &[u8]) -> Result<()> {
        let g = self.state.lock().unwrap();
        if value.len() > g.catalog.config.max_val_len as usize {
            return Err(Error::ValueTooLarge {
                size: value.len(),
                max: g.catalog.config.max_val_len as usize,
            });
        }
        Ok(())
    }

    fn find_leaf(&self, g: &BTreeState, key: &[u8]) -> Result<PageId> {
        let path = self.find_path(g, key)?;
        Ok(*path.last().expect("non-empty path"))
    }

    fn find_path(&self, g: &BTreeState, key: &[u8]) -> Result<Vec<PageId>> {
        let mut path = Vec::with_capacity(g.catalog.height as usize);
        let mut current = g.catalog.root;
        let cfg = &g.catalog.config;
        for depth in 1..=g.catalog.height {
            path.push(current);
            let node = read_node(&self.pool, current, cfg)?;
            match node {
                Node::Leaf { .. } => {
                    if depth != g.catalog.height {
                        return Err(Error::CorruptBTree {
                            reason: format!(
                                "leaf found at depth {depth}, height {}",
                                g.catalog.height
                            ),
                        });
                    }
                    return Ok(path);
                }
                Node::Internal {
                    leftmost_child,
                    entries,
                    ..
                } => {
                    if depth == g.catalog.height {
                        return Err(Error::CorruptBTree {
                            reason: "internal node at leaf depth".into(),
                        });
                    }
                    current = child_index_for_key(leftmost_child, &entries, key);
                }
            }
        }
        Err(Error::CorruptBTree {
            reason: "find_path exhausted height without a leaf".into(),
        })
    }

    fn insert_into_parent(
        &self,
        g: &mut BTreeState,
        path: &[PageId],
        key: Vec<u8>,
        right_child: PageId,
    ) -> Result<()> {
        if path.len() == 1 {
            let left = path[0];
            let new_root = self.pool.allocate().map_err(map_alloc_err)?;
            let node = Node::Internal {
                leftmost_child: left,
                entries: vec![InternalEntry {
                    key,
                    child: right_child,
                }],
                right_sibling: PageId(0),
            };
            write_node(&self.pool, new_root, &node, &g.catalog.config)?;
            g.catalog.root = new_root;
            g.catalog.height =
                g.catalog
                    .height
                    .checked_add(1)
                    .ok_or_else(|| Error::InvalidPageOp {
                        reason: "b-tree height overflow".into(),
                    })?;
            return Ok(());
        }

        let parent_id = path[path.len() - 2];
        let mut parent = read_node(&self.pool, parent_id, &g.catalog.config)?;
        let Node::Internal {
            leftmost_child,
            ref mut entries,
            right_sibling,
        } = parent
        else {
            return Err(Error::CorruptBTree {
                reason: format!("parent {parent_id} is not internal"),
            });
        };

        let i = entries.partition_point(|e| cmp_keys(&e.key, &key) == std::cmp::Ordering::Less);
        let ent = InternalEntry {
            key: key.clone(),
            child: right_child,
        };

        if entries.len() < g.catalog.config.internal_capacity() {
            entries.insert(i, ent);
            let node = Node::Internal {
                leftmost_child,
                entries: entries.clone(),
                right_sibling,
            };
            write_node(&self.pool, parent_id, &node, &g.catalog.config)?;
            return Ok(());
        }

        entries.insert(i, ent);

        let mid = entries.len() / 2;
        let promote_ent = entries.remove(mid);
        let right_entries: Vec<InternalEntry> = entries.drain(mid..).collect();
        let right_leftmost = promote_ent.child;
        let promote_key = promote_ent.key;

        let right_id = self.pool.allocate().map_err(map_alloc_err)?;
        let left_node = Node::Internal {
            leftmost_child,
            entries: entries.clone(),
            right_sibling: PageId(0),
        };
        let right_node = Node::Internal {
            leftmost_child: right_leftmost,
            entries: right_entries,
            right_sibling: PageId(0),
        };

        write_node(&self.pool, right_id, &right_node, &g.catalog.config)?;
        let parent_path = &path[..path.len() - 1];
        if let Err(e) = self.insert_into_parent(g, parent_path, promote_key, right_id) {
            let _ = self.pool.free(right_id);
            return Err(e);
        }
        write_node(&self.pool, parent_id, &left_node, &g.catalog.config)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_node(
        &self,
        g: &BTreeState,
        id: PageId,
        min_key: Option<&[u8]>,
        max_key: Option<&[u8]>,
        depth: u32,
        expected_height: u32,
        seen: &mut HashSet<u32>,
        leaf_keys: &mut u64,
        cfg: &BTreeConfig,
    ) -> Result<()> {
        if id.as_u32() == 0 || id == PageId::SUPERBLOCK || id == g.catalog_page {
            return Err(Error::CorruptBTree {
                reason: format!("invalid tree page id {id}"),
            });
        }
        if !seen.insert(id.as_u32()) {
            return Err(Error::CorruptBTree {
                reason: format!("cycle or duplicate page {id}"),
            });
        }

        let node = read_node(&self.pool, id, cfg)?;
        match node {
            Node::Leaf { entries, .. } => {
                if depth != expected_height {
                    return Err(Error::CorruptBTree {
                        reason: format!(
                            "leaf {id} at depth {depth}, expected height {expected_height}"
                        ),
                    });
                }
                let mut prev: Option<&[u8]> = None;
                for ent in &entries {
                    if let Some(p) = prev
                        && cmp_keys(p, &ent.key) != std::cmp::Ordering::Less
                    {
                        return Err(Error::CorruptBTree {
                            reason: format!("leaf {id} keys not strictly increasing"),
                        });
                    }
                    if let Some(lo) = min_key
                        && cmp_keys(&ent.key, lo) == std::cmp::Ordering::Less
                    {
                        return Err(Error::CorruptBTree {
                            reason: format!("leaf {id} key below lower bound"),
                        });
                    }
                    if let Some(hi) = max_key
                        && cmp_keys(&ent.key, hi) != std::cmp::Ordering::Less
                    {
                        return Err(Error::CorruptBTree {
                            reason: format!("leaf {id} key not below upper bound"),
                        });
                    }
                    prev = Some(&ent.key);
                    *leaf_keys += 1;
                }
                Ok(())
            }
            Node::Internal {
                leftmost_child,
                entries,
                ..
            } => {
                if depth >= expected_height {
                    return Err(Error::CorruptBTree {
                        reason: format!("internal {id} at depth {depth} >= height"),
                    });
                }
                if entries.is_empty() {
                    return Err(Error::CorruptBTree {
                        reason: format!("internal {id} has no separators"),
                    });
                }
                let mut prev_key: Option<&[u8]> = None;
                for ent in &entries {
                    if let Some(p) = prev_key
                        && cmp_keys(p, &ent.key) != std::cmp::Ordering::Less
                    {
                        return Err(Error::CorruptBTree {
                            reason: format!("internal {id} separators not increasing"),
                        });
                    }
                    if let Some(lo) = min_key
                        && cmp_keys(&ent.key, lo) == std::cmp::Ordering::Less
                    {
                        return Err(Error::CorruptBTree {
                            reason: format!("internal {id} separator below bound"),
                        });
                    }
                    if let Some(hi) = max_key
                        && cmp_keys(&ent.key, hi) != std::cmp::Ordering::Less
                    {
                        return Err(Error::CorruptBTree {
                            reason: format!("internal {id} separator not below bound"),
                        });
                    }
                    prev_key = Some(&ent.key);
                }

                let first_upper = Some(entries[0].key.as_slice());
                self.validate_node(
                    g,
                    leftmost_child,
                    min_key,
                    first_upper,
                    depth + 1,
                    expected_height,
                    seen,
                    leaf_keys,
                    cfg,
                )?;
                for (i, ent) in entries.iter().enumerate() {
                    let upper = if i + 1 < entries.len() {
                        Some(entries[i + 1].key.as_slice())
                    } else {
                        max_key
                    };
                    self.validate_node(
                        g,
                        ent.child,
                        Some(ent.key.as_slice()),
                        upper,
                        depth + 1,
                        expected_height,
                        seen,
                        leaf_keys,
                        cfg,
                    )?;
                }
                Ok(())
            }
        }
    }
}

fn map_alloc_err(e: Error) -> Error {
    match e {
        Error::InvalidPageOp { reason } => Error::InvalidPageOp {
            reason: format!("b-tree could not allocate a page (pool/manager limit): {reason}"),
        },
        other => other,
    }
}

fn read_payload(pool: &BufferPool, id: PageId) -> Result<Vec<u8>> {
    pool.fetch_page(id)?;
    let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
    let result = pool.read_payload(id, &mut buf);
    pool.unpin(id)?;
    result?;
    Ok(buf)
}

fn write_payload(pool: &BufferPool, id: PageId, payload: &[u8]) -> Result<()> {
    pool.fetch_page(id)?;
    let result = pool.write_payload(id, payload);
    pool.unpin(id)?;
    result
}

fn read_node(pool: &BufferPool, id: PageId, cfg: &BTreeConfig) -> Result<Node> {
    let buf = read_payload(pool, id)?;
    Node::decode(&buf, cfg)
}

fn write_node(pool: &BufferPool, id: PageId, node: &Node, cfg: &BTreeConfig) -> Result<()> {
    let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
    node.encode(&mut buf, cfg)?;
    write_payload(pool, id, &buf)
}

fn read_catalog(pool: &BufferPool, id: PageId) -> Result<Catalog> {
    let buf = read_payload(pool, id)?;
    Catalog::decode(&buf)
}

fn write_catalog(pool: &BufferPool, id: PageId, catalog: &Catalog) -> Result<()> {
    let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
    catalog.encode(&mut buf)?;
    write_payload(pool, id, &buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::page::format::PAGE_SIZE;
    use crate::storage::page::io::{MemPagedFile, PagedIo};
    use crate::storage::page::superblock::Superblock;
    use std::path::PathBuf;
    use std::thread;

    fn mem_pool(frames: usize) -> Arc<BufferPool> {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        let manager = PageManager::from_io(
            PathBuf::from("mem://btree"),
            Box::new(mem),
            PageManagerConfig::with_durability(Durability::Buffered),
        )
        .unwrap();
        Arc::new(BufferPool::new(manager, BufferPoolConfig::with_capacity(frames)).unwrap())
    }

    fn tiny_cfg() -> BTreeConfig {
        BTreeConfig {
            max_key_len: 8,
            max_val_len: 8,
        }
    }

    #[test]
    fn insert_get_update_ordered() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        assert!(tree.is_empty());
        tree.insert(b"b", b"2").unwrap();
        tree.insert(b"a", b"1").unwrap();
        tree.insert(b"c", b"3").unwrap();
        tree.insert(b"b", b"22").unwrap();
        assert_eq!(tree.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert_eq!(tree.get(b"b").unwrap(), Some(b"22".to_vec()));
        assert_eq!(tree.get(b"c").unwrap(), Some(b"3".to_vec()));
        assert_eq!(tree.get(b"z").unwrap(), None);
        assert_eq!(tree.len(), 3);
        tree.validate().unwrap();
    }

    #[test]
    fn delete_leaf_entry() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        tree.insert(b"a", b"1").unwrap();
        tree.insert(b"b", b"2").unwrap();
        tree.insert(b"c", b"3").unwrap();
        assert!(tree.delete(b"b").unwrap());
        assert!(!tree.delete(b"b").unwrap());
        assert_eq!(tree.get(b"b").unwrap(), None);
        assert_eq!(tree.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert_eq!(tree.get(b"c").unwrap(), Some(b"3".to_vec()));
        assert_eq!(tree.len(), 2);
        tree.validate().unwrap();
    }

    #[test]
    fn splits_and_height_grow() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        let cap = tiny_cfg().leaf_capacity();
        for i in 0..(cap * 3 + 2) {
            let key = format!("{i:04}");
            let val = format!("v{i}");
            tree.insert(key.as_bytes(), val.as_bytes()).unwrap();
        }
        assert!(tree.root().as_u32() > 2 || tree.state.lock().unwrap().catalog.height > 1);
        assert!(tree.state.lock().unwrap().catalog.height >= 2);
        for i in 0..(cap * 3 + 2) {
            let key = format!("{i:04}");
            let val = format!("v{i}");
            assert_eq!(tree.get(key.as_bytes()).unwrap(), Some(val.into_bytes()));
        }
        tree.validate().unwrap();
    }

    #[test]
    fn rejects_oversized_key_value() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        let err = tree.insert(&[0u8; 9], b"x").unwrap_err();
        assert!(matches!(err, Error::KeyTooLarge { .. }));
        let err = tree.insert(b"k", &[0u8; 9]).unwrap_err();
        assert!(matches!(err, Error::ValueTooLarge { .. }));
    }

    #[test]
    fn rejects_tiny_pool() {
        let err = BTree::create(mem_pool(2), tiny_cfg()).unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { .. }));
    }

    #[test]
    fn file_persist_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tree.db");
        {
            let tree = BTree::create_file(&path, Durability::Buffered, tiny_cfg(), 8).unwrap();
            for i in 0..40 {
                let k = format!("k{i:02}");
                tree.insert(k.as_bytes(), b"v").unwrap();
            }
            tree.flush().unwrap();
        }
        let tree = BTree::open_file(&path, Durability::Buffered, 8).unwrap();
        assert_eq!(tree.len(), 40);
        assert_eq!(tree.get(b"k07").unwrap(), Some(b"v".to_vec()));
        tree.validate().unwrap();
    }

    #[test]
    fn corruption_detected_on_validate() {
        let pool = mem_pool(8);
        let tree = BTree::create(Arc::clone(&pool), tiny_cfg()).unwrap();
        tree.insert(b"a", b"1").unwrap();
        let root = tree.root();

        pool.fetch_page(root).unwrap();
        let buf = vec![0xAAu8; PAGE_PAYLOAD_LEN];
        pool.write_payload(root, &buf).unwrap();
        pool.unpin(root).unwrap();
        pool.flush_page(root).unwrap();
        let err = tree.validate().unwrap_err();
        assert!(matches!(err, Error::CorruptBTree { .. }));
        let err = tree.get(b"a").unwrap_err();
        assert!(matches!(err, Error::CorruptBTree { .. }));
    }

    #[test]
    fn scan_prefix_empty_returns_all_in_order() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        tree.insert(b"c", b"3").unwrap();
        tree.insert(b"a", b"1").unwrap();
        tree.insert(b"b", b"2").unwrap();
        let rows = tree.scan_prefix(b"").unwrap();
        assert_eq!(
            rows,
            vec![
                (b"a".to_vec(), b"1".to_vec()),
                (b"b".to_vec(), b"2".to_vec()),
                (b"c".to_vec(), b"3".to_vec()),
            ]
        );
    }

    #[test]
    fn scan_prefix_partial_and_none() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        for k in [b"aa" as &[u8], b"ab", b"ba", b"bb", b"ca"] {
            tree.insert(k, b"v").unwrap();
        }
        let rows = tree.scan_prefix(b"a").unwrap();
        assert_eq!(
            rows.iter().map(|(k, _)| k.as_slice()).collect::<Vec<_>>(),
            vec![b"aa".as_slice(), b"ab"]
        );
        assert!(tree.scan_prefix(b"z").unwrap().is_empty());
        assert!(tree.scan_prefix(b"abc").unwrap().is_empty());
    }

    #[test]
    fn scan_prefix_stops_between_keys() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        tree.insert(b"apple", b"1").unwrap();
        tree.insert(b"apricot", b"2").unwrap();
        tree.insert(b"banana", b"3").unwrap();
        let rows = tree.scan_prefix(b"ap").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, b"apple");
        assert_eq!(rows[1].0, b"apricot");
    }

    #[test]
    fn scan_prefix_across_multiple_leaves() {
        let tree = BTree::create(mem_pool(8), tiny_cfg()).unwrap();
        let cap = tiny_cfg().leaf_capacity();
        let n = cap * 4 + 3;
        for i in 0..n {
            let key = format!("{i:04}");
            tree.insert(key.as_bytes(), b"v").unwrap();
        }
        assert!(tree.state.lock().unwrap().catalog.height >= 2);
        let rows = tree.scan_prefix(b"00").unwrap();
        assert!(!rows.is_empty());
        for (k, _) in &rows {
            assert!(k.starts_with(b"00"), "{k:?}");
        }
        for w in rows.windows(2) {
            assert!(w[0].0 < w[1].0);
        }
        let all = tree.scan_prefix(b"").unwrap();
        assert_eq!(all.len(), n);
        tree.validate().unwrap();
    }

    #[test]
    fn concurrent_inserts_and_gets() {
        let tree = Arc::new(BTree::create(mem_pool(16), tiny_cfg()).unwrap());
        let mut handles = Vec::new();
        for t in 0..4 {
            let tree = Arc::clone(&tree);
            handles.push(thread::spawn(move || {
                for i in 0..30 {
                    let k = format!("t{t}-{i:02}");
                    tree.insert(k.as_bytes(), b"x").unwrap();
                    assert_eq!(tree.get(k.as_bytes()).unwrap(), Some(b"x".to_vec()));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(tree.len(), 120);
        tree.validate().unwrap();
    }
}
