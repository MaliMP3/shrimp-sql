use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use shrimp_sql::config::Durability;
use shrimp_sql::storage::page::{
    BTree, BTreeConfig, BufferPool, BufferPoolConfig, PAGE_PAYLOAD_LEN, PageId, PageManager,
    PageManagerConfig, compact_btree_to,
};
use tempfile::TempDir;

const POOL_FRAMES: usize = 64;

fn tiny_cfg() -> BTreeConfig {
    BTreeConfig {
        max_key_len: 16,
        max_val_len: 16,
    }
}

fn mgr_config() -> PageManagerConfig {
    PageManagerConfig::with_durability(Durability::Buffered)
}

fn fresh_manager(dir: &TempDir, name: &str) -> PageManager {
    let path = dir.path().join(name);
    PageManager::create(&path, mgr_config()).expect("create PageManager")
}

fn fresh_pool(dir: &TempDir, name: &str, frames: usize) -> Arc<BufferPool> {
    let mgr = fresh_manager(dir, name);
    Arc::new(BufferPool::new(mgr, BufferPoolConfig::with_capacity(frames)).expect("pool"))
}

fn fill_payload(seed: u8) -> Vec<u8> {
    vec![seed; PAGE_PAYLOAD_LEN]
}

fn unique_path(dir: &Path, prefix: &str) -> PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    dir.join(format!("{prefix}-{n}.db"))
}

fn populate_tree(tree: &BTree, n: u32) {
    for i in 0..n {
        let k = format!("{i:08}");
        let v = format!("{i:08}");
        tree.insert(k.as_bytes(), v.as_bytes()).unwrap();
    }
}

fn bench_page_manager(c: &mut Criterion) {
    let mut group = c.benchmark_group("page_manager");
    group.sample_size(30);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));

    group.bench_function("allocate_free_pair", |b| {
        let dir = TempDir::new().unwrap();
        let mut pm = fresh_manager(&dir, "alloc.db");
        b.iter(|| {
            let id = pm.allocate().unwrap();
            pm.free(black_box(id)).unwrap();
        });
    });

    group.bench_function("write_read_payload", |b| {
        let dir = TempDir::new().unwrap();
        let mut pm = fresh_manager(&dir, "rw.db");
        let id = pm.allocate().unwrap();
        let payload = fill_payload(0xA5);
        let mut out = vec![0u8; PAGE_PAYLOAD_LEN];
        b.iter(|| {
            pm.write_payload(id, black_box(&payload)).unwrap();
            pm.read_payload(id, &mut out).unwrap();
            black_box(&out);
        });
    });

    group.throughput(Throughput::Elements(64));
    group.bench_function("allocate_64_then_free_all", |b| {
        let dir = TempDir::new().unwrap();
        let mut pm = fresh_manager(&dir, "batch.db");
        b.iter(|| {
            let mut ids = Vec::with_capacity(64);
            for _ in 0..64 {
                ids.push(pm.allocate().unwrap());
            }
            for id in ids.into_iter().rev() {
                pm.free(id).unwrap();
            }
            black_box(pm.page_count().unwrap());
        });
    });

    group.finish();
}

fn bench_buffer_pool(c: &mut Criterion) {
    let mut group = c.benchmark_group("buffer_pool");
    group.sample_size(30);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));

    group.bench_function("cache_hit_read", |b| {
        let dir = TempDir::new().unwrap();
        let pool = fresh_pool(&dir, "hit.db", POOL_FRAMES);
        let id = pool.allocate().unwrap();
        pool.fetch_page(id).unwrap();
        pool.write_payload(id, &fill_payload(1)).unwrap();
        pool.unpin(id).unwrap();
        pool.fetch_page(id).unwrap();
        pool.unpin(id).unwrap();
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        b.iter(|| {
            pool.fetch_page(id).unwrap();
            pool.read_payload(id, &mut buf).unwrap();
            pool.unpin(id).unwrap();
            black_box(&buf);
        });
    });

    group.bench_function("cache_miss_evict_read", |b| {
        let dir = TempDir::new().unwrap();
        let pool = fresh_pool(&dir, "miss.db", 4);
        let mut ids = Vec::new();
        for i in 0..16u8 {
            let id = pool.allocate().unwrap();
            pool.fetch_page(id).unwrap();
            pool.write_payload(id, &fill_payload(i)).unwrap();
            pool.unpin(id).unwrap();
            ids.push(id);
        }
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        let mut idx = 0usize;
        b.iter(|| {
            let id = ids[idx % ids.len()];
            idx += 1;
            pool.fetch_page(id).unwrap();
            pool.read_payload(id, &mut buf).unwrap();
            pool.unpin(id).unwrap();
            black_box(&buf);
        });
    });

    group.bench_function("flush_all_dirty_16", |b| {
        let dir = TempDir::new().unwrap();
        let pool = fresh_pool(&dir, "flush.db", POOL_FRAMES);
        let mut ids = Vec::new();
        for i in 0..16u8 {
            let id = pool.allocate().unwrap();
            pool.fetch_page(id).unwrap();
            pool.write_payload(id, &fill_payload(i)).unwrap();
            pool.unpin(id).unwrap();
            ids.push(id);
        }
        b.iter(|| {
            for (i, id) in ids.iter().enumerate() {
                pool.fetch_page(*id).unwrap();
                pool.write_payload(*id, &fill_payload(i as u8)).unwrap();
                pool.unpin(*id).unwrap();
            }
            pool.flush_all().unwrap();
        });
    });

    group.finish();
}

fn bench_btree(c: &mut Criterion) {
    let mut group = c.benchmark_group("btree");
    group.sample_size(20);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));

    for &n in &[100u32, 1_000, 5_000] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(format!("build-{n}.db"));
        let tree =
            BTree::create_file(&path, Durability::Buffered, tiny_cfg(), POOL_FRAMES).unwrap();
        let t0 = Instant::now();
        populate_tree(&tree, n);
        tree.flush().unwrap();
        let elapsed = t0.elapsed();
        eprintln!(
            "btree_build_oneshot n={n} elapsed_ms={:.3} height_hint_root={} len={}",
            elapsed.as_secs_f64() * 1000.0,
            tree.root(),
            tree.len()
        );
    }

    group.sample_size(15);
    for &n in &[100u32, 1_000, 5_000] {
        group.bench_with_input(BenchmarkId::new("insert_one_into_size", n), &n, |b, &n| {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join(format!("steady-ins-{n}.db"));
            let tree =
                BTree::create_file(&path, Durability::Buffered, tiny_cfg(), POOL_FRAMES).unwrap();
            populate_tree(&tree, n);
            tree.flush().unwrap();
            let mut extra = 0u32;
            b.iter(|| {
                let k = format!("x{extra:07}");
                extra = extra.wrapping_add(1);
                tree.insert(k.as_bytes(), b"v").unwrap();
            });
        });
    }
    group.sample_size(20);

    for &n in &[100u32, 1_000, 5_000] {
        group.throughput(Throughput::Elements(1));
        group.bench_with_input(BenchmarkId::new("get_existing_size", n), &n, |b, &n| {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join(format!("get-{n}.db"));
            let tree =
                BTree::create_file(&path, Durability::Buffered, tiny_cfg(), POOL_FRAMES).unwrap();
            populate_tree(&tree, n);
            tree.flush().unwrap();
            let mut i = 0u32;
            b.iter(|| {
                let k = format!("{:08}", i % n);
                i = i.wrapping_add(1);
                black_box(tree.get(k.as_bytes()).unwrap());
            });
        });
    }

    group.finish();
}

fn bench_compaction(c: &mut Criterion) {
    let mut group = c.benchmark_group("compaction");
    group.sample_size(10);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));

    {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("compact-sample.db");
        let dest = dir.path().join("compact-sample-out.db");
        let tree = BTree::create_file(&src, Durability::Buffered, tiny_cfg(), POOL_FRAMES).unwrap();
        populate_tree(&tree, 1_000);
        let mut holes = Vec::new();
        for _ in 0..32 {
            holes.push(tree.pool().allocate().unwrap());
        }
        for p in holes {
            tree.pool().free(p).unwrap();
        }
        let orphan = tree.pool().allocate().unwrap();
        assert_ne!(orphan, PageId(0));
        tree.flush().unwrap();
        let t0 = Instant::now();
        let report = compact_btree_to(&tree, &dest).unwrap();
        let elapsed = t0.elapsed();
        let src_len = std::fs::metadata(&src).unwrap().len();
        let dest_len = std::fs::metadata(&dest).unwrap().len();
        eprintln!(
            "compaction_sample n=1000 free_allocs=32 orphan=1 elapsed_ms={:.3} \
             pages_before={} pages_after={} live={} free={} orphans_dropped={} \
             bytes_before={src_len} bytes_after={dest_len}",
            elapsed.as_secs_f64() * 1000.0,
            report.pages_before,
            report.pages_after,
            report.live_pages,
            report.free_pages,
            report.orphans_dropped
        );
    }

    group.bench_function("compact_to_1000_keys_with_holes", |b| {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("c-src.db");
        let tree = BTree::create_file(&src, Durability::Buffered, tiny_cfg(), POOL_FRAMES).unwrap();
        populate_tree(&tree, 1_000);
        let mut holes = Vec::new();
        for _ in 0..32 {
            holes.push(tree.pool().allocate().unwrap());
        }
        for p in holes {
            tree.pool().free(p).unwrap();
        }
        let _ = tree.pool().allocate().unwrap();
        tree.flush().unwrap();

        b.iter(|| {
            let dest = unique_path(dir.path(), "c-dst");
            let report = compact_btree_to(&tree, &dest).unwrap();
            black_box(report);
            let _ = std::fs::remove_file(&dest);
        });
    });

    group.finish();
}

fn bench_pool_vs_manager(c: &mut Criterion) {
    let mut group = c.benchmark_group("pool_vs_manager");
    group.sample_size(15);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));
    group.throughput(Throughput::Elements(128));

    group.bench_function("manager_direct_rw_128_pages", |b| {
        let dir = TempDir::new().unwrap();
        let mut pm = fresh_manager(&dir, "direct.db");
        let mut ids = Vec::new();
        for _ in 0..128 {
            ids.push(pm.allocate().unwrap());
        }
        let payload = fill_payload(0x11);
        let mut out = vec![0u8; PAGE_PAYLOAD_LEN];
        b.iter(|| {
            for id in &ids {
                pm.write_payload(*id, black_box(&payload)).unwrap();
            }
            for id in &ids {
                pm.read_payload(*id, &mut out).unwrap();
            }
            black_box(&out);
        });
    });

    group.bench_function("pool_rw_128_pages_cap64", |b| {
        let dir = TempDir::new().unwrap();
        let pool = fresh_pool(&dir, "pool.db", POOL_FRAMES);
        let mut ids = Vec::new();
        for i in 0..128u8 {
            let id = pool.allocate().unwrap();
            pool.fetch_page(id).unwrap();
            pool.write_payload(id, &fill_payload(i)).unwrap();
            pool.unpin(id).unwrap();
            ids.push(id);
        }
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        b.iter(|| {
            for (i, id) in ids.iter().enumerate() {
                pool.fetch_page(*id).unwrap();
                pool.write_payload(*id, &fill_payload(i as u8)).unwrap();
                pool.unpin(*id).unwrap();
            }
            for id in &ids {
                pool.fetch_page(*id).unwrap();
                pool.read_payload(*id, &mut buf).unwrap();
                pool.unpin(*id).unwrap();
            }
            black_box(&buf);
        });
    });

    group.bench_function("pool_rw_32_pages_cap64_hot", |b| {
        let dir = TempDir::new().unwrap();
        let pool = fresh_pool(&dir, "hot.db", POOL_FRAMES);
        let mut ids = Vec::new();
        for i in 0..32u8 {
            let id = pool.allocate().unwrap();
            pool.fetch_page(id).unwrap();
            pool.write_payload(id, &fill_payload(i)).unwrap();
            pool.unpin(id).unwrap();
            ids.push(id);
        }
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        b.iter(|| {
            for (i, id) in ids.iter().enumerate() {
                pool.fetch_page(*id).unwrap();
                pool.write_payload(*id, &fill_payload(i as u8)).unwrap();
                pool.unpin(*id).unwrap();
            }
            for id in &ids {
                pool.fetch_page(*id).unwrap();
                pool.read_payload(*id, &mut buf).unwrap();
                pool.unpin(*id).unwrap();
            }
            black_box(&buf);
        });
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_page_manager,
    bench_buffer_pool,
    bench_btree,
    bench_compaction,
    bench_pool_vs_manager
);
criterion_main!(benches);
