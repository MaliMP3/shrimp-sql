use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PageType {
    Superblock = 1,

    Free = 2,

    RawData = 3,
}

impl PageType {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(value: u8) -> Result<Self> {
        match value {
            1 => Ok(Self::Superblock),
            2 => Ok(Self::Free),
            3 => Ok(Self::RawData),
            other => Err(Error::CorruptPage {
                page_id: None,
                reason: format!("unknown page type {other}"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_known_types() {
        for ty in [PageType::Superblock, PageType::Free, PageType::RawData] {
            assert_eq!(PageType::from_u8(ty.as_u8()).unwrap(), ty);
        }
    }

    #[test]
    fn rejects_unknown() {
        assert!(matches!(
            PageType::from_u8(0),
            Err(Error::CorruptPage { .. })
        ));
        assert!(matches!(
            PageType::from_u8(99),
            Err(Error::CorruptPage { .. })
        ));
    }
}
