#[cfg(test)]
mod tests {
    use crate::config::Durability;
    use crate::error::Error;
    use crate::storage::page::btree::{BTree, BTreeConfig, MIN_POOL_FRAMES};
    use crate::storage::page::buffer::{BufferPool, BufferPoolConfig};
    use crate::storage::page::compact::{compact_btree_file, compact_btree_to};
    use crate::storage::page::format::{PAGE_PAYLOAD_LEN, PAGE_SIZE};
    use crate::storage::page::id::PageId;
    use crate::storage::page::io::{MemPagedFile, PagedIo};
    use crate::storage::page::manager::{PageManager, PageManagerConfig};
    use crate::storage::page::superblock::Superblock;
    use crate::storage::page::types::PageType;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::thread;

    fn tiny_cfg() -> BTreeConfig {
        BTreeConfig {
            max_key_len: 8,
            max_val_len: 8,
        }
    }

    fn mem_pool(frames: usize) -> Arc<BufferPool> {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        mem.write_at(0, &frame).unwrap();
        let manager = PageManager::from_io(
            PathBuf::from("mem://hardening"),
            Box::new(mem),
            PageManagerConfig::with_durability(Durability::Buffered),
        )
        .unwrap();
        Arc::new(BufferPool::new(manager, BufferPoolConfig::with_capacity(frames)).unwrap())
    }

    fn xorshift(state: &mut u32) -> u32 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *state = x;
        x
    }

    #[test]
    fn split_parent_allocate_failure_keeps_existing_keys() {
        let pool = mem_pool(8);
        let tree = BTree::create(Arc::clone(&pool), tiny_cfg()).unwrap();
        let cap = tiny_cfg().leaf_capacity();

        for i in 0..cap {
            let k = format!("{i:04}");
            tree.insert(k.as_bytes(), b"v").unwrap();
        }

        pool.with_manager_mut(|m| m.inject_allocate_fail_after(1));
        let err = tree
            .insert(format!("{cap:04}").as_bytes(), b"x")
            .unwrap_err();
        assert!(
            matches!(err, Error::InvalidPageOp { .. }),
            "expected allocate failure, got {err}"
        );

        assert_eq!(tree.len(), cap as u64);
        for i in 0..cap {
            let k = format!("{i:04}");
            assert_eq!(tree.get(k.as_bytes()).unwrap(), Some(b"v".to_vec()));
        }
        tree.validate().unwrap();
    }

    #[test]
    fn stress_many_inserts_gets_and_validate() {
        let tree = BTree::create(mem_pool(16), tiny_cfg()).unwrap();
        const N: u32 = 800;
        for i in 0..N {
            let k = format!("{i:04}");
            let v = format!("v{i}");
            tree.insert(k.as_bytes(), v.as_bytes()).unwrap();
        }
        for i in (0..N).rev() {
            let k = format!("{i:04}");
            let v = format!("v{i}");
            assert_eq!(tree.get(k.as_bytes()).unwrap(), Some(v.into_bytes()));
        }

        for i in (0..N).step_by(7) {
            let k = format!("{i:04}");
            tree.insert(k.as_bytes(), b"upd").unwrap();
        }
        assert_eq!(tree.len(), u64::from(N));
        tree.validate().unwrap();
        assert!(tree.root().as_u32() > 0);
    }

    #[test]
    fn property_random_insert_matches_model() {
        let tree = BTree::create(mem_pool(16), tiny_cfg()).unwrap();
        let mut model = std::collections::BTreeMap::<Vec<u8>, Vec<u8>>::new();
        let mut rng = 0x00C0_FFEEu32;
        for _ in 0..500 {
            let k = format!("{:04}", xorshift(&mut rng) % 200);
            let v = format!("{:02}", xorshift(&mut rng) % 50);
            tree.insert(k.as_bytes(), v.as_bytes()).unwrap();
            model.insert(k.into_bytes(), v.into_bytes());
        }
        assert_eq!(tree.len(), model.len() as u64);
        for (k, v) in &model {
            assert_eq!(tree.get(k).unwrap().as_deref(), Some(v.as_slice()));
        }

        for i in 0..20u32 {
            let k = format!("zz{i:02}");
            if !model.contains_key(k.as_bytes()) {
                assert_eq!(tree.get(k.as_bytes()).unwrap(), None);
            }
        }
        tree.validate().unwrap();
    }

    #[test]
    fn concurrent_stress_insert_get() {
        let tree = Arc::new(BTree::create(mem_pool(32), tiny_cfg()).unwrap());
        let mut handles = Vec::new();
        for t in 0..6 {
            let tree = Arc::clone(&tree);
            handles.push(thread::spawn(move || {
                for i in 0..80 {
                    let k = format!("t{t}{i:03}");
                    tree.insert(k.as_bytes(), b"y").unwrap();
                    assert_eq!(tree.get(k.as_bytes()).unwrap(), Some(b"y".to_vec()));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(tree.len(), 480);
        tree.validate().unwrap();
    }

    #[test]
    fn reopen_after_free_and_orphan_then_compact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reopen.db");
        {
            let tree = BTree::create_file(&path, Durability::Buffered, tiny_cfg(), 8).unwrap();
            for i in 0..40 {
                tree.insert(format!("{i:04}").as_bytes(), b"p").unwrap();
            }
            let orphan = tree.pool().allocate().unwrap();
            let freeme = tree.pool().allocate().unwrap();
            tree.pool().free(freeme).unwrap();
            assert_ne!(orphan, PageId(0));
            tree.flush().unwrap();
        }
        let tree = BTree::open_file(&path, Durability::Buffered, 8).unwrap();
        assert_eq!(tree.get(b"0003").unwrap(), Some(b"p".to_vec()));
        tree.validate().unwrap();

        let dest = dir.path().join("reopen-c.db");
        let report = compact_btree_to(&tree, &dest).unwrap();
        assert!(report.orphans_dropped >= 1);
        assert!(report.free_pages >= 1);
        let opened = BTree::open_file(&dest, Durability::Buffered, 8).unwrap();
        assert_eq!(opened.len(), 40);
        opened.validate().unwrap();
    }

    #[test]
    fn io_short_write_on_flush_faults_pool() {
        let pool = mem_pool(4);
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();
        pool.write_payload(id, &vec![0x5Au8; PAGE_PAYLOAD_LEN])
            .unwrap();
        pool.unpin(id).unwrap();
        pool.with_manager_mut(|m| {
            m.with_io_mut(|io| io.inject_fail_write_after(Some(0)));
        });
        let err = pool.flush_page(id).unwrap_err();
        assert!(matches!(err, Error::Faulted { .. }));
        assert_eq!(pool.is_dirty(id), Some(true));
        assert!(matches!(
            pool.allocate().unwrap_err(),
            Error::Faulted { .. }
        ));
    }

    #[test]
    fn page_manager_incomplete_tail_still_refused_on_open() {
        let mut mem = MemPagedFile::new();
        let sb = Superblock::fresh();
        let mut frame0 = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame0).unwrap();
        mem.write_at(0, &frame0).unwrap();
        mem.write_at(PAGE_SIZE as u64, &[9, 9, 9]).unwrap();
        let err = PageManager::from_io(
            PathBuf::from("mem://tail"),
            Box::new(mem),
            PageManagerConfig::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::InconsistentPageFile { .. }));
    }

    #[test]
    fn compact_file_stress_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        {
            let tree = BTree::create_file(&path, Durability::Buffered, tiny_cfg(), 12).unwrap();
            for i in 0..120 {
                tree.insert(format!("k{i:03}").as_bytes(), b"z").unwrap();
            }
            for _ in 0..5 {
                let p = tree.pool().allocate().unwrap();
                tree.pool().free(p).unwrap();
            }
            tree.flush().unwrap();
        }
        let report = compact_btree_file(&path, 12).unwrap();
        assert!(report.pages_after < report.pages_before || report.free_pages > 0);
        let tree = BTree::open_file(&path, Durability::Buffered, 12).unwrap();
        assert_eq!(tree.len(), 120);
        tree.validate().unwrap();
        assert_eq!(tree.get(b"k042").unwrap(), Some(b"z".to_vec()));
    }

    #[test]
    fn free_list_and_page_type_helpers() {
        let pool = mem_pool(MIN_POOL_FRAMES.max(4));
        let a = pool.allocate().unwrap();
        let b = pool.allocate().unwrap();
        pool.free(a).unwrap();
        pool.with_manager_mut(|m| {
            assert_eq!(m.page_type(b).unwrap(), PageType::RawData);
            assert_eq!(m.page_type(a).unwrap(), PageType::Free);
            let free = m.free_list_pages().unwrap();
            assert_eq!(free, vec![a]);
        });
    }
}
