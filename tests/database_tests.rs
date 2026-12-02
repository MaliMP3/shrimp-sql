//! Core CRUD and concurrency tests for ShrimpSQL.

use std::sync::Arc;
use std::thread;

use shrimp_sql::{Database, DatabaseConfig, Durability, Error};
use tempfile::tempdir;

fn open_temp() -> (tempfile::TempDir, Database) {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("test.db");
    let db = Database::open(&path).expect("open");
    (dir, db)
}

#[test]
fn create_empty_database() {
    let (_dir, db) = open_temp();
    assert!(db.is_empty().unwrap());
    assert_eq!(db.len().unwrap(), 0);
    assert!(db.path().unwrap().exists());
}

#[test]
fn insert_and_get() {
    let (_dir, db) = open_temp();
    db.set(b"user:1", b"Carlos").unwrap();
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Carlos".to_vec()));
}

#[test]
fn get_missing_key() {
    let (_dir, db) = open_temp();
    assert_eq!(db.get(b"nope").unwrap(), None);
}

#[test]
fn update_record() {
    let (_dir, db) = open_temp();
    db.set(b"k", b"v1").unwrap();
    db.set(b"k", b"v2").unwrap();
    assert_eq!(db.get(b"k").unwrap(), Some(b"v2".to_vec()));
}

#[test]
fn delete_record() {
    let (_dir, db) = open_temp();
    db.set(b"k", b"v").unwrap();
    db.delete(b"k").unwrap();
    assert_eq!(db.get(b"k").unwrap(), None);
    assert!(!db.exists(b"k").unwrap());
}

#[test]
fn delete_is_idempotent() {
    let (_dir, db) = open_temp();
    db.delete(b"missing").unwrap();
}

#[test]
fn insert_many_keys_and_scan() {
    let (_dir, db) = open_temp();
    for i in 0..50 {
        let key = format!("k{i}");
        let val = format!("v{i}");
        db.set(key.as_bytes(), val.as_bytes()).unwrap();
    }
    assert_eq!(db.len().unwrap(), 50);
    let mut entries = db.scan().unwrap();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(entries.len(), 50);
    assert_eq!(entries[0].0, b"k0");
}

#[test]
fn empty_key_and_value_allowed() {
    let (_dir, db) = open_temp();
    db.set(b"", b"").unwrap();
    assert_eq!(db.get(b"").unwrap(), Some(Vec::new()));
    assert!(db.exists(b"").unwrap());
}

#[test]
fn rejects_oversized_key() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("limits.db");
    let config = DatabaseConfig {
        max_key_len: 4,
        max_value_len: 1024,
        durability: Durability::Buffered,
    };
    let db = Database::open_with_config(&path, config).unwrap();
    let err = db.set(b"12345", b"x").unwrap_err();
    assert!(matches!(err, Error::KeyTooLarge { .. }));
}

#[test]
fn rejects_oversized_value() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("limits.db");
    let config = DatabaseConfig {
        max_key_len: 1024,
        max_value_len: 3,
        durability: Durability::Buffered,
    };
    let db = Database::open_with_config(&path, config).unwrap();
    let err = db.set(b"k", b"abcd").unwrap_err();
    assert!(matches!(err, Error::ValueTooLarge { .. }));
}

#[test]
fn config_validate_accepts_defaults() {
    DatabaseConfig::default().validate().unwrap();
    DatabaseConfig {
        max_key_len: 0,
        max_value_len: 0,
        ..DatabaseConfig::default()
    }
    .validate()
    .unwrap();
}

#[test]
fn concurrent_sets_within_process() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("concurrent.db");
    let db = Arc::new(Database::open(&path).unwrap());

    let mut handles = Vec::new();
    for t in 0..8 {
        let db = Arc::clone(&db);
        handles.push(thread::spawn(move || {
            for i in 0..25 {
                let key = format!("t{t}-{i}");
                let val = format!("v{t}-{i}");
                db.set(key.as_bytes(), val.as_bytes()).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    assert_eq!(db.len().unwrap(), 8 * 25);
    assert_eq!(db.get(b"t3-10").unwrap(), Some(b"v3-10".to_vec()));
}

#[test]
fn exists_and_flush() {
    let (_dir, db) = open_temp();
    assert!(!db.exists(b"a").unwrap());
    db.set(b"a", b"1").unwrap();
    assert!(db.exists(b"a").unwrap());
    db.flush().unwrap();
}

#[test]
fn open_or_create_is_idempotent() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("once.db");
    {
        let db = Database::open(&path).unwrap();
        db.set(b"k", b"v").unwrap();
        db.flush().unwrap();
    }
    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"k").unwrap(), Some(b"v".to_vec()));
}

#[test]
fn operations_after_close_fail() {
    let (_dir, db) = open_temp();
    db.set(b"a", b"1").unwrap();
    db.close().unwrap();
    assert!(matches!(db.get(b"a").unwrap_err(), Error::Closed));
    assert!(matches!(db.delete(b"a").unwrap_err(), Error::Closed));
    assert!(matches!(db.flush().unwrap_err(), Error::Closed));
    db.close().unwrap();
}
