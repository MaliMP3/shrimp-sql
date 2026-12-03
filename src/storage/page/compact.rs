use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Durability;
use crate::error::{Error, Result};
use crate::storage::page::btree::{
    BTree, BTreeConfig, CATALOG_MAGIC, Catalog, FILE_CATALOG_PAGE, MIN_POOL_FRAMES, NODE_MAGIC,
    Node,
};
use crate::storage::page::buffer::BufferPool;
use crate::storage::page::format::PAGE_PAYLOAD_LEN;
use crate::storage::page::id::PageId;
use crate::storage::page::manager::{PageManager, PageManagerConfig};
use crate::storage::page::types::PageType;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactReport {
    pub pages_before: u32,

    pub pages_after: u32,

    pub live_pages: u32,

    pub free_pages: u32,

    pub orphans_dropped: u32,
}

pub fn compact_btree_to(tree: &BTree, dest: &Path) -> Result<CompactReport> {
    tree.compact_to(dest)
}

pub(crate) fn compact_btree_to_locked(
    tree: &BTree,
    g: &crate::storage::page::btree::tree::BTreeState,
    dest: &Path,
) -> Result<CompactReport> {
    tree.validate_with_state(g)?;
    tree.pool().flush_all()?;

    let catalog_page = BTree::catalog_page_locked(g);
    let pool = tree.pool();

    let (pages_before, free_pages, free_set) = pool.with_manager_mut(|m| -> Result<_> {
        let pages_before = m.page_count()?;
        let free = m.free_list_pages()?;
        let free_set: HashSet<u32> = free.iter().map(|p| p.as_u32()).collect();
        Ok((pages_before, free.len() as u32, free_set))
    })?;

    let reachable = collect_reachable(pool, catalog_page)?;
    for &id in &reachable {
        if free_set.contains(&id.as_u32()) {
            return Err(Error::CorruptBTree {
                reason: format!("reachable page {id} is also on the free list"),
            });
        }
    }

    let mut orphans_dropped = 0u32;
    pool.with_manager_mut(|m| -> Result<()> {
        for pid in 1..pages_before {
            let id = PageId(pid);
            if free_set.contains(&pid) || reachable.iter().any(|r| r.as_u32() == pid) {
                continue;
            }
            match m.page_type(id)? {
                PageType::RawData => orphans_dropped += 1,
                PageType::Free => {
                    return Err(Error::InconsistentFreeList {
                        reason: format!("page {id} is Free but not on the free list"),
                    });
                }
                PageType::Superblock => {
                    return Err(Error::InconsistentPageFile {
                        reason: format!("unexpected Superblock type at page {id}"),
                    });
                }
            }
        }
        Ok(())
    })?;

    let mut remap: HashMap<u32, u32> = HashMap::new();
    remap.insert(catalog_page.as_u32(), FILE_CATALOG_PAGE.as_u32());
    let mut next_new = 2u32;
    for id in &reachable {
        if id.as_u32() == catalog_page.as_u32() {
            continue;
        }
        remap.insert(id.as_u32(), next_new);
        next_new = next_new
            .checked_add(1)
            .ok_or_else(|| Error::InvalidPageOp {
                reason: "page id overflow during compaction remap".into(),
            })?;
    }
    let live_pages = remap.len() as u32;
    let pages_after = live_pages
        .checked_add(1)
        .ok_or_else(|| Error::InvalidPageOp {
            reason: "compacted page_count overflow".into(),
        })?;

    let mut by_new: Vec<(u32, u32)> = remap.iter().map(|(&o, &n)| (n, o)).collect();
    by_new.sort_by_key(|(n, _)| *n);

    if dest.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("compaction destination already exists: {}", dest.display()),
        )));
    }

    let durability = Durability::Synchronous;
    let mut dest_mgr = PageManager::create(dest, PageManagerConfig::with_durability(durability))?;

    let cfg = read_catalog_config(pool, catalog_page)?;

    for (new_id, old_id) in by_new {
        let allocated = dest_mgr.allocate()?;
        if allocated.as_u32() != new_id {
            return Err(Error::InvalidPageOp {
                reason: format!(
                    "compaction allocate returned {allocated}, expected PageId({new_id})"
                ),
            });
        }
        let mut payload = vec![0u8; PAGE_PAYLOAD_LEN];
        pool.with_manager_mut(|m| {
            let ty = m.read_payload(PageId(old_id), &mut payload)?;
            if ty != PageType::RawData {
                return Err(Error::CorruptBTree {
                    reason: format!("live page {old_id} is {ty:?}, expected RawData"),
                });
            }
            Ok(())
        })?;
        let remapped = remap_payload(&payload, &remap, &cfg)?;
        dest_mgr.write_payload(allocated, &remapped)?;
    }

    dest_mgr.flush()?;
    dest_mgr.close()?;

    let check = BTree::open_file(dest, Durability::Buffered, MIN_POOL_FRAMES.max(8))?;
    check.validate()?;
    if check.catalog_page() != FILE_CATALOG_PAGE {
        return Err(Error::CorruptBTree {
            reason: "compacted catalog is not at page 1".into(),
        });
    }

    Ok(CompactReport {
        pages_before,
        pages_after,
        live_pages,
        free_pages,
        orphans_dropped,
    })
}

pub fn compact_btree_file(src: &Path, pool_frames: usize) -> Result<CompactReport> {
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = PathBuf::from(parent);
    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::invalid_config("compaction source path has no file name"))?;
    tmp.push(format!(".{file_name}.compact-tmp"));
    if tmp.exists() {
        fs::remove_file(&tmp)?;
    }

    let tree = BTree::open_file(src, Durability::Buffered, pool_frames.max(MIN_POOL_FRAMES))?;
    let report = match compact_btree_to(&tree, &tmp) {
        Ok(r) => r,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };

    drop(tree);

    fs::rename(&tmp, src).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        Error::Io(e)
    })?;

    let check = BTree::open_file(src, Durability::Buffered, pool_frames.max(MIN_POOL_FRAMES))?;
    check.validate()?;
    Ok(report)
}

fn read_catalog_config(pool: &BufferPool, catalog_page: PageId) -> Result<BTreeConfig> {
    let mut payload = vec![0u8; PAGE_PAYLOAD_LEN];
    pool.fetch_page(catalog_page)?;
    pool.read_payload(catalog_page, &mut payload)?;
    pool.unpin(catalog_page)?;
    Ok(Catalog::decode(&payload)?.config)
}

fn collect_reachable(pool: &BufferPool, catalog_page: PageId) -> Result<Vec<PageId>> {
    let mut payload = vec![0u8; PAGE_PAYLOAD_LEN];
    pool.fetch_page(catalog_page)?;
    pool.read_payload(catalog_page, &mut payload)?;
    pool.unpin(catalog_page)?;
    let catalog = Catalog::decode(&payload)?;
    let cfg = catalog.config;

    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    ordered.push(catalog_page);
    seen.insert(catalog_page.as_u32());

    let mut q = VecDeque::new();
    q.push_back(catalog.root);
    while let Some(id) = q.pop_front() {
        if id.as_u32() == 0 || id == PageId::SUPERBLOCK {
            return Err(Error::CorruptBTree {
                reason: format!("invalid page id {id} while collecting reachable set"),
            });
        }
        if !seen.insert(id.as_u32()) {
            continue;
        }
        ordered.push(id);

        pool.fetch_page(id)?;
        pool.read_payload(id, &mut payload)?;
        pool.unpin(id)?;
        let node = Node::decode(&payload, &cfg)?;
        match node {
            Node::Leaf { right_sibling, .. } => {
                if right_sibling.as_u32() != 0 {
                    q.push_back(right_sibling);
                }
            }
            Node::Internal {
                leftmost_child,
                entries,
                ..
            } => {
                q.push_back(leftmost_child);
                for ent in entries {
                    q.push_back(ent.child);
                }
            }
        }
    }
    Ok(ordered)
}

fn remap_payload(payload: &[u8], remap: &HashMap<u32, u32>, cfg: &BTreeConfig) -> Result<Vec<u8>> {
    let mut out = payload.to_vec();
    if payload.len() < 8 {
        return Err(Error::CorruptBTree {
            reason: "payload too short to remap".into(),
        });
    }
    if &payload[0..8] == CATALOG_MAGIC {
        let mut cat = Catalog::decode(payload)?;
        cat.root = map_id(cat.root, remap)?;
        cat.encode(&mut out)?;
        return Ok(out);
    }
    if &payload[0..4] == NODE_MAGIC {
        let mut node = Node::decode(payload, cfg)?;
        match &mut node {
            Node::Leaf { right_sibling, .. } => {
                if right_sibling.as_u32() != 0 {
                    *right_sibling = map_id(*right_sibling, remap)?;
                }
            }
            Node::Internal {
                leftmost_child,
                entries,
                ..
            } => {
                *leftmost_child = map_id(*leftmost_child, remap)?;
                for ent in entries.iter_mut() {
                    ent.child = map_id(ent.child, remap)?;
                }
            }
        }
        node.encode(&mut out, cfg)?;
        return Ok(out);
    }
    Err(Error::CorruptBTree {
        reason: "live page is neither catalog nor b-tree node".into(),
    })
}

fn map_id(id: PageId, remap: &HashMap<u32, u32>) -> Result<PageId> {
    remap
        .get(&id.as_u32())
        .copied()
        .map(PageId)
        .ok_or_else(|| Error::CorruptBTree {
            reason: format!("no remap entry for page {id}"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::page::buffer::BufferPoolConfig;
    use crate::storage::page::format::PAGE_SIZE;
    use crate::storage::page::io::{MemPagedFile, PagedIo};
    use crate::storage::page::superblock::Superblock;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn tiny_cfg() -> BTreeConfig {
        BTreeConfig {
            max_key_len: 8,
            max_val_len: 8,
        }
    }

    fn mem_tree() -> BTree {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        let manager = PageManager::from_io(
            PathBuf::from("mem://compact"),
            Box::new(mem),
            PageManagerConfig::with_durability(Durability::Buffered),
        )
        .unwrap();
        let pool = Arc::new(BufferPool::new(manager, BufferPoolConfig::with_capacity(8)).unwrap());
        BTree::create(pool, tiny_cfg()).unwrap()
    }

    #[test]
    fn compact_to_drops_free_and_orphans_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.db");
        let dest = dir.path().join("dest.db");

        let tree = BTree::create_file(&src, Durability::Buffered, tiny_cfg(), 8).unwrap();
        for i in 0..25 {
            let k = format!("{i:04}");
            tree.insert(k.as_bytes(), b"v").unwrap();
        }

        let orphan = tree.pool().allocate().unwrap();
        let freeme = tree.pool().allocate().unwrap();
        tree.pool().free(freeme).unwrap();
        let before = tree.pool().with_manager_mut(|m| m.page_count().unwrap());
        assert!(before > 3);
        assert_ne!(orphan.as_u32(), 0);

        let report = compact_btree_to(&tree, &dest).unwrap();
        assert_eq!(report.pages_before, before);
        assert!(report.free_pages >= 1);
        assert_eq!(report.orphans_dropped, 1);
        assert!(report.pages_after < report.pages_before);
        assert_eq!(report.pages_after, report.live_pages + 1);

        let opened = BTree::open_file(&dest, Durability::Buffered, 8).unwrap();
        assert_eq!(opened.len(), 25);
        assert_eq!(opened.get(b"0007").unwrap(), Some(b"v".to_vec()));
        opened.validate().unwrap();
        assert_eq!(
            opened
                .pool()
                .with_manager_mut(|m| m.free_list_head().unwrap()),
            0
        );
    }

    #[test]
    fn compact_file_replaces_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tree.db");
        {
            let tree = BTree::create_file(&path, Durability::Buffered, tiny_cfg(), 8).unwrap();
            for i in 0..15 {
                tree.insert(format!("k{i:02}").as_bytes(), b"x").unwrap();
            }
            let extra = tree.pool().allocate().unwrap();
            tree.pool().free(extra).unwrap();
            tree.flush().unwrap();
        }
        let report = compact_btree_file(&path, 8).unwrap();
        assert!(report.free_pages >= 1);
        let tree = BTree::open_file(&path, Durability::Buffered, 8).unwrap();
        assert_eq!(tree.len(), 15);
        tree.validate().unwrap();
    }

    #[test]
    fn compact_requires_validation() {
        let tree = mem_tree();
        tree.insert(b"a", b"1").unwrap();
        let root = tree.root();
        tree.pool().fetch_page(root).unwrap();
        let junk = vec![0xFFu8; PAGE_PAYLOAD_LEN];
        tree.pool().write_payload(root, &junk).unwrap();
        tree.pool().unpin(root).unwrap();
        tree.pool().flush_page(root).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out.db");
        let err = compact_btree_to(&tree, &dest).unwrap_err();
        assert!(matches!(err, Error::CorruptBTree { .. }));
        assert!(!dest.exists());
    }
}
