//! Logical record types stored in the append-only log.

/// Operation encoded in each physical record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum OpType {
    /// Insert or replace the value for a key.
    Put = 1,
    /// Tombstone: mark the key as deleted.
    Delete = 2,
}

impl OpType {
    /// Parse an operation byte, returning `None` for unknown values.
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Put),
            2 => Some(Self::Delete),
            _ => None,
        }
    }

    /// Encode as a single byte.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// A decoded logical record (key/value payload).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Operation performed by this record.
    pub op: OpType,
    /// Key bytes.
    pub key: Vec<u8>,
    /// Value bytes (empty for deletes).
    pub value: Vec<u8>,
}

impl Record {
    /// Build a put record.
    pub fn put(key: Vec<u8>, value: Vec<u8>) -> Self {
        Self {
            op: OpType::Put,
            key,
            value,
        }
    }

    /// Build a delete (tombstone) record. Value must be empty on disk.
    pub fn delete(key: Vec<u8>) -> Self {
        Self {
            op: OpType::Delete,
            key,
            value: Vec::new(),
        }
    }
}

/// Location of the latest live record for a key inside the data file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordPosition {
    /// Absolute byte offset of the record start within the file.
    pub offset: u64,
    /// Key length as stored on disk.
    pub key_len: u32,
    /// Value length as stored on disk.
    pub value_len: u32,
}

impl RecordPosition {
    /// Absolute offset where the value bytes begin.
    pub fn value_offset(self) -> u64 {
        // Fixed record prefix is 9 bytes (op + key_len + value_len).
        self.offset + 9 + u64::from(self.key_len)
    }
}
