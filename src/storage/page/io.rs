use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::{Error, Result};

pub fn checked_range_end(offset: u64, len: usize) -> Result<u64> {
    let len_u64 = u64::try_from(len).map_err(|_| {
        Error::Io(std::io::Error::new(
            ErrorKind::InvalidInput,
            "buffer length does not fit in u64",
        ))
    })?;
    offset.checked_add(len_u64).ok_or_else(|| {
        Error::Io(std::io::Error::new(
            ErrorKind::InvalidInput,
            format!("offset {offset} + length {len} overflows u64"),
        ))
    })
}

pub trait PagedIo: Send {
    fn len(&mut self) -> Result<u64>;

    fn is_empty(&mut self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()>;

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> Result<()>;

    fn set_len(&mut self, len: u64) -> Result<()>;

    fn sync_data(&mut self) -> Result<()>;

    fn sync_all(&mut self) -> Result<()>;

    #[cfg(test)]
    fn inject_fail_write_after(&mut self, _after: Option<usize>) {}

    #[cfg(test)]
    fn inject_fail_read_after(&mut self, _after: Option<usize>) {}

    #[cfg(test)]
    fn inject_fail_next_sync(&mut self, _fail: bool) {}
}

#[derive(Debug)]
pub struct OsPagedFile {
    file: File,
}

impl OsPagedFile {
    pub fn create_new(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        Ok(Self { file })
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        Ok(Self { file })
    }
}

impl PagedIo for OsPagedFile {
    fn len(&mut self) -> Result<u64> {
        Ok(self.file.seek(SeekFrom::End(0))?)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        if buf.is_empty() {
            let _ = checked_range_end(offset, 0)?;
            return Ok(());
        }
        let end = checked_range_end(offset, buf.len())?;
        let file_len = self.len()?;
        if end > file_len {
            return Err(Error::Io(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                format!("read_at needs bytes [{offset}, {end}), file length is {file_len}"),
            )));
        }

        self.file.seek(SeekFrom::Start(offset))?;
        let mut read_total = 0usize;
        while read_total < buf.len() {
            match self.file.read(&mut buf[read_total..]) {
                Ok(0) => {
                    return Err(Error::Io(std::io::Error::new(
                        ErrorKind::UnexpectedEof,
                        format!(
                            "short read at offset {}: got {read_total} of {} bytes",
                            offset.saturating_add(read_total as u64),
                            buf.len()
                        ),
                    )));
                }
                Ok(n) => read_total += n,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(Error::Io(err)),
            }
        }
        Ok(())
    }

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> Result<()> {
        if buf.is_empty() {
            let _ = checked_range_end(offset, 0)?;
            return Ok(());
        }
        let end = checked_range_end(offset, buf.len())?;
        let file_len = self.len()?;
        if end > file_len {
            self.file.set_len(end)?;
        }

        self.file.seek(SeekFrom::Start(offset))?;
        let mut written = 0usize;
        while written < buf.len() {
            match self.file.write(&buf[written..]) {
                Ok(0) => {
                    return Err(Error::Io(std::io::Error::new(
                        ErrorKind::WriteZero,
                        format!(
                            "short write at offset {}: wrote {written} of {} bytes",
                            offset.saturating_add(written as u64),
                            buf.len()
                        ),
                    )));
                }
                Ok(n) => written += n,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(Error::Io(err)),
            }
        }
        Ok(())
    }

    fn set_len(&mut self, len: u64) -> Result<()> {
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

#[cfg(test)]
#[derive(Debug, Default)]
pub struct MemPagedFile {
    data: Vec<u8>,

    pub fail_write_after: Option<usize>,

    pub fail_read_after: Option<usize>,

    pub fail_next_sync: bool,

    pub fail_next_set_len: bool,
}

#[cfg(test)]
impl MemPagedFile {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_bytes(data: Vec<u8>) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data
    }
}

#[cfg(test)]
impl PagedIo for MemPagedFile {
    fn len(&mut self) -> Result<u64> {
        Ok(self.data.len() as u64)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let end = checked_range_end(offset, buf.len())?;
        if end > self.data.len() as u64 {
            return Err(Error::Io(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "read past end of MemPagedFile",
            )));
        }
        let start = offset as usize;
        if let Some(limit) = self.fail_read_after.take() {
            let n = limit.min(buf.len());
            if n > 0 {
                buf[..n].copy_from_slice(&self.data[start..start + n]);
            }
            return Err(Error::Io(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "injected short read",
            )));
        }
        buf.copy_from_slice(&self.data[start..start + buf.len()]);
        Ok(())
    }

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> Result<()> {
        let end = checked_range_end(offset, buf.len())? as usize;
        let start = offset as usize;
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        if let Some(limit) = self.fail_write_after.take() {
            let n = limit.min(buf.len());
            self.data[start..start + n].copy_from_slice(&buf[..n]);
            return Err(Error::Io(std::io::Error::other("injected short write")));
        }
        self.data[start..end].copy_from_slice(buf);
        Ok(())
    }

    fn set_len(&mut self, len: u64) -> Result<()> {
        if self.fail_next_set_len {
            self.fail_next_set_len = false;
            return Err(Error::Io(std::io::Error::other("injected set_len failure")));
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
        if self.fail_next_sync {
            self.fail_next_sync = false;
            return Err(Error::Io(std::io::Error::other("injected sync failure")));
        }
        Ok(())
    }

    fn sync_all(&mut self) -> Result<()> {
        self.sync_data()
    }

    fn inject_fail_write_after(&mut self, after: Option<usize>) {
        self.fail_write_after = after;
    }

    fn inject_fail_read_after(&mut self, after: Option<usize>) {
        self.fail_read_after = after;
    }

    fn inject_fail_next_sync(&mut self, fail: bool) {
        self.fail_next_sync = fail;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::page::format::PAGE_SIZE;
    use crate::storage::page::superblock::Superblock;
    use tempfile::tempdir;

    #[test]
    fn checked_range_end_detects_overflow() {
        assert!(checked_range_end(u64::MAX, 1).is_err());
        assert_eq!(checked_range_end(10, 5).unwrap(), 15);
    }

    #[test]
    fn os_write_read_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("io.db");
        let mut file = OsPagedFile::create_new(&path).unwrap();
        assert_eq!(file.len().unwrap(), 0);

        let payload = b"hello-paged-io";
        file.write_at(0, payload).unwrap();
        assert_eq!(file.len().unwrap(), payload.len() as u64);

        let mut buf = vec![0u8; payload.len()];
        file.read_at(0, &mut buf).unwrap();
        assert_eq!(&buf, payload);

        file.sync_all().unwrap();
    }

    #[test]
    fn os_write_at_extends_with_gap() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("gap.db");
        let mut file = OsPagedFile::create_new(&path).unwrap();
        file.write_at(4, b"AB").unwrap();
        assert_eq!(file.len().unwrap(), 6);
        let mut buf = [0u8; 6];
        file.read_at(0, &mut buf).unwrap();
        assert_eq!(&buf[..4], &[0, 0, 0, 0]);
        assert_eq!(&buf[4..], b"AB");
    }

    #[test]
    fn os_read_past_eof_fails() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("eof.db");
        let mut file = OsPagedFile::create_new(&path).unwrap();
        file.write_at(0, b"xy").unwrap();
        let mut buf = [0u8; 4];
        let err = file.read_at(0, &mut buf).unwrap_err();
        assert!(matches!(err, Error::Io(_)));
    }

    #[test]
    fn os_set_len_truncate_and_extend() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("len.db");
        let mut file = OsPagedFile::create_new(&path).unwrap();
        file.write_at(0, b"abcdef").unwrap();
        file.set_len(3).unwrap();
        assert_eq!(file.len().unwrap(), 3);
        let mut buf = [0u8; 3];
        file.read_at(0, &mut buf).unwrap();
        assert_eq!(&buf, b"abc");
        file.set_len(5).unwrap();
        assert_eq!(file.len().unwrap(), 5);
    }

    #[test]
    fn empty_buffers_are_ok() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("empty.db");
        let mut file = OsPagedFile::create_new(&path).unwrap();
        file.write_at(0, &[]).unwrap();
        file.read_at(0, &mut []).unwrap();
    }

    #[test]
    fn mem_injected_short_write() {
        let mut mem = MemPagedFile::new();
        mem.fail_write_after = Some(2);
        let err = mem.write_at(0, b"abcdef").unwrap_err();
        assert!(matches!(err, Error::Io(_)));

        assert_eq!(mem.bytes(), b"ab\0\0\0\0");
    }

    #[test]
    fn mem_injected_short_read() {
        let mut mem = MemPagedFile::from_bytes(b"abcdef".to_vec());
        mem.fail_read_after = Some(2);
        let mut buf = [0u8; 6];
        let err = mem.read_at(0, &mut buf).unwrap_err();
        assert!(matches!(err, Error::Io(_)));
        assert_eq!(&buf[..2], b"ab");
    }

    #[test]
    fn mem_sync_and_set_len_faults() {
        let mut mem = MemPagedFile::new();
        mem.fail_next_sync = true;
        assert!(matches!(mem.sync_data().unwrap_err(), Error::Io(_)));
        mem.fail_next_set_len = true;
        assert!(matches!(mem.set_len(10).unwrap_err(), Error::Io(_)));
    }

    #[test]
    fn integration_superblock_via_paged_io() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("super.db");
        let mut file = OsPagedFile::create_new(&path).unwrap();

        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        file.write_at(0, &frame).unwrap();
        file.sync_all().unwrap();
        drop(file);

        let loaded = Superblock::load_from_file(&path).unwrap();
        assert_eq!(loaded, sb);

        let mut file = OsPagedFile::open(&path).unwrap();
        let mut roundtrip = [0u8; PAGE_SIZE];
        file.read_at(0, &mut roundtrip).unwrap();
        assert_eq!(Superblock::decode_frame(&roundtrip).unwrap(), sb);
    }

    #[test]
    fn create_new_fails_if_exists() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("once.db");
        OsPagedFile::create_new(&path).unwrap();
        assert!(matches!(OsPagedFile::create_new(&path), Err(Error::Io(_))));
    }
}
