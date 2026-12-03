#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum OpType {
    Put = 1,

    Delete = 2,
}

impl OpType {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Put),
            2 => Some(Self::Delete),
            _ => None,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub op: OpType,

    pub key: Vec<u8>,

    pub value: Vec<u8>,
}

impl Record {
    pub fn put(key: Vec<u8>, value: Vec<u8>) -> Self {
        Self {
            op: OpType::Put,
            key,
            value,
        }
    }

    pub fn delete(key: Vec<u8>) -> Self {
        Self {
            op: OpType::Delete,
            key,
            value: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordPosition {
    pub offset: u64,

    pub key_len: u32,

    pub value_len: u32,
}

impl RecordPosition {
    pub fn value_offset(self) -> u64 {
        self.offset + 9 + u64::from(self.key_len)
    }
}
