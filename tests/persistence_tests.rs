//! Persistence across process-equivalent open/close cycles.

use shrimp_sql::{Database, DatabaseConfig, Durability};
use tempfile::tempdir;

#[test]
fn survives_close_and_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("persist.db");

    {
        let db = Database::open(&path).unwrap();
        db.set(b"user:1", b"Carlos").unwrap();
        db.set(b"user:2", b"Ana").unwrap();
        db.set(b"user:3", b"Miguel").unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Carlos".to_vec()));
    assert_eq!(db.get(b"user:2").unwrap(), Some(b"Ana".to_vec()));
    assert_eq!(db.get(b"user:3").unwrap(), Some(b"Miguel".to_vec()));
}

#[test]
fn latest_update_wins_after_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("update.db");

    {
        let db = Database::open(&path).unwrap();
        db.set(b"counter", b"1").unwrap();
        db.set(b"counter", b"2").unwrap();
        db.set(b"counter", b"3").unwrap();
        db.flush().unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"counter").unwrap(), Some(b"3".to_vec()));
}

#[test]
fn deleted_keys_stay_gone_after_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("delete.db");

    {
        let db = Database::open(&path).unwrap();
        db.set(b"keep", b"yes").unwrap();
        db.set(b"drop", b"no").unwrap();
        db.delete(b"drop").unwrap();
        db.flush().unwrap();
    }

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"keep").unwrap(), Some(b"yes".to_vec()));
    assert_eq!(db.get(b"drop").unwrap(), None);
    assert_eq!(db.len().unwrap(), 1);
}

#[test]
fn synchronous_durability_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sync.db");
    let config = DatabaseConfig::with_durability(Durability::Synchronous);

    {
        let db = Database::open_with_config(&path, config.clone()).unwrap();
        db.set(b"s", b"ync").unwrap();
    }

    let db = Database::open_with_config(&path, config).unwrap();
    assert_eq!(db.get(b"s").unwrap(), Some(b"ync".to_vec()));
}
