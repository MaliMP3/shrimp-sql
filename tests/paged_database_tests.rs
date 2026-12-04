use shrimp_sql::{
    BTreeConfig, CompactReport, Database, Durability, Error, PagedDatabase, PagedDatabaseConfig,
};
use tempfile::tempdir;

#[test]
fn create_put_get_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paged.db");
    {
        let db = PagedDatabase::create(&path).unwrap();
        db.put(b"user:1", b"Ana").unwrap();
        db.put(b"user:2", b"Bo").unwrap();
        assert!(db.exists(b"user:1").unwrap());
        assert_eq!(db.len().unwrap(), 2);
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open(&path).unwrap();
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Ana".to_vec()));
    assert_eq!(db.get(b"user:2").unwrap(), Some(b"Bo".to_vec()));
    db.validate().unwrap();
    db.close().unwrap();
}

#[test]
fn put_updates_existing_key() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("upd.db");
    let db = PagedDatabase::create(&path).unwrap();
    db.put(b"k", b"v1").unwrap();
    db.put(b"k", b"v2").unwrap();
    assert_eq!(db.get(b"k").unwrap(), Some(b"v2".to_vec()));
    assert_eq!(db.len().unwrap(), 1);
}

#[test]
fn synchronous_durability_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sync.db");
    let cfg = PagedDatabaseConfig::with_durability(Durability::Synchronous);
    {
        let db = PagedDatabase::create_with_config(&path, cfg.clone()).unwrap();
        db.put(b"a", b"1").unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open_with_config(&path, cfg).unwrap();
    assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
}

#[test]
fn open_or_create_creates_then_opens() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("ooc.db");
    assert!(!path.exists());
    {
        let db = PagedDatabase::open_or_create(&path).unwrap();
        db.put(b"x", b"y").unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open_or_create(&path).unwrap();
    assert_eq!(db.get(b"x").unwrap(), Some(b"y".to_vec()));
}

#[test]
fn open_v1_file_errors_and_leaves_bytes_untouched() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    {
        let db = Database::open(&path).unwrap();
        db.set(b"legacy", b"data").unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    assert!(before.starts_with(b"SHRIMPSQ"));

    let err = PagedDatabase::open(&path).unwrap_err();
    assert!(
        matches!(err, Error::InvalidHeader { .. }),
        "expected InvalidHeader, got {err}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let err = PagedDatabase::open_or_create(&path).unwrap_err();
    assert!(matches!(err, Error::InvalidHeader { .. }));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "open_or_create must not alter v1 bytes"
    );

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"legacy").unwrap(), Some(b"data".to_vec()));
    db.close().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn rejects_oversized_key_value() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("lim.db");
    let cfg = PagedDatabaseConfig {
        durability: Durability::Buffered,
        pool_frames: 8,
        btree: BTreeConfig {
            max_key_len: 4,
            max_val_len: 4,
        },
    };
    let db = PagedDatabase::create_with_config(&path, cfg).unwrap();
    assert!(matches!(
        db.put(b"12345", b"x").unwrap_err(),
        Error::KeyTooLarge { .. }
    ));
    assert!(matches!(
        db.put(b"k", b"12345").unwrap_err(),
        Error::ValueTooLarge { .. }
    ));
}

#[test]
fn ops_after_close_fail() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cl.db");
    let db = PagedDatabase::create(&path).unwrap();
    db.put(b"a", b"1").unwrap();
    db.close().unwrap();
    db.close().unwrap();
    assert!(matches!(db.get(b"a").unwrap_err(), Error::Closed));
    assert!(matches!(db.put(b"b", b"2").unwrap_err(), Error::Closed));
    assert!(matches!(db.flush().unwrap_err(), Error::Closed));
    assert!(matches!(db.validate().unwrap_err(), Error::Closed));
}

#[test]
fn many_puts_then_validate() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("many.db");
    let db = PagedDatabase::create(&path).unwrap();
    for i in 0..200u32 {
        let k = format!("{i:04}");
        db.put(k.as_bytes(), b"v").unwrap();
    }
    assert_eq!(db.len().unwrap(), 200);
    db.validate().unwrap();
    assert_eq!(db.get(b"0042").unwrap(), Some(b"v".to_vec()));
}

#[test]
fn compact_report_is_publicly_importable() {
    let report = CompactReport {
        pages_before: 10,
        pages_after: 4,
        live_pages: 3,
        free_pages: 2,
        orphans_dropped: 1,
    };
    assert_eq!(report.pages_after, report.live_pages + 1);

    let via_page: shrimp_sql::storage::page::CompactReport = report.clone();
    assert_eq!(via_page, report);

    let via_compact_mod: shrimp_sql::storage::page::compact::CompactReport = report;
    assert_eq!(via_compact_mod.orphans_dropped, 1);
}

#[test]
fn compact_public_api_preserves_keys_and_config() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("pub-compact.db");
    let cfg = PagedDatabaseConfig {
        durability: Durability::Synchronous,
        pool_frames: 20,
        btree: BTreeConfig {
            max_key_len: 16,
            max_val_len: 16,
        },
    };
    let db = PagedDatabase::create_with_config(&path, cfg.clone()).unwrap();
    for i in 0..30u32 {
        db.put(format!("k{i:02}").as_bytes(), b"x").unwrap();
    }
    let before = std::fs::metadata(&path).unwrap().len();
    let report = db.compact().unwrap();
    assert!(report.pages_after <= report.pages_before);
    assert_eq!(db.config().unwrap(), cfg);
    assert_eq!(db.get(b"k07").unwrap(), Some(b"x".to_vec()));
    let after = std::fs::metadata(&path).unwrap().len();
    assert!(after <= before);
    db.close().unwrap();
}

#[test]
fn scan_prefix_empty_partial_none_and_order() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("scan.db");
    let db = PagedDatabase::create(&path).unwrap();
    db.put(b"user:2", b"Bo").unwrap();
    db.put(b"user:1", b"Ana").unwrap();
    db.put(b"cfg:x", b"1").unwrap();

    let all = db.scan_prefix(b"").unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.windows(2).all(|w| w[0].0 < w[1].0));

    let users = db.scan_prefix(b"user:").unwrap();
    assert_eq!(
        users,
        vec![
            (b"user:1".to_vec(), b"Ana".to_vec()),
            (b"user:2".to_vec(), b"Bo".to_vec()),
        ]
    );
    assert!(db.scan_prefix(b"missing").unwrap().is_empty());
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Ana".to_vec()));
}

#[test]
fn scan_prefix_persists_across_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("scan-reopen.db");
    {
        let db = PagedDatabase::create_with_config(
            &path,
            PagedDatabaseConfig {
                durability: Durability::Buffered,
                pool_frames: 16,
                btree: BTreeConfig {
                    max_key_len: 16,
                    max_val_len: 16,
                },
            },
        )
        .unwrap();
        for i in 0..50u32 {
            db.put(format!("k{i:02}").as_bytes(), b"v").unwrap();
        }
        db.put(b"zz", b"end").unwrap();
        let mid = db.scan_prefix(b"k1").unwrap();
        assert!(!mid.is_empty());
        assert!(mid.iter().all(|(k, _)| k.starts_with(b"k1")));
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open(&path).unwrap();
    let rows = db.scan_prefix(b"k0").unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|(k, _)| k.starts_with(b"k0")));
    assert_eq!(db.scan_prefix(b"").unwrap().len(), 51);
    db.validate().unwrap();
}
