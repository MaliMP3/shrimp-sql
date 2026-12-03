use std::sync::Arc;
use std::time::Instant;

use shrimp_sql::config::Durability;
use shrimp_sql::storage::page::{
    BTree, BTreeConfig, BufferPool, BufferPoolConfig, PAGE_PAYLOAD_LEN, PageManager,
    PageManagerConfig, compact_btree_to,
};
use tempfile::TempDir;

fn cfg() -> BTreeConfig {
    BTreeConfig {
        max_key_len: 16,
        max_val_len: 16,
    }
}

fn fill(seed: u8) -> Vec<u8> {
    vec![seed; PAGE_PAYLOAD_LEN]
}

fn populate(tree: &BTree, n: u32) {
    for i in 0..n {
        let k = format!("{i:08}");
        tree.insert(k.as_bytes(), k.as_bytes()).unwrap();
    }
}

fn median_ns(mut xs: Vec<u128>) -> f64 {
    xs.sort_unstable();
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2] as f64
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) as f64 / 2.0
    }
}

fn main() {
    let dir = TempDir::new().unwrap();

    {
        let path = dir.path().join("get5k.db");
        let tree = BTree::create_file(&path, Durability::Buffered, cfg(), 64).unwrap();
        populate(&tree, 5_000);
        tree.flush().unwrap();
        let mut samples = Vec::new();
        for i in 0..2_000u32 {
            let k = format!("{:08}", i % 5_000);
            let t0 = Instant::now();
            let _ = tree.get(k.as_bytes()).unwrap();
            samples.push(t0.elapsed().as_nanos());
        }
        println!(
            "oneshot get_existing_size/5000 median_ns={:.0} n_samples={}",
            median_ns(samples),
            2000
        );
    }

    {
        let src = dir.path().join("c-src.db");
        let tree = BTree::create_file(&src, Durability::Buffered, cfg(), 64).unwrap();
        populate(&tree, 1_000);
        let mut holes = Vec::new();
        for _ in 0..32 {
            holes.push(tree.pool().allocate().unwrap());
        }
        for p in holes {
            tree.pool().free(p).unwrap();
        }
        let _ = tree.pool().allocate().unwrap();
        tree.flush().unwrap();
        let dest0 = dir.path().join("c0.db");
        let report = compact_btree_to(&tree, &dest0).unwrap();
        let src_len = std::fs::metadata(&src).unwrap().len();
        let dest_len = std::fs::metadata(&dest0).unwrap().len();
        println!(
            "oneshot compaction_sample pages_before={} pages_after={} live={} free={} orphans={} bytes_before={} bytes_after={}",
            report.pages_before,
            report.pages_after,
            report.live_pages,
            report.free_pages,
            report.orphans_dropped,
            src_len,
            dest_len
        );
        let mut samples = Vec::new();
        for i in 0..5 {
            let dest = dir.path().join(format!("c-timed-{i}.db"));
            let t0 = Instant::now();
            let _ = compact_btree_to(&tree, &dest).unwrap();
            samples.push(t0.elapsed().as_nanos());
        }
        println!(
            "oneshot compact_to_1000_keys_with_holes median_ms={:.3}",
            median_ns(samples) / 1_000_000.0
        );
    }

    {
        let mut pm = PageManager::create(
            dir.path().join("direct.db"),
            PageManagerConfig::with_durability(Durability::Buffered),
        )
        .unwrap();
        let mut ids = Vec::new();
        for _ in 0..128 {
            ids.push(pm.allocate().unwrap());
        }
        let payload = fill(0x11);
        let mut out = vec![0u8; PAGE_PAYLOAD_LEN];
        let mut samples = Vec::new();
        for _ in 0..20 {
            let t0 = Instant::now();
            for id in &ids {
                pm.write_payload(*id, &payload).unwrap();
            }
            for id in &ids {
                pm.read_payload(*id, &mut out).unwrap();
            }
            samples.push(t0.elapsed().as_nanos());
        }
        println!(
            "oneshot manager_direct_rw_128_pages median_ms={:.3}",
            median_ns(samples) / 1_000_000.0
        );
    }
    {
        let mgr = PageManager::create(
            dir.path().join("pool.db"),
            PageManagerConfig::with_durability(Durability::Buffered),
        )
        .unwrap();
        let pool = Arc::new(BufferPool::new(mgr, BufferPoolConfig::with_capacity(64)).unwrap());
        let mut ids = Vec::new();
        for i in 0..128u8 {
            let id = pool.allocate().unwrap();
            pool.fetch_page(id).unwrap();
            pool.write_payload(id, &fill(i)).unwrap();
            pool.unpin(id).unwrap();
            ids.push(id);
        }
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        let mut samples = Vec::new();
        for _ in 0..20 {
            let t0 = Instant::now();
            for (i, id) in ids.iter().enumerate() {
                pool.fetch_page(*id).unwrap();
                pool.write_payload(*id, &fill(i as u8)).unwrap();
                pool.unpin(*id).unwrap();
            }
            for id in &ids {
                pool.fetch_page(*id).unwrap();
                pool.read_payload(*id, &mut buf).unwrap();
                pool.unpin(*id).unwrap();
            }
            samples.push(t0.elapsed().as_nanos());
        }
        println!(
            "oneshot pool_rw_128_pages_cap64 median_ms={:.3}",
            median_ns(samples) / 1_000_000.0
        );
    }
    {
        let mgr = PageManager::create(
            dir.path().join("hot.db"),
            PageManagerConfig::with_durability(Durability::Buffered),
        )
        .unwrap();
        let pool = Arc::new(BufferPool::new(mgr, BufferPoolConfig::with_capacity(64)).unwrap());
        let mut ids = Vec::new();
        for i in 0..32u8 {
            let id = pool.allocate().unwrap();
            pool.fetch_page(id).unwrap();
            pool.write_payload(id, &fill(i)).unwrap();
            pool.unpin(id).unwrap();
            ids.push(id);
        }
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        let mut samples = Vec::new();
        for _ in 0..50 {
            let t0 = Instant::now();
            for (i, id) in ids.iter().enumerate() {
                pool.fetch_page(*id).unwrap();
                pool.write_payload(*id, &fill(i as u8)).unwrap();
                pool.unpin(*id).unwrap();
            }
            for id in &ids {
                pool.fetch_page(*id).unwrap();
                pool.read_payload(*id, &mut buf).unwrap();
                pool.unpin(*id).unwrap();
            }
            samples.push(t0.elapsed().as_nanos());
        }
        println!(
            "oneshot pool_rw_32_pages_cap64_hot median_ms={:.3}",
            median_ns(samples) / 1_000_000.0
        );
    }
}
