use crate::error::{Error, Result};
use crate::storage::codec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Durability {
    #[default]
    Buffered,

    Synchronous,
}

#[derive(Debug, Clone)]
pub struct DatabaseConfig {
    pub durability: Durability,

    pub max_key_len: u32,

    pub max_value_len: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            durability: Durability::Buffered,

            max_key_len: 16 * 1024 * 1024,
            max_value_len: 16 * 1024 * 1024,
        }
    }
}

impl DatabaseConfig {
    pub fn with_durability(durability: Durability) -> Self {
        Self {
            durability,
            ..Self::default()
        }
    }

    pub fn validate(&self) -> Result<()> {
        match codec::record_on_disk_size(self.max_key_len, self.max_value_len) {
            Ok(_) => Ok(()),
            Err(_) => Err(Error::invalid_config(
                "max_key_len + max_value_len overflow the on-disk size calculation",
            )),
        }
    }
}
