use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid database header: {reason}")]
    InvalidHeader { reason: String },

    #[error("unsupported format version {found}; this build supports version {supported}")]
    UnsupportedVersion { found: u16, supported: u16 },

    #[error("corrupt record at offset {offset}: {reason}")]
    CorruptRecord { offset: u64, reason: String },

    #[error("corrupt page (id={page_id:?}): {reason}")]
    CorruptPage {
        page_id: Option<u32>,

        reason: String,
    },

    #[error("inconsistent page file: {reason}")]
    InconsistentPageFile { reason: String },

    #[error("inconsistent free list: {reason}")]
    InconsistentFreeList { reason: String },

    #[error("invalid page operation: {reason}")]
    InvalidPageOp { reason: String },

    #[error("corrupt b-tree: {reason}")]
    CorruptBTree { reason: String },

    #[error("key too large: {size} bytes (max {max})")]
    KeyTooLarge { size: usize, max: usize },

    #[error("value too large: {size} bytes (max {max})")]
    ValueTooLarge { size: usize, max: usize },

    #[error("invalid database config: {reason}")]
    InvalidConfig { reason: String },

    #[error("database is closed")]
    Closed,

    #[error("database faulted: {reason}")]
    Faulted { reason: String },

    #[error("{0}")]
    Usage(String),
}

impl Error {
    pub fn faulted(reason: impl Into<String>) -> Self {
        Self::Faulted {
            reason: reason.into(),
        }
    }

    pub fn invalid_config(reason: impl Into<String>) -> Self {
        Self::InvalidConfig {
            reason: reason.into(),
        }
    }
}
