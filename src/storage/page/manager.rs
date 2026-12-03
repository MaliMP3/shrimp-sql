use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::config::Durability;
use crate::error::{Error, Result};
use crate::storage::page::format::{PAGE_HEADER_LEN, PAGE_PAYLOAD_LEN, PAGE_SIZE};
use crate::storage::page::header::{PageHeader, seal_frame, verify_frame};
use crate::storage::page::id::PageId;
use crate::storage::page::io::{OsPagedFile, PagedIo};
use crate::storage::page::superblock::Superblock;
use crate::storage::page::types::PageType;

#[derive(Debug, Clone, Copy, Default)]
pub struct PageManagerConfig {
    pub durability: Durability,
}

impl PageManagerConfig {
    pub fn with_durability(durability: Durability) -> Self {
        Self { durability }
    }
}

pub struct PageManager {
    path: PathBuf,
    io: Box<dyn PagedIo>,
    superblock: Superblock,
    durability: Durability,
    closed: bool,
    faulted: Option<String>,

    #[cfg(test)]
    allocate_fail_after: Option<u32>,
}

impl fmt::Debug for PageManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PageManager")
            .field("path", &self.path)
            .field("superblock", &self.superblock)
            .field("durability", &self.durability)
            .field("closed", &self.closed)
            .field("faulted", &self.faulted)
            .finish_non_exhaustive()
    }
}

impl PageManager {
    pub fn create<P: AsRef<Path>>(path: P, config: PageManagerConfig) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut io = OsPagedFile::create_new(&path)?;
        let superblock = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        superblock.encode_frame(&mut frame)?;
        io.write_at(0, &frame)?;
        io.sync_all()?;
        Ok(Self {
            path,
            io: Box::new(io),
            superblock,
            durability: config.durability,
            closed: false,
            faulted: None,
            #[cfg(test)]
            allocate_fail_after: None,
        })
    }

    pub fn open<P: AsRef<Path>>(path: P, config: PageManagerConfig) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let io = OsPagedFile::open(&path)?;
        Self::from_io(path, Box::new(io), config)
    }

    pub fn from_io(path: PathBuf, io: Box<dyn PagedIo>, config: PageManagerConfig) -> Result<Self> {
        let mut mgr = Self {
            path,
            io,
            superblock: Superblock::fresh(),
            durability: config.durability,
            closed: false,
            faulted: None,
            #[cfg(test)]
            allocate_fail_after: None,
        };
        mgr.recover_on_open()?;
        Ok(mgr)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn page_size(&self) -> u32 {
        self.superblock.page_size
    }

    pub fn payload_len(&self) -> usize {
        PAGE_PAYLOAD_LEN
    }

    pub fn page_count(&self) -> Result<u32> {
        self.ensure_usable()?;
        Ok(self.superblock.page_count)
    }

    pub fn allocate(&mut self) -> Result<PageId> {
        self.ensure_usable()?;
        #[cfg(test)]
        if let Some(n) = self.allocate_fail_after {
            if n == 0 {
                self.allocate_fail_after = None;
                return Err(Error::InvalidPageOp {
                    reason: "injected allocate failure".into(),
                });
            }
            self.allocate_fail_after = Some(n - 1);
        }
        if self.superblock.free_list_head != 0 {
            self.allocate_from_freelist()
        } else {
            self.allocate_extend()
        }
    }

    #[cfg(test)]
    pub fn inject_allocate_fail_after(&mut self, n: u32) {
        self.allocate_fail_after = Some(n);
    }

    pub fn free(&mut self, id: PageId) -> Result<()> {
        self.ensure_usable()?;
        if id == PageId::SUPERBLOCK {
            return Err(Error::InvalidPageOp {
                reason: "cannot free the Superblock page".into(),
            });
        }
        if id.as_u32() >= self.superblock.page_count {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is out of range"),
            });
        }

        let mut frame = self.read_frame(id)?;
        let header = verify_frame(&frame, Some(id))?;
        if header.page_type != PageType::RawData {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is {:?}, expected RawData", header.page_type),
            });
        }

        let next = self.superblock.free_list_head;
        Self::encode_free_frame(id, next, &mut frame)?;
        if let Err(e) = self.write_frame(id, &frame) {
            return Err(self.fault_from(e, "free: writing Free page"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "free: sync after Free page"));
        }

        self.superblock.free_list_head = id.as_u32();
        if let Err(e) = self.persist_superblock() {
            return Err(self.fault_from(e, "free: persisting Superblock"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "free: sync after Superblock"));
        }
        Ok(())
    }

    pub fn read_payload(&mut self, id: PageId, buf: &mut [u8]) -> Result<PageType> {
        self.ensure_usable()?;
        if id == PageId::SUPERBLOCK {
            return Err(Error::InvalidPageOp {
                reason: "cannot read Superblock via read_payload".into(),
            });
        }
        if id.as_u32() >= self.superblock.page_count {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is out of range"),
            });
        }
        if buf.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::InvalidPageOp {
                reason: format!("payload buffer length {} != {PAGE_PAYLOAD_LEN}", buf.len()),
            });
        }

        let frame = self.read_frame(id)?;
        let header = verify_frame(&frame, Some(id))?;
        buf.copy_from_slice(&frame[PAGE_HEADER_LEN..]);
        Ok(header.page_type)
    }

    pub fn write_payload(&mut self, id: PageId, payload: &[u8]) -> Result<()> {
        self.ensure_usable()?;
        if id == PageId::SUPERBLOCK {
            return Err(Error::InvalidPageOp {
                reason: "cannot write Superblock via write_payload".into(),
            });
        }
        if id.as_u32() >= self.superblock.page_count {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is out of range"),
            });
        }
        if payload.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::InvalidPageOp {
                reason: format!("payload length {} != {PAGE_PAYLOAD_LEN}", payload.len()),
            });
        }

        let existing = self.read_frame(id)?;
        let header = verify_frame(&existing, Some(id))?;
        if header.page_type != PageType::RawData {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is {:?}, expected RawData", header.page_type),
            });
        }

        let mut frame = [0u8; PAGE_SIZE];
        frame[PAGE_HEADER_LEN..].copy_from_slice(payload);
        let hdr = PageHeader::new(PageType::RawData, id);
        seal_frame(&hdr, &mut frame)?;
        if let Err(e) = self.write_frame(id, &frame) {
            return Err(self.fault_from(e, "write_payload"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "write_payload sync"));
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        self.ensure_usable()?;
        self.io.sync_all()?;
        Ok(())
    }

    pub fn is_faulted(&self) -> bool {
        self.faulted.is_some()
    }

    pub fn free_list_head(&self) -> Result<u32> {
        self.ensure_usable()?;
        Ok(self.superblock.free_list_head)
    }

    pub fn free_list_pages(&mut self) -> Result<Vec<PageId>> {
        self.ensure_usable()?;
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        let mut current = self.superblock.free_list_head;
        let mut steps = 0u32;
        let limit = self.superblock.page_count;

        while current != 0 {
            if steps >= limit {
                return Err(Error::InconsistentFreeList {
                    reason: "free list walk exceeded page_count (cycle suspected)".into(),
                });
            }
            if current >= self.superblock.page_count {
                return Err(Error::InconsistentFreeList {
                    reason: format!("free list id {current} out of range"),
                });
            }
            if !visited.insert(current) {
                return Err(Error::InconsistentFreeList {
                    reason: format!("duplicate / cycle at page {current}"),
                });
            }
            let id = PageId(current);
            let frame = self.read_frame(id)?;
            let header =
                verify_frame(&frame, Some(id)).map_err(|e| Error::InconsistentFreeList {
                    reason: format!("free list page {id} corrupt: {e}"),
                })?;
            if header.page_type != PageType::Free {
                return Err(Error::InconsistentFreeList {
                    reason: format!(
                        "free list page {id} has type {:?}, expected Free",
                        header.page_type
                    ),
                });
            }
            out.push(id);
            current = Self::decode_free_next(&frame[PAGE_HEADER_LEN..])?;
            steps += 1;
        }
        Ok(out)
    }

    pub fn page_type(&mut self, id: PageId) -> Result<PageType> {
        self.ensure_usable()?;
        if id == PageId::SUPERBLOCK {
            return Ok(PageType::Superblock);
        }
        if id.as_u32() >= self.superblock.page_count {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is out of range"),
            });
        }
        let frame = self.read_frame(id)?;
        let header = verify_frame(&frame, Some(id))?;
        Ok(header.page_type)
    }

    #[cfg(test)]
    pub fn with_io_mut<R>(&mut self, f: impl FnOnce(&mut dyn PagedIo) -> R) -> R {
        f(self.io.as_mut())
    }

    pub fn close(mut self) -> Result<()> {
        if self.faulted.is_some() {
            return Err(Error::faulted(
                self.faulted.clone().unwrap_or_else(|| "faulted".into()),
            ));
        }
        if self.closed {
            return Ok(());
        }
        self.io.sync_all()?;
        self.closed = true;
        Ok(())
    }

    fn allocate_from_freelist(&mut self) -> Result<PageId> {
        let head = PageId(self.superblock.free_list_head);
        let frame = self.read_frame(head)?;
        let header = verify_frame(&frame, Some(head))?;
        if header.page_type != PageType::Free {
            return Err(Error::InconsistentFreeList {
                reason: format!("free_list_head {head} is {:?}", header.page_type),
            });
        }
        let next = Self::decode_free_next(&frame[PAGE_HEADER_LEN..])?;

        self.superblock.free_list_head = next;
        if let Err(e) = self.persist_superblock() {
            return Err(self.fault_from(e, "allocate freelist: Superblock unlink"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "allocate freelist: sync after unlink"));
        }

        let mut raw = [0u8; PAGE_SIZE];
        Self::encode_raw_frame(head, &mut raw)?;
        if let Err(e) = self.write_frame(head, &raw) {
            return Err(self.fault_from(e, "allocate freelist: writing RawData"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "allocate freelist: sync RawData"));
        }
        Ok(head)
    }

    fn allocate_extend(&mut self) -> Result<PageId> {
        if self.superblock.page_count == u32::MAX {
            return Err(Error::InvalidPageOp {
                reason: "page_count would overflow u32".into(),
            });
        }
        let id = PageId(self.superblock.page_count);
        let mut frame = [0u8; PAGE_SIZE];
        Self::encode_raw_frame(id, &mut frame)?;
        if let Err(e) = self.write_frame(id, &frame) {
            return Err(self.fault_from(e, "allocate extend: writing page"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "allocate extend: sync page"));
        }

        self.superblock.page_count =
            self.superblock
                .page_count
                .checked_add(1)
                .ok_or_else(|| Error::InvalidPageOp {
                    reason: "page_count overflow".into(),
                })?;
        if let Err(e) = self.persist_superblock() {
            return Err(self.fault_from(e, "allocate extend: Superblock"));
        }
        if let Err(e) = self.maybe_sync() {
            return Err(self.fault_from(e, "allocate extend: sync Superblock"));
        }
        Ok(id)
    }

    fn recover_on_open(&mut self) -> Result<()> {
        let file_len = self.io.len()?;
        let page_size = PAGE_SIZE as u64;
        if file_len < page_size {
            return Err(Error::InvalidHeader {
                reason: format!("paged file shorter than one page ({file_len} < {PAGE_SIZE})"),
            });
        }
        if file_len % page_size != 0 {
            return Err(Error::InconsistentPageFile {
                reason: format!(
                    "incomplete page tail: file_len {file_len} is not a multiple of {PAGE_SIZE}"
                ),
            });
        }

        let mut frame0 = [0u8; PAGE_SIZE];
        self.io.read_at(0, &mut frame0)?;
        self.superblock = Superblock::decode_frame(&frame0)?;

        let file_pages = file_len / page_size;
        let counted = u64::from(self.superblock.page_count);
        if file_pages == counted {
        } else if file_pages == counted + 1 {
            self.reconcile_orphan_rawdata(PageId(self.superblock.page_count))?;
        } else {
            return Err(Error::InconsistentPageFile {
                reason: format!(
                    "file has {file_pages} pages but Superblock page_count is {counted}"
                ),
            });
        }

        self.validate_free_list()?;
        Ok(())
    }

    fn reconcile_orphan_rawdata(&mut self, orphan_id: PageId) -> Result<()> {
        let frame = self.read_frame(orphan_id)?;
        let header = match verify_frame(&frame, Some(orphan_id)) {
            Ok(h) => h,
            Err(e) => {
                return Err(Error::InconsistentPageFile {
                    reason: format!("orphan page {orphan_id} failed validation: {e}"),
                });
            }
        };

        match header.page_type {
            PageType::RawData => {
                self.superblock.page_count =
                    self.superblock.page_count.checked_add(1).ok_or_else(|| {
                        Error::InconsistentPageFile {
                            reason: "page_count overflow during orphan reconcile".into(),
                        }
                    })?;
                self.persist_superblock()?;

                self.io.sync_data()?;
                Ok(())
            }
            PageType::Free => Err(Error::InconsistentPageFile {
                reason: format!("orphan page {orphan_id} is Free; refusing automatic reconcile"),
            }),
            PageType::Superblock => Err(Error::InconsistentPageFile {
                reason: format!("orphan page {orphan_id} has Superblock type"),
            }),
        }
    }

    fn validate_free_list(&mut self) -> Result<()> {
        self.free_list_pages().map(|_| ())
    }

    fn encode_raw_frame(id: PageId, frame: &mut [u8; PAGE_SIZE]) -> Result<()> {
        frame.fill(0);
        let header = PageHeader::new(PageType::RawData, id);
        seal_frame(&header, frame)?;
        Ok(())
    }

    fn encode_free_frame(id: PageId, next: u32, frame: &mut [u8; PAGE_SIZE]) -> Result<()> {
        frame.fill(0);
        frame[PAGE_HEADER_LEN..PAGE_HEADER_LEN + 4].copy_from_slice(&next.to_le_bytes());
        let header = PageHeader::new(PageType::Free, id);
        seal_frame(&header, frame)?;
        Ok(())
    }

    fn decode_free_next(payload: &[u8]) -> Result<u32> {
        if payload.len() < 4 {
            return Err(Error::CorruptPage {
                page_id: None,
                reason: "free payload too short".into(),
            });
        }
        Ok(u32::from_le_bytes([
            payload[0], payload[1], payload[2], payload[3],
        ]))
    }

    fn page_offset(id: PageId) -> Result<u64> {
        let id_u = u64::from(id.as_u32());
        id_u.checked_mul(PAGE_SIZE as u64)
            .ok_or_else(|| Error::InvalidPageOp {
                reason: format!("page offset overflow for {id}"),
            })
    }

    fn read_frame(&mut self, id: PageId) -> Result<[u8; PAGE_SIZE]> {
        let mut frame = [0u8; PAGE_SIZE];
        let offset = Self::page_offset(id)?;
        self.io.read_at(offset, &mut frame)?;
        Ok(frame)
    }

    fn write_frame(&mut self, id: PageId, frame: &[u8; PAGE_SIZE]) -> Result<()> {
        let offset = Self::page_offset(id)?;
        self.io.write_at(offset, frame)
    }

    fn persist_superblock(&mut self) -> Result<()> {
        let mut frame = [0u8; PAGE_SIZE];
        self.superblock.encode_frame(&mut frame)?;
        self.io.write_at(0, &frame)
    }

    fn maybe_sync(&mut self) -> Result<()> {
        if self.durability == Durability::Synchronous {
            self.io.sync_data()?;
        }
        Ok(())
    }

    fn ensure_usable(&self) -> Result<()> {
        if let Some(reason) = &self.faulted {
            return Err(Error::faulted(reason.clone()));
        }
        if self.closed {
            return Err(Error::Closed);
        }
        Ok(())
    }

    fn fault_from(&mut self, err: Error, context: &str) -> Error {
        let reason = format!("{context}: {err}");
        self.faulted = Some(reason.clone());
        Error::faulted(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::page::io::MemPagedFile;
    use tempfile::tempdir;

    fn mem_manager(durability: Durability) -> PageManager {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        PageManager::from_io(
            PathBuf::from("mem://pages"),
            Box::new(mem),
            PageManagerConfig::with_durability(durability),
        )
        .unwrap()
    }

    #[test]
    fn create_open_roundtrip_os() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("pm.db");
        {
            let mut pm = PageManager::create(&path, PageManagerConfig::default()).unwrap();
            assert_eq!(pm.page_count().unwrap(), 1);
            let id = pm.allocate().unwrap();
            assert_eq!(id, PageId(1));
            let mut payload = vec![0u8; PAGE_PAYLOAD_LEN];
            payload[0] = 0x42;
            pm.write_payload(id, &payload).unwrap();
            pm.flush().unwrap();
            pm.close().unwrap();
        }
        let mut pm = PageManager::open(&path, PageManagerConfig::default()).unwrap();
        assert_eq!(pm.page_count().unwrap(), 2);
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        let ty = pm.read_payload(PageId(1), &mut buf).unwrap();
        assert_eq!(ty, PageType::RawData);
        assert_eq!(buf[0], 0x42);
    }

    #[test]
    fn allocate_free_reuse() {
        let mut pm = mem_manager(Durability::Buffered);
        let a = pm.allocate().unwrap();
        let b = pm.allocate().unwrap();
        assert_eq!(a, PageId(1));
        assert_eq!(b, PageId(2));
        pm.free(a).unwrap();
        let c = pm.allocate().unwrap();
        assert_eq!(c, a);
        assert_eq!(pm.page_count().unwrap(), 3);
    }

    #[test]
    fn write_read_payload() {
        let mut pm = mem_manager(Durability::Buffered);
        let id = pm.allocate().unwrap();
        let mut payload = vec![0u8; PAGE_PAYLOAD_LEN];
        payload[10] = 7;
        payload[100] = 9;
        pm.write_payload(id, &payload).unwrap();
        let mut out = vec![0u8; PAGE_PAYLOAD_LEN];
        assert_eq!(pm.read_payload(id, &mut out).unwrap(), PageType::RawData);
        assert_eq!(out, payload);
    }

    #[test]
    fn cannot_free_superblock_or_write_it() {
        let mut pm = mem_manager(Durability::Buffered);
        assert!(matches!(
            pm.free(PageId::SUPERBLOCK).unwrap_err(),
            Error::InvalidPageOp { .. }
        ));
        let payload = vec![0u8; PAGE_PAYLOAD_LEN];
        assert!(matches!(
            pm.write_payload(PageId::SUPERBLOCK, &payload).unwrap_err(),
            Error::InvalidPageOp { .. }
        ));
    }

    #[test]
    fn orphan_rawdata_reconcile() {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame0 = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame0).unwrap();
        mem.write_at(0, &frame0).unwrap();

        let mut orphan = [0u8; PAGE_SIZE];
        PageManager::encode_raw_frame(PageId(1), &mut orphan).unwrap();
        mem.write_at(PAGE_SIZE as u64, &orphan).unwrap();

        let pm = PageManager::from_io(
            PathBuf::from("mem://orphan"),
            Box::new(mem),
            PageManagerConfig::default(),
        )
        .unwrap();
        assert_eq!(pm.superblock.page_count, 2);
    }

    #[test]
    fn orphan_free_fails_open() {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame0 = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame0).unwrap();
        mem.write_at(0, &frame0).unwrap();

        let mut orphan = [0u8; PAGE_SIZE];
        PageManager::encode_free_frame(PageId(1), 0, &mut orphan).unwrap();
        mem.write_at(PAGE_SIZE as u64, &orphan).unwrap();

        let err = PageManager::from_io(
            PathBuf::from("mem://orphan-free"),
            Box::new(mem),
            PageManagerConfig::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::InconsistentPageFile { .. }));
    }

    #[test]
    fn incomplete_tail_fails_open() {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame0 = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame0).unwrap();
        mem.write_at(0, &frame0).unwrap();
        mem.write_at(PAGE_SIZE as u64, &[1, 2, 3]).unwrap();

        let err = PageManager::from_io(
            PathBuf::from("mem://tail"),
            Box::new(mem),
            PageManagerConfig::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::InconsistentPageFile { .. }));
    }

    #[test]
    fn free_list_cycle_detected() {
        let mut pm = mem_manager(Durability::Buffered);
        let a = pm.allocate().unwrap();
        let b = pm.allocate().unwrap();
        pm.free(a).unwrap();
        pm.free(b).unwrap();

        let mut frame = [0u8; PAGE_SIZE];
        PageManager::encode_free_frame(a, b.as_u32(), &mut frame).unwrap();
        pm.write_frame(a, &frame).unwrap();

        let len = (pm.superblock.page_count as usize) * PAGE_SIZE;
        let mut bytes = vec![0u8; len];
        for id in 0..pm.superblock.page_count {
            let f = pm.read_frame(PageId(id)).unwrap();
            let off = id as usize * PAGE_SIZE;
            bytes[off..off + PAGE_SIZE].copy_from_slice(&f);
        }

        let err = PageManager::from_io(
            PathBuf::from("mem://cycle"),
            Box::new(MemPagedFile::from_bytes(bytes)),
            PageManagerConfig::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::InconsistentFreeList { .. }), "{err}");
    }

    #[test]
    fn free_list_not_free_detected() {
        let mut pm = mem_manager(Durability::Buffered);
        let a = pm.allocate().unwrap();
        pm.free(a).unwrap();

        let mut frame = [0u8; PAGE_SIZE];
        PageManager::encode_raw_frame(a, &mut frame).unwrap();
        pm.write_frame(a, &frame).unwrap();

        let len = (pm.superblock.page_count as usize) * PAGE_SIZE;
        let mut bytes = vec![0u8; len];
        for id in 0..pm.superblock.page_count {
            let f = pm.read_frame(PageId(id)).unwrap();
            bytes[id as usize * PAGE_SIZE..(id as usize + 1) * PAGE_SIZE].copy_from_slice(&f);
        }

        let err = PageManager::from_io(
            PathBuf::from("mem://notfree"),
            Box::new(MemPagedFile::from_bytes(bytes)),
            PageManagerConfig::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::InconsistentFreeList { .. }));
    }

    #[test]
    fn sync_failure_faults_handle() {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        mem.fail_next_sync = true;
        let mut pm = PageManager::from_io(
            PathBuf::from("mem://fault"),
            Box::new(mem),
            PageManagerConfig::with_durability(Durability::Synchronous),
        )
        .unwrap();
        let err = pm.allocate().unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }), "{err}");
        assert!(matches!(pm.allocate().unwrap_err(), Error::Faulted { .. }));
    }

    #[test]
    fn write_failure_faults() {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        mem.fail_write_after = Some(10);
        let mut pm = PageManager::from_io(
            PathBuf::from("mem://wfault2"),
            Box::new(mem),
            PageManagerConfig::default(),
        )
        .unwrap();
        let err = pm.allocate().unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }), "{err}");
    }

    #[test]
    fn cannot_double_free() {
        let mut pm = mem_manager(Durability::Buffered);
        let id = pm.allocate().unwrap();
        pm.free(id).unwrap();
        assert!(matches!(
            pm.free(id).unwrap_err(),
            Error::InvalidPageOp { .. }
        ));
    }

    #[test]
    fn payload_crc_corruption_fails_read() {
        let mut pm = mem_manager(Durability::Buffered);
        let id = pm.allocate().unwrap();
        let payload = vec![1u8; PAGE_PAYLOAD_LEN];
        pm.write_payload(id, &payload).unwrap();
        let mut frame = pm.read_frame(id).unwrap();
        frame[100] ^= 0xff;
        pm.write_frame(id, &frame).unwrap();
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        assert!(matches!(
            pm.read_payload(id, &mut buf).unwrap_err(),
            Error::CorruptPage { .. }
        ));
    }
}
