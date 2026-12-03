use crate::error::{Error, Result};
use crate::storage::record::{OpType, Record};
use crc32fast::Hasher;

pub const MAGIC: &[u8; 8] = b"SHRIMPSQ";

pub const FORMAT_VERSION: u16 = 1;

pub const HEADER_SIZE: u64 = 32;

pub const RECORD_PREFIX_SIZE: u64 = 9;

pub const RECORD_CRC_SIZE: u64 = 4;

pub fn encode_header() -> [u8; HEADER_SIZE as usize] {
    let mut buf = [0u8; HEADER_SIZE as usize];
    buf[0..8].copy_from_slice(MAGIC);
    buf[8..10].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    buf[10..12].copy_from_slice(&(HEADER_SIZE as u16).to_le_bytes());

    buf
}

pub fn decode_header(buf: &[u8]) -> Result<()> {
    if buf.len() < HEADER_SIZE as usize {
        return Err(Error::InvalidHeader {
            reason: format!(
                "header too short: got {} bytes, need {HEADER_SIZE}",
                buf.len()
            ),
        });
    }

    if &buf[0..8] != MAGIC.as_slice() {
        return Err(Error::InvalidHeader {
            reason: format!("bad magic bytes: {:?}", &buf[0..8]),
        });
    }

    let version = u16::from_le_bytes([buf[8], buf[9]]);
    if version != FORMAT_VERSION {
        return Err(Error::UnsupportedVersion {
            found: version,
            supported: FORMAT_VERSION,
        });
    }

    let header_len = u16::from_le_bytes([buf[10], buf[11]]);
    if u64::from(header_len) != HEADER_SIZE {
        return Err(Error::InvalidHeader {
            reason: format!("unexpected header length {header_len}, expected {HEADER_SIZE}"),
        });
    }

    let flags = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
    if flags != 0 {
        return Err(Error::InvalidHeader {
            reason: format!("unsupported header flags {flags:#x}; v1 requires 0"),
        });
    }

    if buf[16..32].iter().any(|b| *b != 0) {
        return Err(Error::InvalidHeader {
            reason: "non-zero reserved header bytes (16..32)".into(),
        });
    }

    Ok(())
}

pub fn record_checksum(op: OpType, key: &[u8], value: &[u8]) -> u32 {
    let mut hasher = Hasher::new();
    hasher.update(&[op.as_u8()]);
    hasher.update(&(key.len() as u32).to_le_bytes());
    hasher.update(&(value.len() as u32).to_le_bytes());
    hasher.update(key);
    hasher.update(value);
    hasher.finalize()
}

pub fn encode_record(record: &Record) -> Result<Vec<u8>> {
    let key_len = u32::try_from(record.key.len()).map_err(|_| Error::KeyTooLarge {
        size: record.key.len(),
        max: u32::MAX as usize,
    })?;
    let value_len = u32::try_from(record.value.len()).map_err(|_| Error::ValueTooLarge {
        size: record.value.len(),
        max: u32::MAX as usize,
    })?;

    if record.op == OpType::Delete && value_len != 0 {
        return Err(Error::CorruptRecord {
            offset: 0,
            reason: "delete record must have empty value".into(),
        });
    }

    let total = record_on_disk_size(key_len, value_len)? as usize;
    let crc = record_checksum(record.op, &record.key, &record.value);

    let mut out = Vec::with_capacity(total);
    out.push(record.op.as_u8());
    out.extend_from_slice(&key_len.to_le_bytes());
    out.extend_from_slice(&value_len.to_le_bytes());
    out.extend_from_slice(&record.key);
    out.extend_from_slice(&record.value);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

pub fn record_on_disk_size(key_len: u32, value_len: u32) -> Result<u64> {
    RECORD_PREFIX_SIZE
        .checked_add(u64::from(key_len))
        .and_then(|n| n.checked_add(u64::from(value_len)))
        .and_then(|n| n.checked_add(RECORD_CRC_SIZE))
        .ok_or_else(|| Error::CorruptRecord {
            offset: 0,
            reason: "record size calculation overflowed".into(),
        })
}

#[derive(Debug, Clone, Copy)]
pub struct RecordPrefix {
    pub op: OpType,

    pub key_len: u32,

    pub value_len: u32,
}

pub fn decode_record_prefix(buf: &[u8], offset: u64) -> Result<RecordPrefix> {
    if buf.len() < RECORD_PREFIX_SIZE as usize {
        return Err(Error::CorruptRecord {
            offset,
            reason: "truncated record prefix".into(),
        });
    }

    let op = OpType::from_u8(buf[0]).ok_or_else(|| Error::CorruptRecord {
        offset,
        reason: format!("unknown op type {}", buf[0]),
    })?;

    let key_len = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]);
    let value_len = u32::from_le_bytes([buf[5], buf[6], buf[7], buf[8]]);

    if op == OpType::Delete && value_len != 0 {
        return Err(Error::CorruptRecord {
            offset,
            reason: "delete record must have value_len 0".into(),
        });
    }

    Ok(RecordPrefix {
        op,
        key_len,
        value_len,
    })
}

pub fn validate_lengths(
    offset: u64,
    key_len: u32,
    value_len: u32,
    max_key_len: u32,
    max_value_len: u32,
) -> Result<()> {
    if key_len > max_key_len {
        return Err(Error::CorruptRecord {
            offset,
            reason: format!("key_len {key_len} exceeds max {max_key_len}"),
        });
    }
    if value_len > max_value_len {
        return Err(Error::CorruptRecord {
            offset,
            reason: format!("value_len {value_len} exceeds max {max_value_len}"),
        });
    }

    let _ = record_on_disk_size(key_len, value_len).map_err(|err| match err {
        Error::CorruptRecord { reason, .. } => Error::CorruptRecord { offset, reason },
        other => other,
    })?;
    Ok(())
}

pub fn decode_record_body(offset: u64, prefix: RecordPrefix, body: &[u8]) -> Result<Record> {
    let needed = (prefix.key_len as usize)
        .checked_add(prefix.value_len as usize)
        .and_then(|n| n.checked_add(4))
        .ok_or_else(|| Error::CorruptRecord {
            offset,
            reason: "record body length overflow".into(),
        })?;

    if body.len() < needed {
        return Err(Error::CorruptRecord {
            offset,
            reason: "truncated record body".into(),
        });
    }

    let key_end = prefix.key_len as usize;
    let value_end = key_end + prefix.value_len as usize;
    let key = body[..key_end].to_vec();
    let value = body[key_end..value_end].to_vec();
    let crc = u32::from_le_bytes([
        body[value_end],
        body[value_end + 1],
        body[value_end + 2],
        body[value_end + 3],
    ]);

    let expected = record_checksum(prefix.op, &key, &value);
    if crc != expected {
        return Err(Error::CorruptRecord {
            offset,
            reason: format!("checksum mismatch: stored {crc:#x}, computed {expected:#x}"),
        });
    }

    Ok(Record {
        op: prefix.op,
        key,
        value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let encoded = encode_header();
        decode_header(&encoded).expect("header should decode");
    }

    #[test]
    fn record_roundtrip() {
        let record = Record::put(b"alpha".to_vec(), b"beta".to_vec());
        let bytes = encode_record(&record).unwrap();
        let prefix = decode_record_prefix(&bytes, 0).unwrap();
        let body = &bytes[RECORD_PREFIX_SIZE as usize..];
        let decoded = decode_record_body(0, prefix, body).unwrap();
        assert_eq!(decoded, record);
    }

    #[test]
    fn bad_magic_rejected() {
        let mut buf = encode_header();
        buf[0] = b'X';
        assert!(matches!(
            decode_header(&buf),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn non_zero_flags_rejected() {
        let mut buf = encode_header();
        buf[12] = 1;
        assert!(matches!(
            decode_header(&buf),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn non_zero_reserved_rejected() {
        let mut buf = encode_header();
        buf[31] = 0xaa;
        assert!(matches!(
            decode_header(&buf),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn record_size_checked() {
        assert!(record_on_disk_size(1, 1).is_ok());
    }
}
