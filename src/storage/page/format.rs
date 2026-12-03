pub const MAGIC: &[u8; 8] = b"SHRPAGE\0";

pub const FORMAT_VERSION: u16 = 2;

pub const PAGE_SIZE: usize = 4096;

pub const PAGE_HEADER_LEN: usize = 16;

pub const PAGE_PAYLOAD_LEN: usize = PAGE_SIZE - PAGE_HEADER_LEN;

pub const PAGE_HEADER_VERSION: u16 = 1;

pub const CHECKSUM_OFFSET: usize = 12;

pub const CHECKSUM_LEN: usize = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_consistent() {
        assert_eq!(MAGIC.len(), 8);
        assert_eq!(PAGE_HEADER_LEN + PAGE_PAYLOAD_LEN, PAGE_SIZE);
        assert_eq!(CHECKSUM_OFFSET + CHECKSUM_LEN, PAGE_HEADER_LEN);
    }
}
