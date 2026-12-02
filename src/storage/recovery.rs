//! Open-time recovery: scan the append-only log and rebuild the index.
//!
//! # Policy (format v1)
//!
//! - Incomplete **tail**: not enough bytes left for a full record *after* a
//!   prefix that already passed opcode + configured max-length checks.
//!   Those trailing bytes are truncated and the file is synced.
//! - Corruption: invalid opcode, delete with non-zero value_len, lengths above
//!   configured maxima, size overflow, or checksum mismatch on a record that
//!   has all of its bytes present (including when it is the last record).
//!
//! Format limitation: a torn write that leaves a full 9-byte prefix with
//! garbage lengths above the configured maxima is reported as corruption, not
//! as an incomplete tail. Distinguishing those cases safely would need a
//! stronger framing primitive (for example a record length header with its
//! own checksum) in a future format version.

use crate::config::DatabaseConfig;
use crate::error::{Error, Result};
use crate::index::MemoryIndex;
use crate::storage::codec::{
    HEADER_SIZE, RECORD_PREFIX_SIZE, decode_record_body, decode_record_prefix, record_on_disk_size,
    validate_lengths,
};
use crate::storage::file::DatabaseFile;
use crate::storage::record::{OpType, RecordPosition};

/// Outcome of scanning the data file.
#[derive(Debug)]
pub struct RecoveryReport {
    /// Rebuilt in-memory index of live keys.
    pub index: MemoryIndex,
    /// Byte length of valid data after optional tail truncation.
    pub valid_len: u64,
    /// `true` when an incomplete trailing record was removed.
    pub truncated_incomplete_tail: bool,
}

/// Scan `file` from the header onward, validating every complete record.
pub fn recover(file: &mut DatabaseFile, config: &DatabaseConfig) -> Result<RecoveryReport> {
    file.read_and_validate_header()?;

    let file_len = file.len()?;
    let mut offset = HEADER_SIZE;
    let mut index = MemoryIndex::new();
    let mut truncated = false;

    while offset < file_len {
        let remaining = file_len - offset;

        // Not enough bytes for a prefix → incomplete tail.
        if remaining < RECORD_PREFIX_SIZE {
            truncated = true;
            break;
        }

        let mut prefix_buf = [0u8; RECORD_PREFIX_SIZE as usize];
        file.read_at(offset, &mut prefix_buf)?;

        // Invalid opcode / delete invariant with a full prefix is corruption.
        let prefix = decode_record_prefix(&prefix_buf, offset)?;

        // Lengths above maxima (or overflowing size math) are corruption even
        // at EOF. See module docs for the format limitation.
        validate_lengths(
            offset,
            prefix.key_len,
            prefix.value_len,
            config.max_key_len,
            config.max_value_len,
        )?;

        let needed = record_on_disk_size(prefix.key_len, prefix.value_len)?;
        if remaining < needed {
            // Prefix is well-formed and within limits, but the body/CRC was
            // not fully written. Safe incomplete-tail case.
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

        // Full bytes present: checksum failure is corruption, never truncated.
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
        // Sync failure after truncate must surface; do not ignore it.
        file.sync_all()?;
    }

    Ok(RecoveryReport {
        index,
        valid_len: offset,
        truncated_incomplete_tail: truncated,
    })
}
