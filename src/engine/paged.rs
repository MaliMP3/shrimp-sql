use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::config::Durability;
use crate::error::{Error, Result};
use crate::storage::codec;
use crate::storage::page::{
    BTree, BTreeConfig, CompactReport, MAGIC as PAGE_MAGIC, MIN_POOL_FRAMES, PAGE_HEADER_LEN,
    compact_btree_to,
};

#[derive(Debug, Clone, PartialEq, Eq)]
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
    tree: Option<BTree>,
    config: PagedDatabaseConfig,
    closed: bool,
    faulted: Option<String>,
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
            .field("faulted", &g.faulted)
            .field("config", &g.config)
            .field("len", &g.tree.as_ref().map(BTree::len))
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
        Ok(Self::from_parts(path, tree, config))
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
        let stored = PagedDatabaseConfig {
            durability: config.durability,
            pool_frames: config.pool_frames,
            btree: tree.config(),
        };
        Ok(Self::from_parts(path, tree, stored))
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

    pub fn config(&self) -> Result<PagedDatabaseConfig> {
        let g = self.lock()?;
        ensure_usable(&g)?;
        Ok(g.config.clone())
    }

    fn from_parts(path: PathBuf, tree: BTree, config: PagedDatabaseConfig) -> Self {
        Self {
            inner: Mutex::new(Inner {
                path,
                tree: Some(tree),
                config,
                closed: false,
                faulted: None,
            }),
        }
    }

    pub fn put(&self, key: &[u8], value: &[u8]) -> Result<()> {
        let g = self.lock()?;
        tree(&g)?.insert(key, value)
    }

    pub fn delete(&self, key: &[u8]) -> Result<bool> {
        let g = self.lock()?;
        tree(&g)?.delete(key)
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let g = self.lock()?;
        tree(&g)?.get(key)
    }

    pub fn scan_prefix(&self, prefix: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let g = self.lock()?;
        tree(&g)?.scan_prefix(prefix)
    }

    pub fn exists(&self, key: &[u8]) -> Result<bool> {
        Ok(self.get(key)?.is_some())
    }

    pub fn len(&self) -> Result<u64> {
        let g = self.lock()?;
        Ok(tree(&g)?.len())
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
        tree(&g)?.flush()
    }

    pub fn validate(&self) -> Result<()> {
        let g = self.lock()?;
        tree(&g)?.validate()
    }

    pub fn compact(&self) -> Result<CompactReport> {
        let mut g = self.lock()?;
        ensure_usable(&g)?;

        let path = g.path.clone();
        let config = g.config.clone();
        let tmp = compact_tmp_path(&path)?;

        tree(&g)?.flush()?;

        if tmp.exists() {
            remove_temp_file(&tmp)?;
        }

        let report = match compact_btree_to(tree(&g)?, &tmp) {
            Ok(report) => report,
            Err(err) => {
                return Err(with_temp_cleanup(err, &tmp));
            }
        };

        let old_tree = g.tree.take();
        drop(old_tree);

        if let Err(rename_err) = rename_replace(&tmp, &path) {
            let cleanup = remove_temp_file(&tmp);
            return match reopen_tree(&path, &config) {
                Ok(tree) => {
                    g.config.btree = tree.config();
                    g.tree = Some(tree);
                    Err(rename_failure_error(rename_err, None, cleanup.err()))
                }
                Err(reopen_err) => {
                    let err = rename_failure_error(rename_err, Some(&reopen_err), cleanup.err());
                    g.faulted = Some(err.to_string());
                    Err(err)
                }
            };
        }

        let parent_sync = if config.durability == Durability::Synchronous {
            sync_parent_directory(&path)
        } else {
            Ok(ParentDirSync::SkippedBuffered)
        };

        match reopen_tree(&path, &config) {
            Ok(tree) => {
                g.config = PagedDatabaseConfig {
                    durability: config.durability,
                    pool_frames: config.pool_frames,
                    btree: tree.config(),
                };
                g.tree = Some(tree);
                match parent_sync {
                    Ok(_) => Ok(report),
                    Err(sync_err) => Err(Error::Io(std::io::Error::other(format!(
                        "compaction renamed {} successfully but parent directory sync \
                         failed (directory entry durability unconfirmed): {sync_err}",
                        path.display()
                    )))),
                }
            }
            Err(reopen_err) => {
                let mut reason = format!(
                    "compaction replaced file at {} but reopen failed: {reopen_err}",
                    path.display()
                );
                if let Err(sync_err) = parent_sync {
                    reason = format!("{reason}; parent directory sync also failed: {sync_err}");
                }
                g.faulted = Some(reason.clone());
                Err(Error::faulted(reason))
            }
        }
    }

    pub fn close(&self) -> Result<()> {
        let mut g = self.lock()?;
        if let Some(reason) = &g.faulted {
            return Err(Error::faulted(reason.clone()));
        }
        if g.closed {
            return Ok(());
        }

        if let Some(tree) = g.tree.as_ref() {
            tree.flush()?;
        }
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
    if let Some(reason) = &inner.faulted {
        return Err(Error::faulted(reason.clone()));
    }
    if inner.closed {
        return Err(Error::Closed);
    }
    if inner.tree.is_none() {
        return Err(Error::faulted("paged database has no open tree"));
    }
    Ok(())
}

fn tree(inner: &Inner) -> Result<&BTree> {
    ensure_usable(inner)?;
    inner
        .tree
        .as_ref()
        .ok_or_else(|| Error::faulted("paged database has no open tree"))
}

fn reopen_tree(path: &Path, config: &PagedDatabaseConfig) -> Result<BTree> {
    #[cfg(test)]
    if test_hooks::force_reopen_fail() {
        return Err(Error::faulted("injected reopen failure after compaction"));
    }
    BTree::open_file(path, config.durability, config.pool_frames)
}

fn compact_tmp_path(src: &Path) -> Result<PathBuf> {
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::invalid_config("compaction source path has no file name"))?;
    Ok(parent.join(format!(".{file_name}.compact-tmp")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParentDirSync {
    #[cfg(unix)]
    Synced,
    #[cfg(not(unix))]
    SkippedUnsupported,
    SkippedBuffered,
}

fn rename_replace(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if test_hooks::force_rename_fail() {
        return Err(std::io::Error::other("injected rename failure"));
    }
    fs::rename(tmp, dest)
}

fn remove_temp_file(tmp: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if test_hooks::force_tmp_cleanup_fail() {
        return Err(std::io::Error::other("injected temp cleanup failure"));
    }
    match fs::remove_file(tmp) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn with_temp_cleanup(primary: Error, tmp: &Path) -> Error {
    match remove_temp_file(tmp) {
        Ok(()) => primary,
        Err(cleanup_err) => append_error_context(
            primary,
            format!("temp cleanup failed ({}): {cleanup_err}", tmp.display()),
        ),
    }
}

fn rename_failure_error(
    rename_err: std::io::Error,
    reopen_err: Option<&Error>,
    cleanup_err: Option<std::io::Error>,
) -> Error {
    if let Some(reopen_err) = reopen_err {
        let mut msg = format!(
            "compaction rename failed: {rename_err}; reopen of original also failed: {reopen_err}"
        );
        if let Some(cleanup_err) = cleanup_err {
            msg = format!("{msg}; temp cleanup failed: {cleanup_err}");
        }
        return Error::faulted(msg);
    }

    let mut io_msg = format!("compaction rename failed: {rename_err}");
    if let Some(cleanup_err) = cleanup_err {
        io_msg = format!("{io_msg}; temp cleanup failed: {cleanup_err}");
        return Error::Io(std::io::Error::new(rename_err.kind(), io_msg));
    }
    Error::Io(rename_err)
}

fn append_error_context(primary: Error, secondary: String) -> Error {
    match primary {
        Error::InvalidHeader { reason } => Error::InvalidHeader {
            reason: format!("{reason}; {secondary}"),
        },
        Error::CorruptRecord { offset, reason } => Error::CorruptRecord {
            offset,
            reason: format!("{reason}; {secondary}"),
        },
        Error::CorruptPage { page_id, reason } => Error::CorruptPage {
            page_id,
            reason: format!("{reason}; {secondary}"),
        },
        Error::InconsistentPageFile { reason } => Error::InconsistentPageFile {
            reason: format!("{reason}; {secondary}"),
        },
        Error::InconsistentFreeList { reason } => Error::InconsistentFreeList {
            reason: format!("{reason}; {secondary}"),
        },
        Error::InvalidPageOp { reason } => Error::InvalidPageOp {
            reason: format!("{reason}; {secondary}"),
        },
        Error::CorruptBTree { reason } => Error::CorruptBTree {
            reason: format!("{reason}; {secondary}"),
        },
        Error::InvalidConfig { reason } => Error::InvalidConfig {
            reason: format!("{reason}; {secondary}"),
        },
        Error::Faulted { reason } => Error::Faulted {
            reason: format!("{reason}; {secondary}"),
        },
        Error::Usage(reason) => Error::Usage(format!("{reason}; {secondary}")),
        Error::Io(err) => Error::Io(std::io::Error::new(
            err.kind(),
            format!("{err}; {secondary}"),
        )),
        Error::UnsupportedVersion { found, supported } => Error::Io(std::io::Error::other(
            format!("unsupported format version {found} (supported {supported}); {secondary}"),
        )),
        Error::KeyTooLarge { size, max } => Error::Io(std::io::Error::other(format!(
            "key too large: {size} bytes (max {max}); {secondary}"
        ))),
        Error::ValueTooLarge { size, max } => Error::Io(std::io::Error::other(format!(
            "value too large: {size} bytes (max {max}); {secondary}"
        ))),
        Error::Closed => Error::Io(std::io::Error::other(format!(
            "database is closed; {secondary}"
        ))),
        Error::Lex {
            message,
            line,
            column,
        } => Error::Lex {
            message: format!("{message}; {secondary}"),
            line,
            column,
        },
        Error::Parse {
            message,
            line,
            column,
        } => Error::Parse {
            message: format!("{message}; {secondary}"),
            line,
            column,
        },
        Error::Semantic {
            message,
            line,
            column,
        } => Error::Semantic {
            message: format!("{message}; {secondary}"),
            line,
            column,
        },
        Error::Plan { message } => Error::Plan {
            message: format!("{message}; {secondary}"),
        },
        Error::Relational { message } => Error::Relational {
            message: format!("{message}; {secondary}"),
        },
        Error::Execute { message } => Error::Execute {
            message: format!("{message}; {secondary}"),
        },
    }
}

fn sync_parent_directory(file_path: &Path) -> Result<ParentDirSync> {
    #[cfg(test)]
    if test_hooks::force_parent_sync_fail() {
        return Err(Error::Io(std::io::Error::other(
            "injected parent directory sync failure",
        )));
    }

    let parent = match file_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };

    #[cfg(unix)]
    {
        let dir = File::open(parent).map_err(Error::Io)?;
        dir.sync_all().map_err(Error::Io)?;
        Ok(ParentDirSync::Synced)
    }

    #[cfg(not(unix))]
    {
        let _ = parent;
        Ok(ParentDirSync::SkippedUnsupported)
    }
}

#[cfg(test)]
mod test_hooks {
    use std::cell::Cell;

    thread_local! {
        static FORCE_REOPEN_FAIL: Cell<bool> = const { Cell::new(false) };
        static FORCE_RENAME_FAIL: Cell<bool> = const { Cell::new(false) };
        static FORCE_PARENT_SYNC_FAIL: Cell<bool> = const { Cell::new(false) };
        static FORCE_TMP_CLEANUP_FAIL: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn force_reopen_fail() -> bool {
        FORCE_REOPEN_FAIL.with(Cell::get)
    }

    pub(super) fn set_force_reopen_fail(value: bool) {
        FORCE_REOPEN_FAIL.with(|c| c.set(value));
    }

    pub(super) fn force_rename_fail() -> bool {
        FORCE_RENAME_FAIL.with(Cell::get)
    }

    pub(super) fn set_force_rename_fail(value: bool) {
        FORCE_RENAME_FAIL.with(|c| c.set(value));
    }

    pub(super) fn force_parent_sync_fail() -> bool {
        FORCE_PARENT_SYNC_FAIL.with(Cell::get)
    }

    pub(super) fn set_force_parent_sync_fail(value: bool) {
        FORCE_PARENT_SYNC_FAIL.with(|c| c.set(value));
    }

    pub(super) fn force_tmp_cleanup_fail() -> bool {
        FORCE_TMP_CLEANUP_FAIL.with(Cell::get)
    }

    pub(super) fn set_force_tmp_cleanup_fail(value: bool) {
        FORCE_TMP_CLEANUP_FAIL.with(|c| c.set(value));
    }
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

    #[test]
    fn create_preserves_full_config() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cfg-create.db");
        let cfg = PagedDatabaseConfig {
            durability: Durability::Synchronous,
            pool_frames: 16,
            btree: BTreeConfig {
                max_key_len: 24,
                max_val_len: 40,
            },
        };
        let db = PagedDatabase::create_with_config(&path, cfg.clone()).unwrap();
        assert_eq!(db.config().unwrap(), cfg);
        assert_eq!(tree_config(&db), cfg.btree);
        db.close().unwrap();
        assert!(matches!(db.config().unwrap_err(), Error::Closed));
    }

    #[test]
    fn open_preserves_runtime_config_and_catalog_btree() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cfg-open.db");
        let create_cfg = PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 12,
            btree: BTreeConfig {
                max_key_len: 20,
                max_val_len: 48,
            },
        };
        {
            let db = PagedDatabase::create_with_config(&path, create_cfg.clone()).unwrap();
            db.put(b"k", b"v").unwrap();
            db.close().unwrap();
        }

        let open_cfg = PagedDatabaseConfig {
            durability: Durability::Synchronous,
            pool_frames: 24,
            btree: BTreeConfig::default_slot(),
        };
        let db = PagedDatabase::open_with_config(&path, open_cfg.clone()).unwrap();
        let stored = db.config().unwrap();
        assert_eq!(stored.durability, open_cfg.durability);
        assert_eq!(stored.pool_frames, open_cfg.pool_frames);
        assert_eq!(stored.btree, create_cfg.btree);
        assert_ne!(stored.btree, open_cfg.btree);
        db.close().unwrap();
    }

    #[test]
    fn open_or_create_preserves_config_on_both_paths() {
        let dir = tempdir().unwrap();
        let fresh = dir.path().join("cfg-ooc-new.db");
        let cfg = PagedDatabaseConfig {
            durability: Durability::Synchronous,
            pool_frames: 20,
            btree: BTreeConfig {
                max_key_len: 16,
                max_val_len: 32,
            },
        };
        {
            let db = PagedDatabase::open_or_create_with_config(&fresh, cfg.clone()).unwrap();
            assert_eq!(db.config().unwrap(), cfg);
            db.put(b"a", b"1").unwrap();
            db.close().unwrap();
        }

        let reopen_cfg = PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 32,
            btree: BTreeConfig::default_slot(),
        };
        let db = PagedDatabase::open_or_create_with_config(&fresh, reopen_cfg.clone()).unwrap();
        let stored = db.config().unwrap();
        assert_eq!(stored.durability, reopen_cfg.durability);
        assert_eq!(stored.pool_frames, reopen_cfg.pool_frames);
        assert_eq!(stored.btree, cfg.btree);
        db.close().unwrap();
    }

    fn tree_config(db: &PagedDatabase) -> BTreeConfig {
        db.inner.lock().unwrap().tree.as_ref().unwrap().config()
    }

    #[test]
    fn compact_preserves_data_and_shrinks_with_free_pages() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-ok.db");
        let cfg = PagedDatabaseConfig {
            durability: Durability::Synchronous,
            pool_frames: 16,
            btree: BTreeConfig {
                max_key_len: 16,
                max_val_len: 16,
            },
        };
        let db = PagedDatabase::create_with_config(&path, cfg.clone()).unwrap();
        for i in 0..40u32 {
            let k = format!("{i:04}");
            db.put(k.as_bytes(), b"v").unwrap();
        }

        {
            let g = db.inner.lock().unwrap();
            let pool = g.tree.as_ref().unwrap().pool();
            let orphan = pool.allocate().unwrap();
            let freeme = pool.allocate().unwrap();
            pool.free(freeme).unwrap();
            assert_ne!(orphan.as_u32(), 0);
        }

        let before_bytes = std::fs::metadata(&path).unwrap().len();
        let before_cfg = db.config().unwrap();
        let report = db.compact().unwrap();

        assert!(report.free_pages >= 1);
        assert_eq!(report.orphans_dropped, 1);
        assert!(report.pages_after < report.pages_before);
        assert_eq!(report.pages_after, report.live_pages + 1);
        assert_eq!(db.len().unwrap(), 40);
        assert_eq!(db.get(b"0007").unwrap(), Some(b"v".to_vec()));
        db.validate().unwrap();

        let after_cfg = db.config().unwrap();
        assert_eq!(after_cfg.durability, before_cfg.durability);
        assert_eq!(after_cfg.pool_frames, before_cfg.pool_frames);
        assert_eq!(after_cfg.btree, before_cfg.btree);
        assert_eq!(after_cfg, cfg);

        let after_bytes = std::fs::metadata(&path).unwrap().len();
        assert!(after_bytes < before_bytes);

        db.close().unwrap();
        let reopened = PagedDatabase::open_with_config(&path, cfg).unwrap();
        assert_eq!(reopened.len().unwrap(), 40);
        assert_eq!(reopened.get(b"0039").unwrap(), Some(b"v".to_vec()));
        reopened.close().unwrap();
    }

    #[test]
    fn compact_on_closed_returns_closed() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-closed.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"a", b"1").unwrap();
        db.close().unwrap();
        assert!(matches!(db.compact().unwrap_err(), Error::Closed));
    }

    #[test]
    fn compact_failure_before_replace_keeps_original() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-corrupt.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"a", b"1").unwrap();
        db.flush().unwrap();

        {
            let g = db.inner.lock().unwrap();
            let tree = g.tree.as_ref().unwrap();
            let root = tree.root();
            let pool = tree.pool();
            pool.fetch_page(root).unwrap();
            let junk = vec![0xFFu8; crate::storage::page::PAGE_PAYLOAD_LEN];
            pool.write_payload(root, &junk).unwrap();
            pool.unpin(root).unwrap();
            pool.flush_page(root).unwrap();
        }

        let before = std::fs::read(&path).unwrap();
        let err = db.compact().unwrap_err();
        assert!(matches!(err, Error::CorruptBTree { .. }), "{err}");
        let after = std::fs::read(&path).unwrap();
        assert_eq!(before, after);
        assert!(!dir.path().join(".compact-corrupt.db.compact-tmp").exists());
    }

    #[test]
    fn compact_reopen_failure_faults_handle() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-fault.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"k", b"v").unwrap();

        test_hooks::set_force_reopen_fail(true);
        let err = db.compact().unwrap_err();
        test_hooks::set_force_reopen_fail(false);

        assert!(matches!(err, Error::Faulted { .. }), "{err}");
        assert!(matches!(db.get(b"k").unwrap_err(), Error::Faulted { .. }));
        assert!(matches!(db.compact().unwrap_err(), Error::Faulted { .. }));
        assert!(matches!(db.close().unwrap_err(), Error::Faulted { .. }));

        let recovered = PagedDatabase::open(&path).unwrap();
        assert_eq!(recovered.get(b"k").unwrap(), Some(b"v".to_vec()));
        recovered.close().unwrap();
    }

    #[test]
    fn compact_rename_and_reopen_failure_returns_combined_faulted() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-both.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"k", b"v").unwrap();

        test_hooks::set_force_rename_fail(true);
        test_hooks::set_force_reopen_fail(true);
        let err = db.compact().unwrap_err();
        test_hooks::set_force_rename_fail(false);
        test_hooks::set_force_reopen_fail(false);

        let msg = err.to_string();
        assert!(matches!(err, Error::Faulted { .. }), "{err}");
        assert!(msg.contains("rename failed"), "{msg}");
        assert!(msg.contains("reopen of original also failed"), "{msg}");
        assert!(matches!(db.get(b"k").unwrap_err(), Error::Faulted { .. }));
    }

    #[test]
    fn compact_rename_failure_with_successful_reopen_returns_io() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-rename.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"k", b"v").unwrap();

        test_hooks::set_force_rename_fail(true);
        let err = db.compact().unwrap_err();
        test_hooks::set_force_rename_fail(false);

        assert!(matches!(err, Error::Io(_)), "{err}");
        assert_eq!(db.get(b"k").unwrap(), Some(b"v".to_vec()));
        db.validate().unwrap();
    }

    #[test]
    fn compact_parent_dir_sync_behavior() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-dirsync.db");
        let cfg = PagedDatabaseConfig::with_durability(Durability::Synchronous);
        let db = PagedDatabase::create_with_config(&path, cfg).unwrap();
        db.put(b"a", b"1").unwrap();

        let outcome = sync_parent_directory(&path).unwrap();
        #[cfg(unix)]
        assert_eq!(outcome, ParentDirSync::Synced);
        #[cfg(not(unix))]
        assert_eq!(outcome, ParentDirSync::SkippedUnsupported);

        let report = db.compact().unwrap();
        assert!(report.pages_after >= 2);
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
    }

    #[test]
    fn compact_parent_dir_sync_failure_keeps_handle_usable() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-dirsync-fail.db");
        let cfg = PagedDatabaseConfig::with_durability(Durability::Synchronous);
        let db = PagedDatabase::create_with_config(&path, cfg).unwrap();
        db.put(b"a", b"1").unwrap();

        test_hooks::set_force_parent_sync_fail(true);
        let err = db.compact().unwrap_err();
        test_hooks::set_force_parent_sync_fail(false);

        let msg = err.to_string();
        assert!(matches!(err, Error::Io(_)), "{err}");
        assert!(!matches!(err, Error::Faulted { .. }));
        assert!(msg.contains("parent directory sync failed"), "{msg}");
        assert!(
            msg.contains("directory entry durability unconfirmed"),
            "{msg}"
        );
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
        db.validate().unwrap();
        assert!(db.inner.lock().unwrap().faulted.is_none());
    }

    #[test]
    fn compact_tmp_cleanup_failure_preserves_primary_io() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-cleanup.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"a", b"1").unwrap();

        test_hooks::set_force_rename_fail(true);
        test_hooks::set_force_tmp_cleanup_fail(true);
        let err = db.compact().unwrap_err();
        test_hooks::set_force_rename_fail(false);
        test_hooks::set_force_tmp_cleanup_fail(false);

        let msg = err.to_string();
        assert!(matches!(err, Error::Io(_)), "{err}");
        assert!(!matches!(err, Error::Faulted { .. }));
        assert!(msg.contains("rename failed"), "{msg}");
        assert!(msg.contains("temp cleanup failed"), "{msg}");
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert!(db.inner.lock().unwrap().faulted.is_none());
    }

    #[test]
    fn compact_to_failure_with_cleanup_failure_keeps_corrupt_btree_variant() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("compact-cleanup-primary.db");
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"a", b"1").unwrap();
        db.flush().unwrap();

        {
            let g = db.inner.lock().unwrap();
            let tree = g.tree.as_ref().unwrap();
            let root = tree.root();
            let pool = tree.pool();
            pool.fetch_page(root).unwrap();
            let junk = vec![0xFFu8; crate::storage::page::PAGE_PAYLOAD_LEN];
            pool.write_payload(root, &junk).unwrap();
            pool.unpin(root).unwrap();
            pool.flush_page(root).unwrap();
        }

        test_hooks::set_force_tmp_cleanup_fail(true);
        let err = db.compact().unwrap_err();
        test_hooks::set_force_tmp_cleanup_fail(false);

        let msg = err.to_string();
        assert!(matches!(err, Error::CorruptBTree { .. }), "{err}");
        assert!(!matches!(err, Error::Faulted { .. }));
        assert!(msg.contains("temp cleanup failed"), "{msg}");
        assert!(db.inner.lock().unwrap().faulted.is_none());
    }
}
