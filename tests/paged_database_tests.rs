use shrimp_sql::{BTreeConfig, Database, Durability, Error, PagedDatabase, PagedDatabaseConfig};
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
