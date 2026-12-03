use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use crate::error::{Error, Result};
use crate::storage::page::format::{FORMAT_VERSION, MAGIC, PAGE_HEADER_LEN, PAGE_SIZE};
use crate::storage::page::header::{PageHeader, seal_frame, verify_frame};
use crate::storage::page::id::PageId;
use crate::storage::page::types::PageType;

const OFF_MAGIC: usize = 0;
const OFF_FORMAT_VERSION: usize = 8;
const OFF_RESERVED_U16: usize = 10;
const OFF_PAGE_SIZE: usize = 12;
const OFF_PAGE_COUNT: usize = 16;
const OFF_FREE_LIST_HEAD: usize = 20;
const OFF_FLAGS: usize = 24;
const OFF_RESERVED_U32: usize = 28;
const PAYLOAD_FIXED_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    pub format_version: u16,

    pub page_size: u32,

    pub page_count: u32,

    pub free_list_head: u32,

    pub flags: u32,
}

impl Superblock {
    pub fn fresh() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            page_size: PAGE_SIZE as u32,
            page_count: 1,
            free_list_head: 0,
            flags: 0,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.format_version != FORMAT_VERSION {
            return Err(Error::UnsupportedVersion {
                found: self.format_version,
                supported: FORMAT_VERSION,
            });
        }
        if self.page_size as usize != PAGE_SIZE {
            return Err(Error::InvalidHeader {
                reason: format!(
                    "unsupported page_size {}; v2.0 requires {PAGE_SIZE}",
                    self.page_size
                ),
            });
        }
        if self.page_count == 0 {
            return Err(Error::InvalidHeader {
                reason: "page_count must be at least 1 (Superblock)".into(),
            });
        }
        if self.flags != 0 {
            return Err(Error::InvalidHeader {
                reason: format!(
                    "unsupported superblock flags {:#x}; v2.0 requires 0",
                    self.flags
                ),
            });
        }
        if self.free_list_head != 0 && self.free_list_head >= self.page_count {
            return Err(Error::InvalidHeader {
                reason: format!(
                    "free_list_head {} is out of range for page_count {}",
                    self.free_list_head, self.page_count
                ),
            });
        }
        Ok(())
    }

    pub fn encode_frame(&self, frame: &mut [u8]) -> Result<()> {
        self.validate()?;
        if frame.len() != PAGE_SIZE {
            return Err(Error::CorruptPage {
                page_id: Some(0),
                reason: format!(
                    "frame length {} is not PAGE_SIZE ({PAGE_SIZE})",
                    frame.len()
                ),
            });
        }

        frame.fill(0);
        let payload = &mut frame[PAGE_HEADER_LEN..];
        payload[OFF_MAGIC..OFF_MAGIC + 8].copy_from_slice(MAGIC);
        payload[OFF_FORMAT_VERSION..OFF_FORMAT_VERSION + 2]
            .copy_from_slice(&self.format_version.to_le_bytes());
        payload[OFF_RESERVED_U16..OFF_RESERVED_U16 + 2].copy_from_slice(&0u16.to_le_bytes());
        payload[OFF_PAGE_SIZE..OFF_PAGE_SIZE + 4].copy_from_slice(&self.page_size.to_le_bytes());
        payload[OFF_PAGE_COUNT..OFF_PAGE_COUNT + 4].copy_from_slice(&self.page_count.to_le_bytes());
        payload[OFF_FREE_LIST_HEAD..OFF_FREE_LIST_HEAD + 4]
            .copy_from_slice(&self.free_list_head.to_le_bytes());
        payload[OFF_FLAGS..OFF_FLAGS + 4].copy_from_slice(&self.flags.to_le_bytes());
        payload[OFF_RESERVED_U32..OFF_RESERVED_U32 + 4].copy_from_slice(&0u32.to_le_bytes());

        let header = PageHeader::new(PageType::Superblock, PageId::SUPERBLOCK);
        seal_frame(&header, frame)?;
        Ok(())
    }

    pub fn decode_frame(frame: &[u8]) -> Result<Self> {
        let header = verify_frame(frame, Some(PageId::SUPERBLOCK))?;
        if header.page_type != PageType::Superblock {
            return Err(Error::CorruptPage {
                page_id: Some(0),
                reason: format!("page 0 must be Superblock, found {:?}", header.page_type),
            });
        }
        if header.generation != 0 {
            return Err(Error::CorruptPage {
                page_id: Some(0),
                reason: format!(
                    "unsupported superblock generation {}; v2.0 requires 0",
                    header.generation
                ),
            });
        }

        let payload = &frame[PAGE_HEADER_LEN..];
        if payload.len() < PAYLOAD_FIXED_LEN {
            return Err(Error::CorruptPage {
                page_id: Some(0),
                reason: "superblock payload truncated".into(),
            });
        }

        let magic = &payload[OFF_MAGIC..OFF_MAGIC + 8];
        if magic != MAGIC.as_slice() {
            return Err(Error::InvalidHeader {
                reason: format!("bad paged magic bytes: {magic:?}"),
            });
        }

        let format_version =
            u16::from_le_bytes([payload[OFF_FORMAT_VERSION], payload[OFF_FORMAT_VERSION + 1]]);
        let reserved_u16 =
            u16::from_le_bytes([payload[OFF_RESERVED_U16], payload[OFF_RESERVED_U16 + 1]]);
        if reserved_u16 != 0 {
            return Err(Error::InvalidHeader {
                reason: format!("non-zero superblock reserved u16 ({reserved_u16})"),
            });
        }

        let page_size = u32::from_le_bytes([
            payload[OFF_PAGE_SIZE],
            payload[OFF_PAGE_SIZE + 1],
            payload[OFF_PAGE_SIZE + 2],
            payload[OFF_PAGE_SIZE + 3],
        ]);
        let page_count = u32::from_le_bytes([
            payload[OFF_PAGE_COUNT],
            payload[OFF_PAGE_COUNT + 1],
            payload[OFF_PAGE_COUNT + 2],
            payload[OFF_PAGE_COUNT + 3],
        ]);
        let free_list_head = u32::from_le_bytes([
            payload[OFF_FREE_LIST_HEAD],
            payload[OFF_FREE_LIST_HEAD + 1],
            payload[OFF_FREE_LIST_HEAD + 2],
            payload[OFF_FREE_LIST_HEAD + 3],
        ]);
        let flags = u32::from_le_bytes([
            payload[OFF_FLAGS],
            payload[OFF_FLAGS + 1],
            payload[OFF_FLAGS + 2],
            payload[OFF_FLAGS + 3],
        ]);
        let reserved_u32 = u32::from_le_bytes([
            payload[OFF_RESERVED_U32],
            payload[OFF_RESERVED_U32 + 1],
            payload[OFF_RESERVED_U32 + 2],
            payload[OFF_RESERVED_U32 + 3],
        ]);
        if reserved_u32 != 0 {
            return Err(Error::InvalidHeader {
                reason: format!("non-zero superblock reserved u32 ({reserved_u32:#x})"),
            });
        }

        if payload[PAYLOAD_FIXED_LEN..].iter().any(|b| *b != 0) {
            return Err(Error::InvalidHeader {
                reason: "non-zero bytes in superblock reserved payload tail".into(),
            });
        }

        let sb = Self {
            format_version,
            page_size,
            page_count,
            free_list_head,
            flags,
        };
        sb.validate()?;
        Ok(sb)
    }

    pub fn create_file(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let sb = Self::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame)?;

        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(&frame)?;
        file.sync_all()?;
        Ok(sb)
    }

    pub fn load_from_file(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let meta_len = file.metadata()?.len();
        if meta_len < PAGE_SIZE as u64 {
            return Err(Error::InvalidHeader {
                reason: format!("paged file shorter than one page ({meta_len} < {PAGE_SIZE})"),
            });
        }

        let mut frame = [0u8; PAGE_SIZE];
        file.read_exact(&mut frame)?;
        Self::decode_frame(&frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::codec as v1_codec;
    use crate::storage::page::header::encode_header;
    use tempfile::tempdir;

    #[test]
    fn fresh_defaults() {
        let sb = Superblock::fresh();
        assert_eq!(sb.format_version, FORMAT_VERSION);
        assert_eq!(sb.page_size as usize, PAGE_SIZE);
        assert_eq!(sb.page_count, 1);
        assert_eq!(sb.free_list_head, 0);
        assert_eq!(sb.flags, 0);
        sb.validate().unwrap();
    }

    #[test]
    fn encode_decode_roundtrip() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        let decoded = Superblock::decode_frame(&frame).unwrap();
        assert_eq!(decoded, sb);
    }

    #[test]
    fn create_and_load_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("paged.db");
        let created = Superblock::create_file(&path).unwrap();
        let loaded = Superblock::load_from_file(&path).unwrap();
        assert_eq!(created, loaded);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), PAGE_SIZE as u64);
    }

    #[test]
    fn rejects_checksum_corruption() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        frame[200] ^= 0xff;
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn rejects_bad_magic() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        frame[PAGE_HEADER_LEN] = b'X';

        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::CorruptPage { .. })
        ));

        frame[PAGE_HEADER_LEN] = b'X';
        let header = PageHeader::new(PageType::Superblock, PageId::SUPERBLOCK);
        seal_frame(&header, &mut frame).unwrap();
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn rejects_unsupported_version() {
        let mut sb = Superblock::fresh();
        sb.format_version = FORMAT_VERSION + 1;

        let mut frame = [0u8; PAGE_SIZE];
        assert!(matches!(
            sb.encode_frame(&mut frame),
            Err(Error::UnsupportedVersion { .. })
        ));
    }

    #[test]
    fn rejects_wrong_page_size_in_payload() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        let payload = &mut frame[PAGE_HEADER_LEN..];
        payload[OFF_PAGE_SIZE..OFF_PAGE_SIZE + 4].copy_from_slice(&8192u32.to_le_bytes());
        let header = PageHeader::new(PageType::Superblock, PageId::SUPERBLOCK);
        seal_frame(&header, &mut frame).unwrap();
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn rejects_non_zero_flags() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        let payload = &mut frame[PAGE_HEADER_LEN..];
        payload[OFF_FLAGS..OFF_FLAGS + 4].copy_from_slice(&1u32.to_le_bytes());
        let header = PageHeader::new(PageType::Superblock, PageId::SUPERBLOCK);
        seal_frame(&header, &mut frame).unwrap();
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn rejects_non_zero_reserved_and_tail() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        frame[PAGE_HEADER_LEN + OFF_RESERVED_U16] = 1;
        let header = PageHeader::new(PageType::Superblock, PageId::SUPERBLOCK);
        seal_frame(&header, &mut frame).unwrap();
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::InvalidHeader { .. })
        ));

        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();
        frame[PAGE_SIZE - 1] = 0x7f;
        seal_frame(&header, &mut frame).unwrap();
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn rejects_wrong_page_type_on_page_zero() {
        let mut frame = [0u8; PAGE_SIZE];
        frame[PAGE_HEADER_LEN..PAGE_HEADER_LEN + 8].copy_from_slice(MAGIC);
        frame[PAGE_HEADER_LEN + OFF_FORMAT_VERSION..PAGE_HEADER_LEN + OFF_FORMAT_VERSION + 2]
            .copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        frame[PAGE_HEADER_LEN + OFF_PAGE_SIZE..PAGE_HEADER_LEN + OFF_PAGE_SIZE + 4]
            .copy_from_slice(&(PAGE_SIZE as u32).to_le_bytes());
        frame[PAGE_HEADER_LEN + OFF_PAGE_COUNT..PAGE_HEADER_LEN + OFF_PAGE_COUNT + 4]
            .copy_from_slice(&1u32.to_le_bytes());
        let header = PageHeader::new(PageType::RawData, PageId::SUPERBLOCK);
        seal_frame(&header, &mut frame).unwrap();
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn rejects_v1_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("v1.db");
        std::fs::write(&path, v1_codec::encode_header()).unwrap();
        assert!(matches!(
            Superblock::load_from_file(&path),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn rejects_short_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("short.db");
        std::fs::write(&path, [0u8; 128]).unwrap();
        assert!(matches!(
            Superblock::load_from_file(&path),
            Err(Error::InvalidHeader { .. })
        ));
    }

    #[test]
    fn rejects_page_id_mismatch_even_if_payload_looks_ok() {
        let sb = Superblock::fresh();
        let mut frame = [0u8; PAGE_SIZE];
        sb.encode_frame(&mut frame).unwrap();

        let mut header = PageHeader::new(PageType::Superblock, PageId(1));
        encode_header(&header, &mut frame).unwrap();
        header = seal_frame(&header, &mut frame).unwrap();
        assert_eq!(header.page_id, PageId(1));
        assert!(matches!(
            Superblock::decode_frame(&frame),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn create_file_fails_if_exists() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("once.db");
        Superblock::create_file(&path).unwrap();
        assert!(matches!(Superblock::create_file(&path), Err(Error::Io(_))));
    }
}
