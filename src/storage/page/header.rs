use crc32fast::Hasher;

use crate::error::{Error, Result};
use crate::storage::page::format::{
    CHECKSUM_LEN, CHECKSUM_OFFSET, PAGE_HEADER_LEN, PAGE_HEADER_VERSION, PAGE_SIZE,
};
use crate::storage::page::id::PageId;
use crate::storage::page::types::PageType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageHeader {
    pub page_type: PageType,

    pub flags: u8,

    pub header_version: u16,

    pub page_id: PageId,

    pub generation: u32,

    pub checksum: u32,
}

impl PageHeader {
    pub fn new(page_type: PageType, page_id: PageId) -> Self {
        Self {
            page_type,
            flags: 0,
            header_version: PAGE_HEADER_VERSION,
            page_id,
            generation: 0,
            checksum: 0,
        }
    }
}

pub fn encode_header(header: &PageHeader, dst: &mut [u8]) -> Result<()> {
    if dst.len() < PAGE_HEADER_LEN {
        return Err(Error::CorruptPage {
            page_id: Some(header.page_id.as_u32()),
            reason: format!(
                "header buffer too short: got {}, need {PAGE_HEADER_LEN}",
                dst.len()
            ),
        });
    }

    dst[0] = header.page_type.as_u8();
    dst[1] = header.flags;
    dst[2..4].copy_from_slice(&header.header_version.to_le_bytes());
    dst[4..8].copy_from_slice(&header.page_id.as_u32().to_le_bytes());
    dst[8..12].copy_from_slice(&header.generation.to_le_bytes());
    dst[12..16].copy_from_slice(&header.checksum.to_le_bytes());
    Ok(())
}

pub fn decode_header(src: &[u8]) -> Result<PageHeader> {
    if src.len() < PAGE_HEADER_LEN {
        return Err(Error::CorruptPage {
            page_id: None,
            reason: format!(
                "header too short: got {}, need {PAGE_HEADER_LEN}",
                src.len()
            ),
        });
    }

    let page_type = PageType::from_u8(src[0])?;
    let flags = src[1];
    if flags != 0 {
        return Err(Error::CorruptPage {
            page_id: None,
            reason: format!("unsupported page flags {flags:#x}; v2.0 requires 0"),
        });
    }

    let header_version = u16::from_le_bytes([src[2], src[3]]);
    if header_version != PAGE_HEADER_VERSION {
        return Err(Error::CorruptPage {
            page_id: None,
            reason: format!(
                "unsupported page header version {header_version}; expected {PAGE_HEADER_VERSION}"
            ),
        });
    }

    let page_id = PageId(u32::from_le_bytes([src[4], src[5], src[6], src[7]]));
    let generation = u32::from_le_bytes([src[8], src[9], src[10], src[11]]);
    let checksum = u32::from_le_bytes([src[12], src[13], src[14], src[15]]);

    Ok(PageHeader {
        page_type,
        flags,
        header_version,
        page_id,
        generation,
        checksum,
    })
}

pub fn compute_frame_checksum(frame: &[u8]) -> Result<u32> {
    if frame.len() != PAGE_SIZE {
        return Err(Error::CorruptPage {
            page_id: None,
            reason: format!(
                "frame length {} is not PAGE_SIZE ({PAGE_SIZE})",
                frame.len()
            ),
        });
    }

    let mut hasher = Hasher::new();
    hasher.update(&frame[0..CHECKSUM_OFFSET]);
    hasher.update(&[0u8; CHECKSUM_LEN]);
    hasher.update(&frame[CHECKSUM_OFFSET + CHECKSUM_LEN..]);
    Ok(hasher.finalize())
}

pub fn seal_frame(header: &PageHeader, frame: &mut [u8]) -> Result<PageHeader> {
    if frame.len() != PAGE_SIZE {
        return Err(Error::CorruptPage {
            page_id: Some(header.page_id.as_u32()),
            reason: format!(
                "frame length {} is not PAGE_SIZE ({PAGE_SIZE})",
                frame.len()
            ),
        });
    }

    let mut sealed = *header;
    sealed.checksum = 0;
    encode_header(&sealed, frame)?;
    let checksum = compute_frame_checksum(frame)?;
    sealed.checksum = checksum;
    encode_header(&sealed, frame)?;
    Ok(sealed)
}

pub fn verify_frame(frame: &[u8], expected_page_id: Option<PageId>) -> Result<PageHeader> {
    if frame.len() != PAGE_SIZE {
        return Err(Error::CorruptPage {
            page_id: expected_page_id.map(PageId::as_u32),
            reason: format!(
                "frame length {} is not PAGE_SIZE ({PAGE_SIZE})",
                frame.len()
            ),
        });
    }

    let header = decode_header(frame)?;
    if let Some(expected) = expected_page_id
        && header.page_id != expected
    {
        return Err(Error::CorruptPage {
            page_id: Some(header.page_id.as_u32()),
            reason: format!(
                "page_id mismatch: header has {}, expected {}",
                header.page_id, expected
            ),
        });
    }

    let computed = compute_frame_checksum(frame)?;
    if computed != header.checksum {
        return Err(Error::CorruptPage {
            page_id: Some(header.page_id.as_u32()),
            reason: format!(
                "checksum mismatch: stored {:#x}, computed {:#x}",
                header.checksum, computed
            ),
        });
    }

    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_frame() -> [u8; PAGE_SIZE] {
        [0u8; PAGE_SIZE]
    }

    #[test]
    fn header_roundtrip() {
        let header = PageHeader::new(PageType::RawData, PageId(7));
        let mut buf = [0u8; PAGE_HEADER_LEN];
        encode_header(&header, &mut buf).unwrap();
        let decoded = decode_header(&buf).unwrap();
        assert_eq!(decoded.page_type, PageType::RawData);
        assert_eq!(decoded.page_id, PageId(7));
        assert_eq!(decoded.flags, 0);
        assert_eq!(decoded.generation, 0);
        assert_eq!(decoded.header_version, PAGE_HEADER_VERSION);
    }

    #[test]
    fn seal_and_verify_roundtrip() {
        let mut frame = blank_frame();
        frame[100] = 0xab;
        frame[4000] = 0xcd;
        let header = PageHeader::new(PageType::Free, PageId(3));
        let sealed = seal_frame(&header, &mut frame).unwrap();
        assert_ne!(sealed.checksum, 0);

        let verified = verify_frame(&frame, Some(PageId(3))).unwrap();
        assert_eq!(verified, sealed);
        assert_eq!(verified.page_type, PageType::Free);
    }

    #[test]
    fn checksum_detects_payload_corruption() {
        let mut frame = blank_frame();
        seal_frame(&PageHeader::new(PageType::RawData, PageId(1)), &mut frame).unwrap();
        frame[64] ^= 0xff;
        assert!(matches!(
            verify_frame(&frame, Some(PageId(1))),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn checksum_detects_header_corruption() {
        let mut frame = blank_frame();
        seal_frame(&PageHeader::new(PageType::RawData, PageId(1)), &mut frame).unwrap();
        frame[8] ^= 0x01;
        assert!(matches!(
            verify_frame(&frame, None),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn checksum_field_flip_fails() {
        let mut frame = blank_frame();
        seal_frame(&PageHeader::new(PageType::RawData, PageId(2)), &mut frame).unwrap();
        frame[CHECKSUM_OFFSET] ^= 0xff;
        assert!(matches!(
            verify_frame(&frame, Some(PageId(2))),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn page_id_mismatch() {
        let mut frame = blank_frame();
        seal_frame(&PageHeader::new(PageType::RawData, PageId(5)), &mut frame).unwrap();
        let err = verify_frame(&frame, Some(PageId(6))).unwrap_err();
        assert!(matches!(err, Error::CorruptPage { .. }));
    }

    #[test]
    fn rejects_non_zero_flags() {
        let mut buf = [0u8; PAGE_HEADER_LEN];
        let header = PageHeader::new(PageType::RawData, PageId(1));
        encode_header(&header, &mut buf).unwrap();
        buf[1] = 1;
        assert!(matches!(
            decode_header(&buf),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn rejects_wrong_frame_length() {
        let short = [0u8; 128];
        assert!(matches!(
            compute_frame_checksum(&short),
            Err(Error::CorruptPage { .. })
        ));
    }

    #[test]
    fn checksum_ignores_stored_checksum_bytes_as_zeros() {
        let mut frame = blank_frame();
        seal_frame(&PageHeader::new(PageType::RawData, PageId(9)), &mut frame).unwrap();
        let c1 = compute_frame_checksum(&frame).unwrap();

        let mut tmp = frame;
        tmp[CHECKSUM_OFFSET..CHECKSUM_OFFSET + CHECKSUM_LEN].fill(0);
        let mut hasher = Hasher::new();
        hasher.update(&tmp[0..CHECKSUM_OFFSET]);
        hasher.update(&[0u8; CHECKSUM_LEN]);
        hasher.update(&tmp[CHECKSUM_OFFSET + CHECKSUM_LEN..]);
        assert_eq!(c1, hasher.finalize());
        assert_eq!(c1, u32::from_le_bytes(frame[12..16].try_into().unwrap()));
    }
}
