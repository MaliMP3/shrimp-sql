use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use crate::error::{Error, Result};
use crate::storage::page::format::PAGE_PAYLOAD_LEN;
use crate::storage::page::id::PageId;
use crate::storage::page::manager::PageManager;
use crate::storage::page::types::PageType;

#[derive(Debug, Clone, Copy)]
pub struct BufferPoolConfig {
    pub capacity: usize,
}

impl BufferPoolConfig {
    pub fn with_capacity(capacity: usize) -> Self {
        Self { capacity }
    }
}

#[derive(Debug)]
struct Frame {
    page_id: Option<PageId>,
    payload: Box<[u8]>,
    pin_count: u32,
    dirty: bool,

    referenced: bool,
    occupied: bool,
}

impl Frame {
    fn empty() -> Self {
        Self {
            page_id: None,
            payload: vec![0u8; PAGE_PAYLOAD_LEN].into_boxed_slice(),
            pin_count: 0,
            dirty: false,
            referenced: false,
            occupied: false,
        }
    }

    fn clear(&mut self) {
        self.page_id = None;
        self.payload.fill(0);
        self.pin_count = 0;
        self.dirty = false;
        self.referenced = false;
        self.occupied = false;
    }
}

struct BufferPoolInner {
    manager: PageManager,
    frames: Vec<Frame>,

    page_table: HashMap<PageId, usize>,
    clock_hand: usize,
    faulted: Option<String>,
}

pub struct BufferPool {
    inner: Mutex<BufferPoolInner>,
}

impl fmt::Debug for BufferPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Ok(g) = self.inner.lock() else {
            return f.write_str("BufferPool { <poisoned> }");
        };
        f.debug_struct("BufferPool")
            .field("capacity", &g.frames.len())
            .field("cached", &g.page_table.len())
            .field("clock_hand", &g.clock_hand)
            .field("faulted", &g.faulted)
            .field("manager", &g.manager)
            .finish()
    }
}

impl BufferPool {
    pub fn new(manager: PageManager, config: BufferPoolConfig) -> Result<Self> {
        if config.capacity == 0 {
            return Err(Error::invalid_config(
                "buffer pool capacity must be at least 1",
            ));
        }
        let frames = (0..config.capacity).map(|_| Frame::empty()).collect();
        Ok(Self {
            inner: Mutex::new(BufferPoolInner {
                manager,
                frames,
                page_table: HashMap::new(),
                clock_hand: 0,
                faulted: None,
            }),
        })
    }

    pub fn capacity(&self) -> usize {
        self.lock().frames.len()
    }

    pub fn cached_count(&self) -> usize {
        self.lock().page_table.len()
    }

    pub fn contains(&self, id: PageId) -> bool {
        self.lock().page_table.contains_key(&id)
    }

    pub fn pin_count(&self, id: PageId) -> Option<u32> {
        let g = self.lock();
        g.page_table.get(&id).map(|&idx| g.frames[idx].pin_count)
    }

    pub fn is_dirty(&self, id: PageId) -> Option<bool> {
        let g = self.lock();
        g.page_table.get(&id).map(|&idx| g.frames[idx].dirty)
    }

    pub fn allocate(&self) -> Result<PageId> {
        let mut g = self.lock();
        g.ensure_usable()?;
        g.manager.allocate()
    }

    pub fn free(&self, id: PageId) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        if let Some(&idx) = g.page_table.get(&id) {
            if g.frames[idx].pin_count > 0 {
                return Err(Error::InvalidPageOp {
                    reason: format!("cannot free pinned page {id}"),
                });
            }
            g.evict_frame(idx, false)?;
        }
        g.manager.free(id)
    }

    pub fn fetch_page(&self, id: PageId) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        if id == PageId::SUPERBLOCK {
            return Err(Error::InvalidPageOp {
                reason: "buffer pool does not cache the Superblock".into(),
            });
        }

        if let Some(&idx) = g.page_table.get(&id) {
            let frame = &mut g.frames[idx];
            frame.pin_count =
                frame
                    .pin_count
                    .checked_add(1)
                    .ok_or_else(|| Error::InvalidPageOp {
                        reason: format!("pin_count overflow on page {id}"),
                    })?;
            frame.referenced = true;
            return Ok(());
        }

        let victim = g.find_victim()?;
        g.evict_frame(victim, true)?;

        let mut payload = vec![0u8; PAGE_PAYLOAD_LEN];
        let page_type = match g.manager.read_payload(id, &mut payload) {
            Ok(t) => t,
            Err(e) => {
                return Err(g.maybe_propagate_manager_fault(e));
            }
        };
        if page_type != PageType::RawData {
            return Err(Error::InvalidPageOp {
                reason: format!("buffer pool only caches RawData pages; {id} is {page_type:?}"),
            });
        }

        let frame = &mut g.frames[victim];
        frame.payload.copy_from_slice(&payload);
        frame.page_id = Some(id);
        frame.pin_count = 1;
        frame.dirty = false;
        frame.referenced = true;
        frame.occupied = true;
        g.page_table.insert(id, victim);
        Ok(())
    }

    pub fn unpin(&self, id: PageId) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        let idx = g.frame_index(id)?;
        let frame = &mut g.frames[idx];
        if frame.pin_count == 0 {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} is not pinned"),
            });
        }
        frame.pin_count -= 1;
        Ok(())
    }

    pub fn read_payload(&self, id: PageId, buf: &mut [u8]) -> Result<()> {
        let g = self.lock();
        g.ensure_usable()?;
        if buf.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::InvalidPageOp {
                reason: format!("payload buffer length {} != {PAGE_PAYLOAD_LEN}", buf.len()),
            });
        }
        let idx = g.frame_index(id)?;
        let frame = &g.frames[idx];
        if frame.pin_count == 0 {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} must be pinned before read_payload"),
            });
        }
        buf.copy_from_slice(&frame.payload);
        Ok(())
    }

    pub fn write_payload(&self, id: PageId, payload: &[u8]) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        if payload.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::InvalidPageOp {
                reason: format!("payload length {} != {PAGE_PAYLOAD_LEN}", payload.len()),
            });
        }
        let idx = g.frame_index(id)?;
        let frame = &mut g.frames[idx];
        if frame.pin_count == 0 {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} must be pinned before write_payload"),
            });
        }
        frame.payload.copy_from_slice(payload);
        frame.dirty = true;
        frame.referenced = true;
        Ok(())
    }

    pub fn mark_dirty(&self, id: PageId) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        let idx = g.frame_index(id)?;
        let frame = &mut g.frames[idx];
        if frame.pin_count == 0 {
            return Err(Error::InvalidPageOp {
                reason: format!("page {id} must be pinned before mark_dirty"),
            });
        }
        frame.dirty = true;
        Ok(())
    }

    pub fn flush_page(&self, id: PageId) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        g.flush_frame_by_id(id)
    }

    pub fn flush_all(&self) -> Result<()> {
        let mut g = self.lock();
        g.ensure_usable()?;
        let dirty_ids: Vec<PageId> = g
            .frames
            .iter()
            .filter(|f| f.occupied && f.dirty)
            .filter_map(|f| f.page_id)
            .collect();
        for id in &dirty_ids {
            g.flush_frame_by_id(*id)?;
        }
        if let Err(e) = g.manager.flush() {
            for id in &dirty_ids {
                if let Some(&idx) = g.page_table.get(id) {
                    g.frames[idx].dirty = true;
                }
            }
            return Err(g.fault_from(e, "flush_all: manager sync"));
        }
        Ok(())
    }

    pub fn close(self) -> Result<PageManager> {
        self.flush_all()?;
        let mut g = self
            .inner
            .into_inner()
            .map_err(|_| Error::faulted("buffer pool mutex poisoned on close"))?;
        if let Some(reason) = g.faulted.take() {
            return Err(Error::faulted(reason));
        }
        Ok(g.manager)
    }

    pub fn with_manager_mut<R>(&self, f: impl FnOnce(&mut PageManager) -> R) -> R {
        let mut g = self.lock();
        f(&mut g.manager)
    }

    #[cfg(test)]
    pub fn test_set_clock(&self, hand: usize, refs: &[(PageId, bool)]) {
        let mut g = self.lock();
        g.clock_hand = hand % g.frames.len();
        for &(id, referenced) in refs {
            if let Some(&idx) = g.page_table.get(&id) {
                g.frames[idx].referenced = referenced;
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BufferPoolInner> {
        match self.inner.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                let mut g = poisoned.into_inner();
                if g.faulted.is_none() {
                    g.faulted = Some("buffer pool mutex poisoned".into());
                }
                g
            }
        }
    }
}

impl BufferPoolInner {
    fn ensure_usable(&self) -> Result<()> {
        if let Some(reason) = &self.faulted {
            return Err(Error::faulted(reason.clone()));
        }
        if self.manager.is_faulted() {
            return Err(Error::faulted(
                "underlying PageManager is faulted".to_string(),
            ));
        }
        Ok(())
    }

    fn frame_index(&self, id: PageId) -> Result<usize> {
        self.page_table
            .get(&id)
            .copied()
            .ok_or_else(|| Error::InvalidPageOp {
                reason: format!("page {id} is not in the buffer pool"),
            })
    }

    fn find_victim(&mut self) -> Result<usize> {
        let n = self.frames.len();
        let mut scanned = 0usize;

        while scanned < n.saturating_mul(2) {
            let idx = self.clock_hand % n;
            self.clock_hand = (idx + 1) % n;
            scanned += 1;

            let frame = &mut self.frames[idx];
            if !frame.occupied {
                return Ok(idx);
            }
            if frame.pin_count > 0 {
                continue;
            }
            if frame.referenced {
                frame.referenced = false;
                continue;
            }
            return Ok(idx);
        }
        Err(Error::InvalidPageOp {
            reason: format!(
                "buffer pool full: all {} frames are pinned",
                self.frames.len()
            ),
        })
    }

    fn evict_frame(&mut self, idx: usize, flush_dirty: bool) -> Result<()> {
        if !self.frames[idx].occupied {
            return Ok(());
        }
        if self.frames[idx].pin_count > 0 {
            return Err(Error::InvalidPageOp {
                reason: "internal: refusing to evict a pinned frame".into(),
            });
        }
        if flush_dirty && self.frames[idx].dirty {
            let id = self.frames[idx]
                .page_id
                .expect("occupied frame has page_id");
            self.flush_frame_index(idx)?;

            let _ = id;
        }
        if let Some(id) = self.frames[idx].page_id {
            self.page_table.remove(&id);
        }
        self.frames[idx].clear();
        Ok(())
    }

    fn flush_frame_by_id(&mut self, id: PageId) -> Result<()> {
        let idx = self.frame_index(id)?;
        self.flush_frame_index(idx)
    }

    fn flush_frame_index(&mut self, idx: usize) -> Result<()> {
        let frame = &self.frames[idx];
        if !frame.occupied || !frame.dirty {
            return Ok(());
        }
        let id = frame.page_id.expect("occupied dirty frame has page_id");

        let payload = frame.payload.clone();
        match self.manager.write_payload(id, &payload) {
            Ok(()) => {
                self.frames[idx].dirty = false;
                Ok(())
            }
            Err(e) => Err(self.maybe_propagate_manager_fault(e)),
        }
    }

    fn maybe_propagate_manager_fault(&mut self, err: Error) -> Error {
        if self.manager.is_faulted() {
            let reason = format!("page manager fault during buffer pool I/O: {err}");
            self.faulted = Some(reason.clone());
            Error::faulted(reason)
        } else {
            err
        }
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
    use crate::config::Durability;
    use crate::storage::page::format::PAGE_SIZE;
    use crate::storage::page::io::{MemPagedFile, PagedIo};
    use crate::storage::page::manager::PageManagerConfig;
    use crate::storage::page::superblock::Superblock;
    use std::sync::Arc;
    use std::thread;

    fn mem_manager(durability: Durability) -> PageManager {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        PageManager::from_io(
            std::path::PathBuf::from("mem://buffer-pool"),
            Box::new(mem),
            PageManagerConfig::with_durability(durability),
        )
        .unwrap()
    }

    fn pool_with_cap(cap: usize) -> BufferPool {
        BufferPool::new(
            mem_manager(Durability::Buffered),
            BufferPoolConfig::with_capacity(cap),
        )
        .unwrap()
    }

    fn fill_payload(seed: u8) -> Vec<u8> {
        vec![seed; PAGE_PAYLOAD_LEN]
    }

    #[test]
    fn rejects_zero_capacity() {
        let err = BufferPool::new(
            mem_manager(Durability::Buffered),
            BufferPoolConfig::with_capacity(0),
        )
        .unwrap_err();
        assert!(matches!(err, Error::InvalidConfig { .. }));
    }

    #[test]
    fn cache_miss_then_hit() {
        let pool = pool_with_cap(2);
        let id = pool.allocate().unwrap();

        assert!(!pool.contains(id));
        pool.fetch_page(id).unwrap();
        assert!(pool.contains(id));
        assert_eq!(pool.pin_count(id), Some(1));
        assert_eq!(pool.cached_count(), 1);

        pool.fetch_page(id).unwrap();
        assert_eq!(pool.pin_count(id), Some(2));
        assert_eq!(pool.cached_count(), 1);

        pool.unpin(id).unwrap();
        pool.unpin(id).unwrap();
        assert_eq!(pool.pin_count(id), Some(0));
    }

    #[test]
    fn pin_unpin_and_write_read() {
        let pool = pool_with_cap(2);
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();

        let payload = fill_payload(0xAB);
        pool.write_payload(id, &payload).unwrap();
        assert_eq!(pool.is_dirty(id), Some(true));

        let mut out = vec![0u8; PAGE_PAYLOAD_LEN];
        pool.read_payload(id, &mut out).unwrap();
        assert_eq!(out, payload);

        pool.unpin(id).unwrap();
    }

    #[test]
    fn flush_page_persists_and_clears_dirty() {
        let pool = pool_with_cap(2);
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();
        let payload = fill_payload(7);
        pool.write_payload(id, &payload).unwrap();
        pool.unpin(id).unwrap();

        pool.flush_page(id).unwrap();
        assert_eq!(pool.is_dirty(id), Some(false));

        let mut manager = pool.close().unwrap();
        let mut disk = vec![0u8; PAGE_PAYLOAD_LEN];
        manager.read_payload(id, &mut disk).unwrap();
        assert_eq!(disk, payload);
    }

    #[test]
    fn eviction_skips_pinned_and_writes_dirty_victim() {
        let pool = pool_with_cap(2);
        let a = pool.allocate().unwrap();
        let b = pool.allocate().unwrap();
        let c = pool.allocate().unwrap();

        pool.fetch_page(a).unwrap();
        pool.write_payload(a, &fill_payload(1)).unwrap();

        pool.fetch_page(b).unwrap();
        pool.write_payload(b, &fill_payload(2)).unwrap();
        pool.unpin(b).unwrap();

        pool.fetch_page(c).unwrap();
        assert!(pool.contains(a));
        assert!(pool.contains(c));
        assert!(!pool.contains(b));

        pool.unpin(a).unwrap();
        pool.unpin(c).unwrap();

        let mut disk = vec![0u8; PAGE_PAYLOAD_LEN];
        pool.with_manager_mut(|m| m.read_payload(b, &mut disk).unwrap());
        assert_eq!(disk, fill_payload(2));
    }

    #[test]
    fn eviction_fails_when_all_pinned() {
        let pool = pool_with_cap(1);
        let a = pool.allocate().unwrap();
        let b = pool.allocate().unwrap();
        pool.fetch_page(a).unwrap();
        let err = pool.fetch_page(b).unwrap_err();
        assert!(matches!(err, Error::InvalidPageOp { .. }));
        pool.unpin(a).unwrap();
    }

    #[test]
    fn clock_gives_second_chance_to_referenced() {
        let pool = pool_with_cap(2);
        let a = pool.allocate().unwrap();
        let b = pool.allocate().unwrap();
        let c = pool.allocate().unwrap();

        pool.fetch_page(a).unwrap();
        pool.unpin(a).unwrap();
        pool.fetch_page(b).unwrap();
        pool.unpin(b).unwrap();

        pool.test_set_clock(0, &[(a, true), (b, false)]);
        pool.fetch_page(c).unwrap();
        assert!(pool.contains(a));
        assert!(pool.contains(c));
        assert!(!pool.contains(b));
        pool.unpin(c).unwrap();
    }

    #[test]
    fn free_rejects_pinned_and_invalidates_cache() {
        let pool = pool_with_cap(2);
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();
        assert!(pool.free(id).unwrap_err().to_string().contains("pinned"));
        pool.unpin(id).unwrap();
        pool.free(id).unwrap();
        assert!(!pool.contains(id));
    }

    #[test]
    fn concurrent_fetch_unpin() {
        let pool = Arc::new(pool_with_cap(8));
        let mut ids = Vec::new();
        for _ in 0..4 {
            ids.push(pool.allocate().unwrap());
        }
        let ids = Arc::new(ids);

        let mut handles = Vec::new();
        for t in 0..8 {
            let pool = Arc::clone(&pool);
            let ids = Arc::clone(&ids);
            handles.push(thread::spawn(move || {
                for i in 0..40 {
                    let id = ids[(t + i) % ids.len()];
                    pool.fetch_page(id).unwrap();
                    let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
                    pool.read_payload(id, &mut buf).unwrap();
                    pool.unpin(id).unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert!(pool.cached_count() <= pool.capacity());
    }

    #[test]
    fn flush_io_failure_keeps_dirty_and_faults_pool() {
        let pool = BufferPool::new(
            mem_manager(Durability::Buffered),
            BufferPoolConfig::with_capacity(2),
        )
        .unwrap();
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();
        pool.write_payload(id, &fill_payload(9)).unwrap();
        pool.unpin(id).unwrap();

        pool.with_manager_mut(|m| {
            m.with_io_mut(|io| io.inject_fail_write_after(Some(0)));
        });

        let err = pool.flush_page(id).unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }));
        assert_eq!(pool.is_dirty(id), Some(true));
        assert!(matches!(
            pool.fetch_page(id).unwrap_err(),
            Error::Faulted { .. }
        ));
    }

    #[test]
    fn sync_failure_on_flush_all_faults_pool() {
        let pool = BufferPool::new(
            mem_manager(Durability::Buffered),
            BufferPoolConfig::with_capacity(2),
        )
        .unwrap();
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();
        pool.write_payload(id, &fill_payload(3)).unwrap();
        pool.unpin(id).unwrap();

        pool.with_manager_mut(|m| {
            m.with_io_mut(|io| io.inject_fail_next_sync(true));
        });
        let err = pool.flush_all().unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }));

        assert_eq!(pool.is_dirty(id), Some(true));
        assert!(matches!(
            pool.allocate().unwrap_err(),
            Error::Faulted { .. }
        ));
    }

    #[test]
    fn fetch_read_failure_does_not_install_frame() {
        let pool = pool_with_cap(2);
        let id = pool.allocate().unwrap();

        pool.with_manager_mut(|m| {
            m.with_io_mut(|io| io.inject_fail_read_after(Some(0)));
        });

        let err = pool.fetch_page(id).unwrap_err();
        assert!(matches!(err, Error::Io(_)));
        assert!(!pool.contains(id));

        pool.fetch_page(id).unwrap();
        pool.unpin(id).unwrap();
    }

    #[test]
    fn dirty_eviction_io_failure_leaves_victim_cached() {
        let pool = pool_with_cap(1);
        let a = pool.allocate().unwrap();
        let b = pool.allocate().unwrap();

        pool.fetch_page(a).unwrap();
        pool.write_payload(a, &fill_payload(4)).unwrap();
        pool.unpin(a).unwrap();

        pool.with_manager_mut(|m| {
            m.with_io_mut(|io| io.inject_fail_write_after(Some(0)));
        });

        let err = pool.fetch_page(b).unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }));

        assert!(pool.contains(a));
        assert_eq!(pool.is_dirty(a), Some(true));
        assert!(!pool.contains(b));
    }
}
