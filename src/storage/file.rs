//! Low-level append-only file access for the database image.

use std::path::Path;

use crate::error::{Error, Result};
use crate::storage::backend::{IoBackend, OsBackend};
use crate::storage::codec::{self, HEADER_SIZE};

#[cfg(test)]
use crate::storage::backend::MemBackend;

#[derive(Debug)]
enum Backend {
    Os(OsBackend),
    #[cfg(test)]
    Mem(MemBackend),
}

impl IoBackend for Backend {
    fn len(&mut self) -> Result<u64> {
        match self {
            Self::Os(b) => b.len(),
            #[cfg(test)]
            Self::Mem(b) => b.len(),
        }
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        match self {
            Self::Os(b) => b.read_at(offset, buf),
            #[cfg(test)]
            Self::Mem(b) => b.read_at(offset, buf),
        }
    }

    fn append(&mut self, bytes: &[u8]) -> Result<u64> {
        match self {
            Self::Os(b) => b.append(bytes),
            #[cfg(test)]
            Self::Mem(b) => b.append(bytes),
        }
    }

    fn truncate(&mut self, len: u64) -> Result<()> {
        match self {
            Self::Os(b) => b.truncate(len),
            #[cfg(test)]
            Self::Mem(b) => b.truncate(len),
        }
    }

    fn sync_data(&mut self) -> Result<()> {
        match self {
            Self::Os(b) => b.sync_data(),
            #[cfg(test)]
            Self::Mem(b) => b.sync_data(),
        }
    }

    fn sync_all(&mut self) -> Result<()> {
        match self {
            Self::Os(b) => b.sync_all(),
            #[cfg(test)]
            Self::Mem(b) => b.sync_all(),
        }
    }
}

/// Handle wrapping the on-disk (or injected) database image.
#[derive(Debug)]
pub struct DatabaseFile {
    backend: Backend,
}

impl DatabaseFile {
    /// Create a new database file and write a valid header.
    pub fn create(path: &Path) -> Result<Self> {
        Ok(Self {
            backend: Backend::Os(OsBackend::create(path)?),
        })
    }

    /// Open an existing database file for read/write.
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            backend: Backend::Os(OsBackend::open(path)?),
        })
    }

    /// Create if missing, otherwise open (without a TOCTOU `exists()` race).
    pub fn open_or_create(path: &Path) -> Result<Self> {
        Ok(Self {
            backend: Backend::Os(OsBackend::open_or_create(path)?),
        })
    }

    /// In-memory image with a valid header (unit tests / fault injection).
    #[cfg(test)]
    pub(crate) fn mem_with_header() -> Self {
        Self {
            backend: Backend::Mem(MemBackend::with_header()),
        }
    }

    /// In-memory image from raw bytes.
    #[cfg(test)]
    pub(crate) fn mem_from_bytes(data: Vec<u8>) -> Self {
        Self {
            backend: Backend::Mem(MemBackend::from_bytes(data)),
        }
    }

    /// Access the in-memory backend when this handle is memory-backed.
    #[cfg(test)]
    pub(crate) fn mem_mut(&mut self) -> Option<&mut MemBackend> {
        match &mut self.backend {
            Backend::Mem(mem) => Some(mem),
            Backend::Os(_) => None,
        }
    }

    /// Current file length in bytes.
    pub fn len(&mut self) -> Result<u64> {
        self.backend.len()
    }

    /// Whether the file contains no bytes.
    pub fn is_empty(&mut self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// Read the fixed header and validate it.
    pub fn read_and_validate_header(&mut self) -> Result<()> {
        let len = self.len()?;
        if len < HEADER_SIZE {
            return Err(Error::InvalidHeader {
                reason: format!("file shorter than header ({len} < {HEADER_SIZE})"),
            });
        }

        let mut buf = [0u8; HEADER_SIZE as usize];
        self.backend.read_at(0, &mut buf)?;
        codec::decode_header(&buf)
    }

    /// Append raw bytes at the end of the file. Returns the start offset.
    pub fn append(&mut self, bytes: &[u8]) -> Result<u64> {
        self.backend.append(bytes)
    }

    /// Truncate the file to `len` bytes.
    pub fn truncate(&mut self, len: u64) -> Result<()> {
        self.backend.truncate(len)
    }

    /// Read exactly `buf.len()` bytes starting at `offset`.
    pub fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.backend.read_at(offset, buf)
    }

    /// Flush OS buffers for file *data* (not necessarily directory metadata).
    pub fn sync_data(&mut self) -> Result<()> {
        self.backend.sync_data()
    }

    /// Flush data and metadata.
    pub fn sync_all(&mut self) -> Result<()> {
        self.backend.sync_all()
    }
}
