//! Detection of invalid headers, versions, and checksums.

use shrimp_sql::storage::codec::{FORMAT_VERSION, HEADER_SIZE, encode_header, encode_record};
use shrimp_sql::storage::record::Record;
use shrimp_sql::{Database, DatabaseConfig, Error};
use tempfile::tempdir;

#[test]
fn rejects_invalid_magic() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("bad_magic.db");
    let mut header = encode_header();
    header[0] = b'X';
    std::fs::write(&path, header).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::InvalidHeader { .. }));
}

#[test]
fn rejects_truncated_header() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("short.db");
    std::fs::write(&path, b"SHRIMP").unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::InvalidHeader { .. }));
}

#[test]
fn rejects_incompatible_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("future.db");
    let mut header = encode_header();
    let future = (FORMAT_VERSION + 1).to_le_bytes();
    header[8..10].copy_from_slice(&future);
    std::fs::write(&path, header).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(
        err,
        Error::UnsupportedVersion {
            found,
            supported: FORMAT_VERSION
        } if found == FORMAT_VERSION + 1
    ));
}

#[test]
fn rejects_non_zero_flags() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("flags.db");
    let mut header = encode_header();
    header[12..16].copy_from_slice(&1u32.to_le_bytes());
    std::fs::write(&path, header).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::InvalidHeader { .. }));
}

#[test]
fn rejects_non_zero_reserved() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reserved.db");
    let mut header = encode_header();
    header[20] = 0x01;
    std::fs::write(&path, header).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::InvalidHeader { .. }));
}

#[test]
fn rejects_checksum_mismatch_in_middle() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("crc.db");

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&encode_header());
    let first = encode_record(&Record::put(b"good".to_vec(), b"one".to_vec())).unwrap();
    bytes.extend_from_slice(&first);

    let mut second = encode_record(&Record::put(b"bad".to_vec(), b"two".to_vec())).unwrap();
    let last = second.len() - 1;
    second[last] ^= 0xff;
    bytes.extend_from_slice(&second);

    let third = encode_record(&Record::put(b"after".to_vec(), b"x".to_vec())).unwrap();
    bytes.extend_from_slice(&third);
    std::fs::write(&path, &bytes).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::CorruptRecord { .. }));
}

#[test]
fn rejects_checksum_mismatch_at_end() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("crc_end.db");
    let mut bytes = encode_header().to_vec();
    let mut rec = encode_record(&Record::put(b"k".to_vec(), b"v".to_vec())).unwrap();
    let crc_index = rec.len() - 1;
    rec[crc_index] ^= 0xaa;
    bytes.extend_from_slice(&rec);
    std::fs::write(&path, &bytes).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::CorruptRecord { .. }));
}

#[test]
fn rejects_unknown_opcode_with_full_prefix() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("opcode.db");

    let mut bytes = encode_header().to_vec();
    bytes.extend_from_slice(&[99, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    std::fs::write(&path, &bytes).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::CorruptRecord { .. }));
}

#[test]
fn rejects_delete_with_nonzero_value_len() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("bad_delete.db");
    let mut bytes = encode_header().to_vec();
    // op=Delete(2), key_len=1, value_len=1
    bytes.extend_from_slice(&[2, 1, 0, 0, 0, 1, 0, 0, 0]);
    bytes.push(b'k');
    bytes.push(b'v');
    bytes.extend_from_slice(&0u32.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();

    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::CorruptRecord { .. }));
}

#[test]
fn empty_file_rejected() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("empty.db");
    std::fs::write(&path, []).unwrap();
    let err = Database::open(&path).unwrap_err();
    assert!(matches!(err, Error::InvalidHeader { .. }));
}

#[test]
fn header_only_file_opens_empty() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("header.db");
    std::fs::write(&path, encode_header()).unwrap();
    let db = Database::open(&path).unwrap();
    assert!(db.is_empty().unwrap());
    assert_eq!(std::fs::metadata(&path).unwrap().len(), HEADER_SIZE);
}

#[test]
fn corruption_at_start_of_log() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("start.db");
    let mut bytes = encode_header().to_vec();
    let mut rec = encode_record(&Record::put(b"k".to_vec(), b"v".to_vec())).unwrap();
    let last = rec.len() - 1;
    rec[last] ^= 0xff;
    bytes.extend_from_slice(&rec);
    std::fs::write(&path, bytes).unwrap();
    assert!(matches!(
        Database::open(&path).unwrap_err(),
        Error::CorruptRecord { .. }
    ));
}

#[test]
fn zero_limits_only_allow_empty_payloads() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("zero.db");
    let cfg = DatabaseConfig {
        max_key_len: 0,
        max_value_len: 0,
        ..DatabaseConfig::default()
    };
    let db = Database::open_with_config(&path, cfg).unwrap();
    db.set(b"", b"").unwrap();
    assert!(matches!(
        db.set(b"x", b"").unwrap_err(),
        Error::KeyTooLarge { .. }
    ));
}
