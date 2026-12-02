//! Physical storage: file I/O, binary codec, and recovery.

pub mod backend;
pub mod codec;
pub mod file;
pub mod record;
pub mod recovery;

pub use file::DatabaseFile;
pub use record::{OpType, Record, RecordPosition};
pub use recovery::{RecoveryReport, recover};
