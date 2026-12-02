//! Public [`Database`] API: open, CRUD, scan, and flush.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::config::{DatabaseConfig, Durability};
use crate::error::{Error, Result};
use crate::index::MemoryIndex;
use crate::storage::codec::{self, RECORD_PREFIX_SIZE, decode_record_body, decode_record_prefix};
use crate::storage::file::DatabaseFile;
use crate::storage::record::{Record, RecordPosition};
use crate::storage::recovery;

/// Shared mutable engine state protected by a mutex for single-process safety.
#[derive(Debug)]
struct Inner {
    path: PathBuf,
    file: DatabaseFile,
    index: MemoryIndex,
    config: DatabaseConfig,
    closed: bool,
    /// Set when a write fails and rolling the file back also fails.
    faulted: Option<String>,
}

/// Append-only key-value database handle.
///
/// # Concurrency
///
/// Safe for concurrent use within a **single process** via an internal mutex.
/// Opening the same file from multiple processes is unsupported and may
/// corrupt the database.
///
/// # Closing
///
/// [`Database::close`] attempts `sync_all`. On success the handle is marked
/// closed and further calls return [`Error::Closed`]. On sync failure the
/// handle stays open so the caller can retry; it is not marked closed.
/// Closing an already-closed handle is a no-op success.
///
/// # Faulted state
///
/// If a write fails and rolling the file back cannot be completed (truncate
/// fails, or a required post-truncate sync fails under
/// [`Durability::Synchronous`]), the handle enters a faulted state.
/// Subsequent operations return [`Error::Faulted`] until the process discards
/// the handle and reopens the file (reopen runs recovery).
///
/// # Rollback durability
///
/// On write failure the engine truncates back to the pre-write length and does
/// **not** update the index. Under [`Durability::Synchronous`], that truncate
/// is followed by `sync_data` before the rollback is treated as successful.
/// Under [`Durability::Buffered`], truncate success is enough for the in-process
/// view; the truncation itself is not force-synced (same honesty as normal
/// buffered writes). Neither policy claims absolute hardware durability.
#[derive(Debug)]
pub struct Database {
    inner: Mutex<Inner>,
}

impl Database {
    /// Open an existing database or create a new one at `path`.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::open_with_config(path, DatabaseConfig::default())
    }

    /// Open or create a database with an explicit configuration.
    pub fn open_with_config<P: AsRef<Path>>(path: P, config: DatabaseConfig) -> Result<Self> {
        config.validate()?;
        let path = path.as_ref().to_path_buf();
        let mut file = DatabaseFile::open_or_create(&path)?;
        let report = recovery::recover(&mut file, &config)?;

        Ok(Self {
            inner: Mutex::new(Inner {
                path,
                file,
                index: report.index,
                config,
                closed: false,
                faulted: None,
            }),
        })
    }

    /// Build a database around an existing file handle (unit tests).
    #[cfg(test)]
    pub(crate) fn from_parts(
        path: PathBuf,
        mut file: DatabaseFile,
        config: DatabaseConfig,
    ) -> Result<Self> {
        config.validate()?;
        let report = recovery::recover(&mut file, &config)?;
        Ok(Self {
            inner: Mutex::new(Inner {
                path,
                file,
                index: report.index,
                config,
                closed: false,
                faulted: None,
            }),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner>> {
        self.inner
            .lock()
            .map_err(|_| Error::Usage("database mutex poisoned".into()))
    }

    /// Insert or update `key` with `value`.
    pub fn set(&self, key: &[u8], value: &[u8]) -> Result<()> {
        let mut inner = self.lock()?;
        Self::ensure_usable(&inner)?;
        Self::check_sizes(&inner.config, key, value)?;

        let record = Record::put(key.to_vec(), value.to_vec());
        let position = Self::append_record(&mut inner, &record)?;
        // Index is updated only after durability steps succeed.
        inner.index.insert(key.to_vec(), position);
        Ok(())
    }

    /// Fetch the current value for `key`, if any.
    pub fn get(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut inner = self.lock()?;
        Self::ensure_usable(&inner)?;

        let Some(pos) = inner.index.get(key).copied() else {
            return Ok(None);
        };

        let value = Self::read_value_at(&mut inner, pos)?;
        Ok(Some(value))
    }

    /// Return true if `key` is currently live.
    pub fn exists(&self, key: &[u8]) -> Result<bool> {
        let inner = self.lock()?;
        Self::ensure_usable(&inner)?;
        Ok(inner.index.contains_key(key))
    }

    /// Delete `key`. Idempotent: deleting a missing key succeeds.
    pub fn delete(&self, key: &[u8]) -> Result<()> {
        let mut inner = self.lock()?;
        Self::ensure_usable(&inner)?;
        Self::check_sizes(&inner.config, key, &[])?;

        if !inner.index.contains_key(key) {
            return Ok(());
        }

        let record = Record::delete(key.to_vec());
        Self::append_record(&mut inner, &record)?;
        inner.index.remove(key);
        Ok(())
    }

    /// Iterate all live key/value pairs.
    ///
    /// Order is unspecified (HashMap iteration order).
    pub fn scan(&self) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut inner = self.lock()?;
        Self::ensure_usable(&inner)?;

        let entries: Vec<(Vec<u8>, RecordPosition)> =
            inner.index.iter().map(|(k, p)| (k.clone(), *p)).collect();

        let mut out = Vec::with_capacity(entries.len());
        for (key, pos) in entries {
            let value = Self::read_value_at(&mut inner, pos)?;
            out.push((key, value));
        }
        Ok(out)
    }

    /// Flush pending OS buffers for this database file.
    ///
    /// This is not an absolute guarantee against hardware failure.
    pub fn flush(&self) -> Result<()> {
        let mut inner = self.lock()?;
        Self::ensure_usable(&inner)?;
        inner.file.sync_all()?;
        Ok(())
    }

    /// Path of the underlying database file.
    pub fn path(&self) -> Result<PathBuf> {
        let inner = self.lock()?;
        Self::ensure_usable(&inner)?;
        Ok(inner.path.clone())
    }

    /// Number of live keys currently in the index.
    pub fn len(&self) -> Result<usize> {
        let inner = self.lock()?;
        Self::ensure_usable(&inner)?;
        Ok(inner.index.len())
    }

    /// Whether the index contains no live keys.
    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// Close the database after a best-effort full sync.
    ///
    /// On sync success the handle is marked closed. On sync failure the handle
    /// remains open and the error is returned. Already-closed handles succeed.
    pub fn close(&self) -> Result<()> {
        let mut inner = self.lock()?;
        if let Some(reason) = &inner.faulted {
            return Err(Error::faulted(reason.clone()));
        }
        if inner.closed {
            return Ok(());
        }
        inner.file.sync_all()?;
        inner.closed = true;
        Ok(())
    }

    fn ensure_usable(inner: &Inner) -> Result<()> {
        if let Some(reason) = &inner.faulted {
            return Err(Error::faulted(reason.clone()));
        }
        if inner.closed {
            return Err(Error::Closed);
        }
        Ok(())
    }

    fn check_sizes(config: &DatabaseConfig, key: &[u8], value: &[u8]) -> Result<()> {
        if key.len() > config.max_key_len as usize {
            return Err(Error::KeyTooLarge {
                size: key.len(),
                max: config.max_key_len as usize,
            });
        }
        if value.len() > config.max_value_len as usize {
            return Err(Error::ValueTooLarge {
                size: value.len(),
                max: config.max_value_len as usize,
            });
        }
        Ok(())
    }

    /// Append a record. Index updates happen only in the caller after this
    /// returns `Ok`, which means append (+ sync when required) succeeded.
    fn append_record(inner: &mut Inner, record: &Record) -> Result<RecordPosition> {
        let start = inner.file.len()?;
        let bytes = codec::encode_record(record)?;

        match inner.file.append(&bytes) {
            Ok(offset) => {
                debug_assert_eq!(offset, start);
                if inner.config.durability == Durability::Synchronous
                    && let Err(sync_err) = inner.file.sync_data()
                {
                    return Err(Self::rollback_or_fault(inner, start, sync_err));
                }
                Ok(RecordPosition {
                    offset,
                    key_len: record.key.len() as u32,
                    value_len: record.value.len() as u32,
                })
            }
            Err(append_err) => Err(Self::rollback_or_fault(inner, start, append_err)),
        }
    }

    /// Restore the file to `start` after a failed write.
    ///
    /// Always attempts `truncate(start)`. Under [`Durability::Synchronous`],
    /// also requires a successful `sync_data` before treating the rollback as
    /// confirmed. Truncate or required sync failure marks the handle faulted
    /// and returns [`Error::Faulted`], preserving both the original write error
    /// and the rollback error in the diagnostic message.
    ///
    /// A successful rollback returns `original` so the caller still sees the
    /// write failure; the index is left unchanged by design.
    fn rollback_or_fault(inner: &mut Inner, start: u64, original: Error) -> Error {
        if let Err(truncate_err) = inner.file.truncate(start) {
            return Self::fault_after_rollback(inner, &original, "truncate", &truncate_err);
        }

        if inner.config.durability == Durability::Synchronous
            && let Err(sync_err) = inner.file.sync_data()
        {
            return Self::fault_after_rollback(inner, &original, "sync after truncate", &sync_err);
        }

        original
    }

    fn fault_after_rollback(
        inner: &mut Inner,
        original: &Error,
        step: &str,
        rollback_err: &Error,
    ) -> Error {
        let reason = format!("write failed ({original}); rollback {step} failed ({rollback_err})");
        inner.faulted = Some(reason.clone());
        Error::faulted(reason)
    }

    fn read_value_at(inner: &mut Inner, pos: RecordPosition) -> Result<Vec<u8>> {
        let mut prefix_buf = [0u8; RECORD_PREFIX_SIZE as usize];
        inner.file.read_at(pos.offset, &mut prefix_buf)?;
        let prefix = decode_record_prefix(&prefix_buf, pos.offset)?;

        let body_len = (prefix.key_len as usize)
            .checked_add(prefix.value_len as usize)
            .and_then(|n| n.checked_add(4))
            .ok_or_else(|| Error::CorruptRecord {
                offset: pos.offset,
                reason: "record body length overflow".into(),
            })?;

        let mut body = vec![0u8; body_len];
        inner
            .file
            .read_at(pos.offset + RECORD_PREFIX_SIZE, &mut body)?;
        let record = decode_record_body(pos.offset, prefix, &body)?;
        Ok(record.value)
    }
}

#[cfg(test)]
mod hardening_tests {
    use super::*;
    use crate::storage::codec::{encode_header, encode_record};
    use std::path::PathBuf;

    fn mem_db(config: DatabaseConfig) -> Database {
        Database::from_parts(
            PathBuf::from("mem://test.db"),
            DatabaseFile::mem_with_header(),
            config,
        )
        .unwrap()
    }

    fn file_len(db: &Database) -> u64 {
        let mut inner = db.lock().unwrap();
        inner.file.len().unwrap()
    }

    #[test]
    fn append_failure_rolls_back_and_keeps_index() {
        let db = mem_db(DatabaseConfig::default());
        db.set(b"a", b"1").unwrap();

        {
            let mut inner = db.lock().unwrap();
            inner.file.mem_mut().unwrap().fail_next_append = true;
        }

        let err = db.set(b"b", b"2").unwrap_err();
        assert!(matches!(err, Error::Io(_)));
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert_eq!(db.get(b"b").unwrap(), None);
        assert_eq!(db.len().unwrap(), 1);
    }

    #[test]
    fn partial_append_rolls_back_successfully() {
        let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
        let db = mem_db(cfg);
        db.set(b"a", b"1").unwrap();
        let before = file_len(&db);

        {
            let mut inner = db.lock().unwrap();
            // Write a few bytes then fail; rollback must truncate + sync.
            inner.file.mem_mut().unwrap().append_partial_then_fail = Some(3);
        }

        let err = db.set(b"b", b"234567").unwrap_err();
        assert!(matches!(err, Error::Io(_)), "{err}");
        assert_eq!(file_len(&db), before);
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert_eq!(db.get(b"b").unwrap(), None);
        assert_eq!(db.len().unwrap(), 1);
    }

    #[test]
    fn partial_append_rollback_truncate_failure_faults() {
        let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
        let db = mem_db(cfg);
        db.set(b"a", b"1").unwrap();

        {
            let mut inner = db.lock().unwrap();
            let mem = inner.file.mem_mut().unwrap();
            mem.append_partial_then_fail = Some(4);
            mem.fail_next_truncate = true;
        }

        let err = db.set(b"b", b"xxxx").unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }), "{err}");
        let msg = err.to_string();
        assert!(
            msg.contains("partial append") || msg.contains("write failed"),
            "{msg}"
        );
        assert!(msg.contains("truncate"), "{msg}");
        assert!(matches!(db.get(b"a").unwrap_err(), Error::Faulted { .. }));
        assert!(matches!(
            db.set(b"c", b"3").unwrap_err(),
            Error::Faulted { .. }
        ));
    }

    #[test]
    fn sync_failure_rolls_back_with_synced_truncate() {
        let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
        let db = mem_db(cfg);
        db.set(b"a", b"1").unwrap();
        let before = file_len(&db);

        {
            let mut inner = db.lock().unwrap();
            // First sync fails (post-append); rollback truncate then sync succeeds.
            inner.file.mem_mut().unwrap().fail_sync_count = 1;
        }

        let err = db.set(b"b", b"2").unwrap_err();
        assert!(matches!(err, Error::Io(_)), "{err}");
        assert_eq!(file_len(&db), before);
        assert_eq!(db.get(b"b").unwrap(), None);
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
        assert_eq!(db.len().unwrap(), 1);
    }

    #[test]
    fn sync_failure_then_rollback_sync_failure_faults() {
        let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
        let db = mem_db(cfg);
        db.set(b"a", b"1").unwrap();

        {
            let mut inner = db.lock().unwrap();
            // 1st sync: post-append failure; 2nd sync: rollback sync failure.
            inner.file.mem_mut().unwrap().fail_sync_count = 2;
        }

        let err = db.set(b"b", b"2").unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("sync after truncate"), "{msg}");
        assert!(matches!(db.get(b"a").unwrap_err(), Error::Faulted { .. }));
        assert!(matches!(
            db.exists(b"a").unwrap_err(),
            Error::Faulted { .. }
        ));
        assert!(matches!(
            db.delete(b"a").unwrap_err(),
            Error::Faulted { .. }
        ));
        assert!(matches!(db.flush().unwrap_err(), Error::Faulted { .. }));
    }

    #[test]
    fn failed_ops_never_update_index() {
        let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
        let db = mem_db(cfg);
        db.set(b"keep", b"yes").unwrap();

        {
            let mut inner = db.lock().unwrap();
            inner.file.mem_mut().unwrap().append_partial_then_fail = Some(2);
        }
        let _ = db.set(b"nope", b"value").unwrap_err();
        assert!(!db.exists(b"nope").unwrap());
        assert_eq!(db.len().unwrap(), 1);

        {
            let mut inner = db.lock().unwrap();
            inner.file.mem_mut().unwrap().fail_sync_count = 1;
        }
        let _ = db.set(b"also", b"no").unwrap_err();
        assert!(!db.exists(b"also").unwrap());
        assert_eq!(db.get(b"keep").unwrap(), Some(b"yes".to_vec()));
        assert_eq!(db.len().unwrap(), 1);
    }

    #[test]
    fn rollback_failure_faults_handle() {
        let db = mem_db(DatabaseConfig::default());
        db.set(b"a", b"1").unwrap();

        {
            let mut inner = db.lock().unwrap();
            let mem = inner.file.mem_mut().unwrap();
            mem.fail_next_append = true;
            mem.fail_next_truncate = true;
        }

        let err = db.set(b"b", b"2").unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }));
        assert!(matches!(db.get(b"a").unwrap_err(), Error::Faulted { .. }));
        assert!(matches!(
            db.set(b"c", b"3").unwrap_err(),
            Error::Faulted { .. }
        ));
    }

    #[test]
    fn operations_after_close_fail() {
        let db = mem_db(DatabaseConfig::default());
        db.set(b"a", b"1").unwrap();
        db.close().unwrap();
        assert!(matches!(db.get(b"a").unwrap_err(), Error::Closed));
        assert!(matches!(db.set(b"b", b"2").unwrap_err(), Error::Closed));
        db.close().unwrap(); // idempotent
    }

    #[test]
    fn close_sync_failure_keeps_handle_open() {
        let db = mem_db(DatabaseConfig::default());
        db.set(b"a", b"1").unwrap();
        {
            let mut inner = db.lock().unwrap();
            inner.file.mem_mut().unwrap().fail_next_sync();
        }
        assert!(matches!(db.close().unwrap_err(), Error::Io(_)));
        assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
    }

    #[test]
    fn read_failure_surfaces() {
        let db = mem_db(DatabaseConfig::default());
        db.set(b"a", b"1").unwrap();
        {
            let mut inner = db.lock().unwrap();
            inner.file.mem_mut().unwrap().fail_next_read = true;
        }
        assert!(matches!(db.get(b"a").unwrap_err(), Error::Io(_)));
    }

    #[test]
    fn recover_from_raw_incomplete_tail() {
        let mut bytes = encode_header().to_vec();
        bytes
            .extend_from_slice(&encode_record(&Record::put(b"k".to_vec(), b"v".to_vec())).unwrap());
        bytes.extend_from_slice(&[1, 0, 0]); // torn prefix
        let file = DatabaseFile::mem_from_bytes(bytes);
        let db = Database::from_parts(PathBuf::from("mem://torn"), file, DatabaseConfig::default())
            .unwrap();
        assert_eq!(db.get(b"k").unwrap(), Some(b"v".to_vec()));
    }
}
