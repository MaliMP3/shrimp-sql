//! Pluggable byte-store backends used by [`super::file::DatabaseFile`].
//!
//! Production code uses [`OsBackend`]. Tests can inject deterministic I/O
//! failures through [`MemBackend`].

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::{Error, Result};
use crate::storage::codec;

/// Low-level read/write/sync operations over a contiguous byte image.
pub(crate) trait IoBackend: Send {
    fn len(&mut self) -> Result<u64>;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()>;
    fn append(&mut self, bytes: &[u8]) -> Result<u64>;
    fn truncate(&mut self, len: u64) -> Result<()>;
    fn sync_data(&mut self) -> Result<()>;
    fn sync_all(&mut self) -> Result<()>;
}

/// Operating-system file backend.
#[derive(Debug)]
pub(crate) struct OsBackend {
    file: File,
}

impl OsBackend {
    pub(crate) fn create(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;

        let header = codec::encode_header();
        file.write_all(&header)?;
        file.sync_all()?;
        Ok(Self { file })
    }

    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        Ok(Self { file })
    }

    /// Create if missing, otherwise open.
    ///
    /// Uses `create_new` first and falls back on `AlreadyExists` so we do not
    /// depend on a TOCTOU `exists()` check.
    pub(crate) fn open_or_create(path: &Path) -> Result<Self> {
        match Self::create(path) {
            Ok(backend) => Ok(backend),
            Err(Error::Io(err)) if err.kind() == ErrorKind::AlreadyExists => Self::open(path),
            Err(err) => Err(err),
        }
    }
}

impl IoBackend for OsBackend {
    fn len(&mut self) -> Result<u64> {
        Ok(self.file.seek(SeekFrom::End(0))?)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buf)?;
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<u64> {
        let offset = self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(bytes)?;
        Ok(offset)
    }

    fn truncate(&mut self, len: u64) -> Result<()> {
        self.file.set_len(len)?;
        Ok(())
    }

    fn sync_data(&mut self) -> Result<()> {
        self.file.sync_data()?;
        Ok(())
    }

    fn sync_all(&mut self) -> Result<()> {
        self.file.sync_all()?;
        Ok(())
    }
}

/// In-memory backend with optional scripted failures (unit tests only).
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct MemBackend {
    data: Vec<u8>,
    /// Fail the next `append` without writing any bytes.
    pub fail_next_append: bool,
    /// When set, the next `append` writes only this many bytes, then errors.
    pub append_partial_then_fail: Option<usize>,
    /// Fail the next N `sync_data` / `sync_all` calls.
    pub fail_sync_count: u32,
    /// Fail the next `truncate` call when `true`.
    pub fail_next_truncate: bool,
    /// Fail the next `read_at` call when `true`.
    pub fail_next_read: bool,
}

#[cfg(test)]
impl MemBackend {
    /// Create an empty image and write a valid header.
    pub(crate) fn with_header() -> Self {
        Self {
            data: codec::encode_header().to_vec(),
            ..Self::default()
        }
    }

    /// Wrap an existing raw image.
    pub(crate) fn from_bytes(data: Vec<u8>) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    /// Convenience: fail exactly one upcoming sync.
    pub(crate) fn fail_next_sync(&mut self) {
        self.fail_sync_count = self.fail_sync_count.saturating_add(1);
    }
}

#[cfg(test)]
impl IoBackend for MemBackend {
    fn len(&mut self) -> Result<u64> {
        Ok(self.data.len() as u64)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        if self.fail_next_read {
            self.fail_next_read = false;
            return Err(Error::Io(std::io::Error::other("injected read failure")));
        }
        let start = offset as usize;
        let end = start
            .checked_add(buf.len())
            .ok_or_else(|| Error::Io(std::io::Error::other("read offset overflow")))?;
        if end > self.data.len() {
            return Err(Error::Io(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "read past end",
            )));
        }
        buf.copy_from_slice(&self.data[start..end]);
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> Result<u64> {
        if let Some(partial) = self.append_partial_then_fail.take() {
            let n = partial.min(bytes.len());
            self.data.extend_from_slice(&bytes[..n]);
            return Err(Error::Io(std::io::Error::other(
                "injected partial append failure",
            )));
        }
        if self.fail_next_append {
            self.fail_next_append = false;
            return Err(Error::Io(std::io::Error::other("injected append failure")));
        }
        let offset = self.data.len() as u64;
        self.data.extend_from_slice(bytes);
        Ok(offset)
    }

    fn truncate(&mut self, len: u64) -> Result<()> {
        if self.fail_next_truncate {
            self.fail_next_truncate = false;
            return Err(Error::Io(std::io::Error::other(
                "injected truncate failure",
            )));
        }
        let len = len as usize;
        if len > self.data.len() {
            self.data.resize(len, 0);
        } else {
            self.data.truncate(len);
        }
        Ok(())
    }

    fn sync_data(&mut self) -> Result<()> {
        if self.fail_sync_count > 0 {
            self.fail_sync_count -= 1;
            return Err(Error::Io(std::io::Error::other("injected sync failure")));
        }
        Ok(())
    }

    fn sync_all(&mut self) -> Result<()> {
        self.sync_data()
    }
}
