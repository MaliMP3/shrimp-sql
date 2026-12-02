//! Recovery of incomplete trailing writes.

use std::fs::OpenOptions;
use std::io::Write;

use shrimp_sql::storage::codec::{HEADER_SIZE, encode_header, encode_record};
use shrimp_sql::storage::record::Record;
use shrimp_sql::{Database, DatabaseConfig, Error};
use tempfile::tempdir;

fn write_valid_db_with_one_record(path: &std::path::Path) -> Vec<u8> {
    let record = Record::put(b"user:1".to_vec(), b"Carlos".to_vec());
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&encode_header());
    bytes.extend_from_slice(&encode_record(&record).unwrap());
    std::fs::write(path, &bytes).unwrap();
    bytes
}

#[test]
fn recovers_intact_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("ok.db");
    write_valid_db_with_one_record(&path);

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Carlos".to_vec()));
}

#[test]
fn truncates_incomplete_tail_at_various_positions() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("torn.db");
    let full = write_valid_db_with_one_record(&path);

    let second = encode_record(&Record::put(b"user:2".to_vec(), b"Ana".to_vec())).unwrap();
    let cut_points = [
        1usize,
        5,
        9,
        second.len() / 2,
        second.len().saturating_sub(1),
    ];

    for cut in cut_points {
        let mut bytes = full.clone();
        bytes.extend_from_slice(&second[..cut]);
        std::fs::write(&path, &bytes).unwrap();

        let db = Database::open(&path).unwrap();
        assert_eq!(
            db.get(b"user:1").unwrap(),
            Some(b"Carlos".to_vec()),
            "failed at cut={cut}"
        );
        assert_eq!(db.get(b"user:2").unwrap(), None, "failed at cut={cut}");

        let on_disk = std::fs::metadata(&path).unwrap().len();
        assert_eq!(on_disk, full.len() as u64, "failed at cut={cut}");
    }
}

#[test]
fn truncates_partial_prefix_only_tail() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("prefix.db");
    let mut bytes = write_valid_db_with_one_record(&path);
    bytes.push(1); // lone op byte of a torn record
    std::fs::write(&path, &bytes).unwrap();

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Carlos".to_vec()));
    let expected = HEADER_SIZE as usize
        + encode_record(&Record::put(b"user:1".to_vec(), b"Carlos".to_vec()))
            .unwrap()
            .len();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), expected as u64);
}

#[test]
fn append_failure_does_not_poison_index() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("consistent.db");

    {
        let db = Database::open(&path).unwrap();
        db.set(b"a", b"1").unwrap();
        db.flush().unwrap();
    }

    let before = std::fs::metadata(&path).unwrap().len();
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    // Fewer than 9 bytes: incomplete prefix tail, not corruption.
    file.write_all(&[1, 0, 0, 0, 10]).unwrap();
    drop(file);

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"a").unwrap(), Some(b"1".to_vec()));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), before);
}

#[test]
fn oversized_declared_length_at_eof_is_corruption() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("oversize.db");
    let mut bytes = write_valid_db_with_one_record(&path);

    // Full 9-byte prefix: Put, key_len=1_000_000, value_len=0. Within file
    // remainder but above a tight config max -> corruption, not truncation.
    bytes.extend_from_slice(&[1]);
    bytes.extend_from_slice(&1_000_000u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();

    let cfg = DatabaseConfig {
        max_key_len: 16,
        max_value_len: 16,
        ..DatabaseConfig::default()
    };
    let err = Database::open_with_config(&path, cfg).unwrap_err();
    assert!(matches!(err, Error::CorruptRecord { .. }));
}

#[test]
fn valid_prefix_short_body_is_incomplete_tail() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("short_body.db");
    let full = write_valid_db_with_one_record(&path);
    let second = encode_record(&Record::put(b"x".to_vec(), b"yy".to_vec())).unwrap();

    // Keep a complete valid prefix (9 bytes) but drop the body+crc.
    let mut bytes = full.clone();
    bytes.extend_from_slice(&second[..9]);
    std::fs::write(&path, &bytes).unwrap();

    let db = Database::open(&path).unwrap();
    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Carlos".to_vec()));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), full.len() as u64);
}
