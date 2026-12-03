use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::config::Durability;
use crate::error::{Error, Result};
use crate::storage::codec;
use crate::storage::page::{
    BTree, BTreeConfig, MAGIC as PAGE_MAGIC, MIN_POOL_FRAMES, PAGE_HEADER_LEN,
};

#[derive(Debug, Clone)]
pub struct PagedDatabaseConfig {
    pub durability: Durability,

    pub pool_frames: usize,

    pub btree: BTreeConfig,
}

impl Default for PagedDatabaseConfig {
    fn default() -> Self {
        Self {
            durability: Durability::Buffered,
            pool_frames: 64,
            btree: BTreeConfig::default_slot(),
        }
    }
}

impl PagedDatabaseConfig {
    pub fn with_durability(durability: Durability) -> Self {
        Self {
            durability,
            ..Self::default()
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.pool_frames < MIN_POOL_FRAMES {
            return Err(Error::invalid_config(format!(
                "pool_frames {} < minimum {MIN_POOL_FRAMES}",
                self.pool_frames
            )));
        }
        self.btree.validate()?;
        Ok(())
    }
}

struct Inner {
    path: PathBuf,
    tree: BTree,
    closed: bool,
}

pub struct PagedDatabase {
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for PagedDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Ok(g) = self.inner.lock() else {
            return f.write_str("PagedDatabase { <poisoned> }");
        };
        f.debug_struct("PagedDatabase")
            .field("path", &g.path)
            .field("closed", &g.closed)
            .field("len", &g.tree.len())
            .finish_non_exhaustive()
    }
}

impl PagedDatabase {
    pub fn create<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::create_with_config(path, PagedDatabaseConfig::default())
    }

    pub fn create_with_config<P: AsRef<Path>>(
        path: P,
        config: PagedDatabaseConfig,
    ) -> Result<Self> {
        config.validate()?;
        let path = path.as_ref().to_path_buf();
        let tree = BTree::create_file(&path, config.durability, config.btree, config.pool_frames)?;
        Ok(Self {
            inner: Mutex::new(Inner {
                path,
                tree,
                closed: false,
            }),
        })
    }

    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::open_with_config(path, PagedDatabaseConfig::default())
    }

    pub fn open_with_config<P: AsRef<Path>>(path: P, config: PagedDatabaseConfig) -> Result<Self> {
        if config.pool_frames < MIN_POOL_FRAMES {
            return Err(Error::invalid_config(format!(
                "pool_frames {} < minimum {MIN_POOL_FRAMES}",
                config.pool_frames
            )));
        }
        let path = path.as_ref().to_path_buf();
        reject_if_not_paged(&path)?;
        let tree = BTree::open_file(&path, config.durability, config.pool_frames)?;
        Ok(Self {
            inner: Mutex::new(Inner {
                path,
                tree,
                closed: false,
            }),
        })
    }

    pub fn open_or_create<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::open_or_create_with_config(path, PagedDatabaseConfig::default())
    }

    pub fn open_or_create_with_config<P: AsRef<Path>>(
        path: P,
        config: PagedDatabaseConfig,
    ) -> Result<Self> {
        config.validate()?;
        let path_ref = path.as_ref();
        if path_ref.exists() {
            Self::open_with_config(path_ref, config)
        } else {
            Self::create_with_config(path_ref, config)
        }
    }

    pub fn put(&self, key: &[u8], value: &[u8]) -> Result<()> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        g.tree.insert(key, value)
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        g.tree.get(key)
    }

    pub fn exists(&self, key: &[u8]) -> Result<bool> {
        Ok(self.get(key)?.is_some())
    }

    pub fn len(&self) -> Result<u64> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        Ok(g.tree.len())
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    pub fn path(&self) -> Result<PathBuf> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        Ok(g.path.clone())
    }

    pub fn flush(&self) -> Result<()> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        g.tree.flush()
    }

    pub fn validate(&self) -> Result<()> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        g.tree.validate()
    }

    pub fn close(&self) -> Result<()> {
        let mut g = self.lock()?;
        if g.closed {
            return Ok(());
        }

        g.tree.flush()?;
        g.closed = true;
        Ok(())
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>> {
        self.inner
            .lock()
            .map_err(|_| Error::faulted("paged database mutex poisoned"))
    }
}

fn ensure_usable(inner: &Inner) -> Result<()> {
    if inner.closed {
        return Err(Error::Closed);
    }
    Ok(())
}

fn classify_database_file(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let need = PAGE_HEADER_LEN + PAGE_MAGIC.len();
    let mut buf = vec![0u8; need];
    let n = file.read(&mut buf)?;
    if n >= codec::MAGIC.len() && &buf[..codec::MAGIC.len()] == codec::MAGIC.as_slice() {
        return Err(Error::InvalidHeader {
            reason: "file is a ShrimpSQL v1 append-only database (SHRIMPSQ); \
                     use Database::open — PagedDatabase does not migrate v1 files"
                .into(),
        });
    }
    if n >= need
        && &buf[PAGE_HEADER_LEN..PAGE_HEADER_LEN + PAGE_MAGIC.len()] == PAGE_MAGIC.as_slice()
    {
        return Ok(());
    }
    Err(Error::InvalidHeader {
        reason: format!(
            "unrecognized database file (read {n} bytes); expected paged SHRPAGE \
             after the page header, or got a non-v1/non-paged file"
        ),
    })
}

fn reject_if_not_paged(path: &Path) -> Result<()> {
    classify_database_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use tempfile::tempdir;

    #[test]
    fn put_get_exists_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p.db");
        let db = PagedDatabase::create(&path).unwrap();
        assert!(db.is_empty().unwrap());
        db.put(b"a", b"1").unwrap();
        db.put(b"b", b"2").unwrap();
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert!(db.exists(b"b").unwrap());
        assert!(!db.exists(b"z").unwrap());
        db.put(b"a", b"11").unwrap();
        assert_eq!(db.get(b"a").unwrap(), Some(b"11".to_vec()));
        assert_eq!(db.len().unwrap(), 2);
        db.validate().unwrap();
        db.close().unwrap();
        assert!(matches!(db.get(b"a").unwrap_err(), Error::Closed));
    }

    #[test]
    fn reopen_persists() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("re.db");
        {
            let db = PagedDatabase::create(&path).unwrap();
            db.put(b"k", b"v").unwrap();
            db.flush().unwrap();
            db.close().unwrap();
        }
        let db = PagedDatabase::open(&path).unwrap();
        assert_eq!(db.get(b"k").unwrap(), Some(b"v".to_vec()));
        db.close().unwrap();
    }

    #[test]
    fn open_v1_rejects_without_changing_bytes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("v1.db");
        {
            let db = Database::open(&path).unwrap();
            db.set(b"x", b"y").unwrap();
            db.close().unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let err = PagedDatabase::open(&path).unwrap_err();
        assert!(matches!(err, Error::InvalidHeader { .. }), "{err}");
        let after = std::fs::read(&path).unwrap();
        assert_eq!(before, after, "v1 file bytes must be unchanged");

        let err = PagedDatabase::open_or_create(&path).unwrap_err();
        assert!(matches!(err, Error::InvalidHeader { .. }));
        let after2 = std::fs::read(&path).unwrap();
        assert_eq!(before, after2);
    }

    #[test]
    fn close_sync_failure_keeps_handle_open_if_flush_fails() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("c.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"a", b"1").unwrap();
        db.close().unwrap();
        db.close().unwrap();
        assert!(matches!(db.put(b"b", b"2").unwrap_err(), Error::Closed));
        assert!(matches!(db.flush().unwrap_err(), Error::Closed));
    }
}
