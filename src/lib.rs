//! ShrimpSQL — a from-scratch key-value database engine.
//!
//! Phase 1 provides an append-only binary log, an in-memory HashMap index,
//! crash recovery for incomplete trailing writes, and a simple CRUD API.
//!
//! ```no_run
//! use shrimp_sql::Database;
//!
//! let db = Database::open("./data/shrimp.db")?;
//! db.set(b"user:1", b"Carlos")?;
//! assert_eq!(db.get(b"user:1")?, Some(b"Carlos".to_vec()));
//! db.flush()?;
//! # Ok::<(), shrimp_sql::Error>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod config;
pub mod engine;
pub mod error;
pub mod index;
pub mod storage;

pub use config::{DatabaseConfig, Durability};
pub use engine::Database;
pub use error::{Error, Result};
