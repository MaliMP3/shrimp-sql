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

#[derive(Debug)]
pub struct DatabaseFile {
    backend: Backend,
}

impl DatabaseFile {
    pub fn create(path: &Path) -> Result<Self> {
        Ok(Self {
            backend: Backend::Os(OsBackend::create(path)?),
        })
    }

    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            backend: Backend::Os(OsBackend::open(path)?),
        })
    }

    pub fn open_or_create(path: &Path) -> Result<Self> {
        Ok(Self {
            backend: Backend::Os(OsBackend::open_or_create(path)?),
        })
    }

    #[cfg(test)]
    pub(crate) fn mem_with_header() -> Self {
        Self {
            backend: Backend::Mem(MemBackend::with_header()),
        }
    }

    #[cfg(test)]
    pub(crate) fn mem_from_bytes(data: Vec<u8>) -> Self {
        Self {
            backend: Backend::Mem(MemBackend::from_bytes(data)),
        }
    }

    #[cfg(test)]
    pub(crate) fn mem_mut(&mut self) -> Option<&mut MemBackend> {
        match &mut self.backend {
            Backend::Mem(mem) => Some(mem),
            Backend::Os(_) => None,
        }
    }

    pub fn len(&mut self) -> Result<u64> {
        self.backend.len()
    }

    pub fn is_empty(&mut self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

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

    pub fn append(&mut self, bytes: &[u8]) -> Result<u64> {
        self.backend.append(bytes)
    }

    pub fn truncate(&mut self, len: u64) -> Result<()> {
        self.backend.truncate(len)
    }

    pub fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.backend.read_at(offset, buf)
    }

    pub fn sync_data(&mut self) -> Result<()> {
        self.backend.sync_data()
    }

    pub fn sync_all(&mut self) -> Result<()> {
        self.backend.sync_all()
    }
}
