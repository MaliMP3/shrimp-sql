use crate::error::{Error, Result};
use crate::storage::page::btree::node::BTreeConfig;
use crate::storage::page::format::PAGE_PAYLOAD_LEN;
use crate::storage::page::id::PageId;

pub const CATALOG_MAGIC: &[u8; 8] = b"SHRBTR\0\0";

pub const CATALOG_VERSION: u16 = 1;

const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 8;
const OFF_FLAGS: usize = 10;
const OFF_ROOT: usize = 12;
const OFF_HEIGHT: usize = 16;
const OFF_MAX_KEY: usize = 20;
const OFF_MAX_VAL: usize = 22;
const OFF_ENTRY_COUNT: usize = 24;
const OFF_RESERVED: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub root: PageId,

    pub height: u32,

    pub config: BTreeConfig,

    pub entry_count: u64,
}

impl Catalog {
    pub fn encode(&self, dst: &mut [u8]) -> Result<()> {
        if dst.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::CorruptBTree {
                reason: format!(
                    "catalog encode buffer length {} != {PAGE_PAYLOAD_LEN}",
                    dst.len()
                ),
            });
        }
        if self.root.as_u32() == 0 {
            return Err(Error::CorruptBTree {
                reason: "catalog root must be non-zero".into(),
            });
        }
        if self.height == 0 {
            return Err(Error::CorruptBTree {
                reason: "catalog height must be >= 1".into(),
            });
        }
        self.config.validate()?;

        dst.fill(0);
        dst[OFF_MAGIC..OFF_MAGIC + 8].copy_from_slice(CATALOG_MAGIC);
        dst[OFF_VERSION..OFF_VERSION + 2].copy_from_slice(&CATALOG_VERSION.to_le_bytes());
        dst[OFF_FLAGS..OFF_FLAGS + 2].copy_from_slice(&0u16.to_le_bytes());
        dst[OFF_ROOT..OFF_ROOT + 4].copy_from_slice(&self.root.as_u32().to_le_bytes());
        dst[OFF_HEIGHT..OFF_HEIGHT + 4].copy_from_slice(&self.height.to_le_bytes());
        dst[OFF_MAX_KEY..OFF_MAX_KEY + 2].copy_from_slice(&self.config.max_key_len.to_le_bytes());
        dst[OFF_MAX_VAL..OFF_MAX_VAL + 2].copy_from_slice(&self.config.max_val_len.to_le_bytes());
        dst[OFF_ENTRY_COUNT..OFF_ENTRY_COUNT + 8].copy_from_slice(&self.entry_count.to_le_bytes());

        let _ = OFF_RESERVED;
        Ok(())
    }

    pub fn decode(src: &[u8]) -> Result<Self> {
        if src.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::CorruptBTree {
                reason: format!(
                    "catalog decode buffer length {} != {PAGE_PAYLOAD_LEN}",
                    src.len()
                ),
            });
        }
        if &src[OFF_MAGIC..OFF_MAGIC + 8] != CATALOG_MAGIC {
            return Err(Error::CorruptBTree {
                reason: "bad catalog magic".into(),
            });
        }
        let version = u16::from_le_bytes([src[OFF_VERSION], src[OFF_VERSION + 1]]);
        if version != CATALOG_VERSION {
            return Err(Error::UnsupportedVersion {
                found: version,
                supported: CATALOG_VERSION,
            });
        }
        let flags = u16::from_le_bytes([src[OFF_FLAGS], src[OFF_FLAGS + 1]]);
        if flags != 0 {
            return Err(Error::CorruptBTree {
                reason: format!("unsupported catalog flags {flags:#x}"),
            });
        }
        for &b in &src[OFF_RESERVED..] {
            if b != 0 {
                return Err(Error::CorruptBTree {
                    reason: "catalog reserved tail must be zero".into(),
                });
            }
        }

        let root = PageId(u32::from_le_bytes([
            src[OFF_ROOT],
            src[OFF_ROOT + 1],
            src[OFF_ROOT + 2],
            src[OFF_ROOT + 3],
        ]));
        let height = u32::from_le_bytes([
            src[OFF_HEIGHT],
            src[OFF_HEIGHT + 1],
            src[OFF_HEIGHT + 2],
            src[OFF_HEIGHT + 3],
        ]);
        let max_key_len = u16::from_le_bytes([src[OFF_MAX_KEY], src[OFF_MAX_KEY + 1]]);
        let max_val_len = u16::from_le_bytes([src[OFF_MAX_VAL], src[OFF_MAX_VAL + 1]]);
        let entry_count = u64::from_le_bytes([
            src[OFF_ENTRY_COUNT],
            src[OFF_ENTRY_COUNT + 1],
            src[OFF_ENTRY_COUNT + 2],
            src[OFF_ENTRY_COUNT + 3],
            src[OFF_ENTRY_COUNT + 4],
            src[OFF_ENTRY_COUNT + 5],
            src[OFF_ENTRY_COUNT + 6],
            src[OFF_ENTRY_COUNT + 7],
        ]);

        let config = BTreeConfig {
            max_key_len,
            max_val_len,
        };
        config.validate()?;
        if root.as_u32() == 0 || height == 0 {
            return Err(Error::CorruptBTree {
                reason: "catalog root/height invalid".into(),
            });
        }
        Ok(Self {
            root,
            height,
            config,
            entry_count,
        })
    }
}
