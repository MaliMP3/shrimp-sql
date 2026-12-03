pub mod btree;
pub mod buffer;
pub mod compact;
pub mod format;
#[cfg(test)]
mod hardening;
pub mod header;
pub mod id;
pub mod io;
pub mod manager;
pub mod superblock;
pub mod types;

pub use btree::{BTree, BTreeConfig, FILE_CATALOG_PAGE, MIN_POOL_FRAMES};
pub use buffer::{BufferPool, BufferPoolConfig};
pub use compact::{CompactReport, compact_btree_file, compact_btree_to};
pub use format::{
    FORMAT_VERSION, MAGIC, PAGE_HEADER_LEN, PAGE_HEADER_VERSION, PAGE_PAYLOAD_LEN, PAGE_SIZE,
};
pub use header::{
    PageHeader, compute_frame_checksum, decode_header, encode_header, seal_frame, verify_frame,
};
pub use id::PageId;
pub use io::{OsPagedFile, PagedIo, checked_range_end};
pub use manager::{PageManager, PageManagerConfig};
pub use superblock::Superblock;
pub use types::PageType;
