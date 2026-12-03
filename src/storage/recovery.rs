use crate::config::DatabaseConfig;
use crate::error::{Error, Result};
use crate::index::MemoryIndex;
use crate::storage::codec::{
    HEADER_SIZE, RECORD_PREFIX_SIZE, decode_record_body, decode_record_prefix, record_on_disk_size,
    validate_lengths,
};
use crate::storage::file::DatabaseFile;
use crate::storage::record::{OpType, RecordPosition};

#[derive(Debug)]
pub struct RecoveryReport {
    pub index: MemoryIndex,

    pub valid_len: u64,

    pub truncated_incomplete_tail: bool,
}

pub fn recover(file: &mut DatabaseFile, config: &DatabaseConfig) -> Result<RecoveryReport> {
    file.read_and_validate_header()?;

    let file_len = file.len()?;
    let mut offset = HEADER_SIZE;
    let mut index = MemoryIndex::new();
    let mut truncated = false;

    while offset < file_len {
        let remaining = file_len - offset;

        if remaining < RECORD_PREFIX_SIZE {
            truncated = true;
            break;
        }

        let mut prefix_buf = [0u8; RECORD_PREFIX_SIZE as usize];
        file.read_at(offset, &mut prefix_buf)?;

        let prefix = decode_record_prefix(&prefix_buf, offset)?;

        validate_lengths(
            offset,
            prefix.key_len,
            prefix.value_len,
            config.max_key_len,
            config.max_value_len,
        )?;

        let needed = record_on_disk_size(prefix.key_len, prefix.value_len)?;
        if remaining < needed {
            truncated = true;
            break;
        }

        let body_len = (prefix.key_len as usize)
            .checked_add(prefix.value_len as usize)
            .and_then(|n| n.checked_add(4))
            .ok_or_else(|| Error::CorruptRecord {
                offset,
                reason: "record body length overflow".into(),
            })?;

        let mut body = vec![0u8; body_len];
        file.read_at(offset + RECORD_PREFIX_SIZE, &mut body)?;

        let record = decode_record_body(offset, prefix, &body)?;

        match record.op {
            OpType::Put => {
                index.insert(
                    record.key,
                    RecordPosition {
                        offset,
                        key_len: prefix.key_len,
                        value_len: prefix.value_len,
                    },
                );
            }
            OpType::Delete => {
                index.remove(&record.key);
            }
        }

        offset = offset
            .checked_add(needed)
            .ok_or_else(|| Error::CorruptRecord {
                offset,
                reason: "file offset overflow while scanning".into(),
            })?;
    }

    if truncated {
        file.truncate(offset)?;

        file.sync_all()?;
    }

    Ok(RecoveryReport {
        index,
        valid_len: offset,
        truncated_incomplete_tail: truncated,
    })
}
