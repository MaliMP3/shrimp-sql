#![forbid(unsafe_code)]
#![allow(unused_crate_dependencies)]

pub mod config;
pub mod engine;
pub mod error;
pub mod index;
pub mod query;
pub mod relational;
pub mod shell;
pub mod storage;

pub use config::{DatabaseConfig, Durability};
pub use engine::{Database, PagedDatabase, PagedDatabaseConfig};
pub use error::{Error, Result};
pub use storage::page::{BTreeConfig, CompactReport};
