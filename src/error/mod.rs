//! Typed errors for ShrimpSQL.

use thiserror::Error;

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors that can occur while operating on a ShrimpSQL database.
#[derive(Debug, Error)]
pub enum Error {
    /// Underlying operating-system I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The file header is missing, truncated, or not a ShrimpSQL database.
    #[error("invalid database header: {reason}")]
    InvalidHeader {
        /// Human-readable explanation of the header failure.
        reason: String,
    },

    /// The on-disk format version is newer (or otherwise unsupported).
    #[error("unsupported format version {found}; this build supports version {supported}")]
    UnsupportedVersion {
        /// Version number found in the file.
        found: u16,
        /// Version supported by this build.
        supported: u16,
    },

    /// A record failed validation (length, opcode, checksum, or size overflow).
    #[error("corrupt record at offset {offset}: {reason}")]
    CorruptRecord {
        /// Byte offset of the offending record.
        offset: u64,
        /// Human-readable explanation.
        reason: String,
    },

    /// Caller-supplied key exceeds the configured maximum length.
    #[error("key too large: {size} bytes (max {max})")]
    KeyTooLarge {
        /// Actual key length in bytes.
        size: usize,
        /// Configured maximum.
        max: usize,
    },

    /// Caller-supplied value exceeds the configured maximum length.
    #[error("value too large: {size} bytes (max {max})")]
    ValueTooLarge {
        /// Actual value length in bytes.
        size: usize,
        /// Configured maximum.
        max: usize,
    },

    /// [`DatabaseConfig`] values are inconsistent or unsafe.
    #[error("invalid database config: {reason}")]
    InvalidConfig {
        /// Human-readable explanation.
        reason: String,
    },

    /// The database handle was closed and can no longer be used.
    #[error("database is closed")]
    Closed,

    /// The handle entered an unrecoverable fault state (for example a failed
    /// rollback after a write error). Further operations are refused.
    #[error("database faulted: {reason}")]
    Faulted {
        /// Why the handle was marked faulted.
        reason: String,
    },

    /// CLI or API usage error (invalid arguments).
    #[error("{0}")]
    Usage(String),
}

impl Error {
    /// Build a [`Error::Faulted`] value.
    pub fn faulted(reason: impl Into<String>) -> Self {
        Self::Faulted {
            reason: reason.into(),
        }
    }

    /// Build a [`Error::InvalidConfig`] value.
    pub fn invalid_config(reason: impl Into<String>) -> Self {
        Self::InvalidConfig {
            reason: reason.into(),
        }
    }
}
