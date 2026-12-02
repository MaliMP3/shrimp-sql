//! Database configuration and durability policy.

use crate::error::{Error, Result};
use crate::storage::codec;

/// How aggressively writes are synchronized to stable storage.
///
/// These policies describe *intent*, not absolute hardware durability.
/// Even [`Durability::Synchronous`] only requests that the operating system
/// flush file data; it cannot protect against disk firmware lying about
/// completion or against physical media failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Durability {
    /// Writes go through the OS page cache. Data may be lost if the process
    /// or machine crashes before the OS flushes dirty pages. Call
    /// [`crate::Database::flush`] when you need a coarser sync point.
    #[default]
    Buffered,

    /// After each successful append, request `sync_data` so the write is
    /// pushed to the device before the API call returns. Higher latency;
    /// still not a full ACID durability guarantee.
    Synchronous,
}

/// Tunables applied when opening or creating a database.
///
/// Length fields are `u32` because that is what format v1 stores on disk.
/// A value of `0` means only empty keys/values are accepted.
#[derive(Debug, Clone)]
pub struct DatabaseConfig {
    /// Durability policy for confirmed writes.
    pub durability: Durability,
    /// Maximum accepted key length in bytes (enforced on write and recovery).
    pub max_key_len: u32,
    /// Maximum accepted value length in bytes (enforced on write and recovery).
    pub max_value_len: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            durability: Durability::Buffered,
            // 16 MiB caps reduce risk of huge allocations from corrupt lengths.
            // Justified as a practical default, not a format hard limit (u32).
            max_key_len: 16 * 1024 * 1024,
            max_value_len: 16 * 1024 * 1024,
        }
    }
}

impl DatabaseConfig {
    /// Create a config with the given durability and default size limits.
    pub fn with_durability(durability: Durability) -> Self {
        Self {
            durability,
            ..Self::default()
        }
    }

    /// Validate that this config can safely drive encode/decode and recovery.
    ///
    /// Checks that the largest allowed record size is computable without
    /// integer overflow. `0` limits are valid (empty payloads only).
    pub fn validate(&self) -> Result<()> {
        match codec::record_on_disk_size(self.max_key_len, self.max_value_len) {
            Ok(_) => Ok(()),
            Err(_) => Err(Error::invalid_config(
                "max_key_len + max_value_len overflow the on-disk size calculation",
            )),
        }
    }
}
