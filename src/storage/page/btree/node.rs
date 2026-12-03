use crate::error::{Error, Result};
use crate::storage::page::format::PAGE_PAYLOAD_LEN;
use crate::storage::page::id::PageId;

pub const NODE_MAGIC: &[u8; 4] = b"BTND";

const OFF_MAGIC: usize = 0;
const OFF_KIND: usize = 4;
const OFF_RESERVED0: usize = 5;
const OFF_NUM_KEYS: usize = 6;
const OFF_RIGHT_SIBLING: usize = 8;
const OFF_LEFTMOST_CHILD: usize = 12;

pub const NODE_HEADER_LEN: usize = 16;

pub const KIND_LEAF: u8 = 1;

pub const KIND_INTERNAL: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BTreeConfig {
    pub max_key_len: u16,

    pub max_val_len: u16,
}

impl BTreeConfig {
    pub fn default_slot() -> Self {
        Self {
            max_key_len: 32,
            max_val_len: 64,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.max_key_len == 0 {
            return Err(Error::invalid_config("max_key_len must be > 0"));
        }
        if self.max_val_len == 0 {
            return Err(Error::invalid_config("max_val_len must be > 0"));
        }
        if self.leaf_capacity() < 2 {
            return Err(Error::invalid_config(format!(
                "leaf capacity {} < 2 (max_key_len={}, max_val_len={})",
                self.leaf_capacity(),
                self.max_key_len,
                self.max_val_len
            )));
        }
        if self.internal_capacity() < 2 {
            return Err(Error::invalid_config(format!(
                "internal capacity {} < 2 (max_key_len={})",
                self.internal_capacity(),
                self.max_key_len
            )));
        }
        Ok(())
    }

    pub fn leaf_slot_size(&self) -> usize {
        2 + self.max_key_len as usize + 2 + self.max_val_len as usize
    }

    pub fn internal_slot_size(&self) -> usize {
        2 + self.max_key_len as usize + 4
    }

    pub fn leaf_capacity(&self) -> usize {
        (PAGE_PAYLOAD_LEN - NODE_HEADER_LEN) / self.leaf_slot_size()
    }

    pub fn internal_capacity(&self) -> usize {
        (PAGE_PAYLOAD_LEN - NODE_HEADER_LEN) / self.internal_slot_size()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeafEntry {
    pub key: Vec<u8>,

    pub value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalEntry {
    pub key: Vec<u8>,

    pub child: PageId,
}

#[derive(Debug, Clone)]
pub enum Node {
    Leaf {
        entries: Vec<LeafEntry>,

        right_sibling: PageId,
    },

    Internal {
        leftmost_child: PageId,

        entries: Vec<InternalEntry>,

        right_sibling: PageId,
    },
}

impl Node {
    pub fn empty_leaf() -> Self {
        Self::Leaf {
            entries: Vec::new(),
            right_sibling: PageId(0),
        }
    }

    pub fn is_leaf(&self) -> bool {
        matches!(self, Self::Leaf { .. })
    }

    pub fn num_keys(&self) -> usize {
        match self {
            Self::Leaf { entries, .. } => entries.len(),
            Self::Internal { entries, .. } => entries.len(),
        }
    }

    pub fn encode(&self, dst: &mut [u8], cfg: &BTreeConfig) -> Result<()> {
        if dst.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::CorruptBTree {
                reason: format!(
                    "node encode buffer length {} != {PAGE_PAYLOAD_LEN}",
                    dst.len()
                ),
            });
        }
        dst.fill(0);
        dst[OFF_MAGIC..OFF_MAGIC + 4].copy_from_slice(NODE_MAGIC);
        dst[OFF_RESERVED0] = 0;

        match self {
            Self::Leaf {
                entries,
                right_sibling,
            } => {
                if entries.len() > cfg.leaf_capacity() {
                    return Err(Error::CorruptBTree {
                        reason: format!(
                            "leaf has {} keys but capacity is {}",
                            entries.len(),
                            cfg.leaf_capacity()
                        ),
                    });
                }
                dst[OFF_KIND] = KIND_LEAF;
                dst[OFF_NUM_KEYS..OFF_NUM_KEYS + 2]
                    .copy_from_slice(&(entries.len() as u16).to_le_bytes());
                dst[OFF_RIGHT_SIBLING..OFF_RIGHT_SIBLING + 4]
                    .copy_from_slice(&right_sibling.as_u32().to_le_bytes());
                dst[OFF_LEFTMOST_CHILD..OFF_LEFTMOST_CHILD + 4]
                    .copy_from_slice(&0u32.to_le_bytes());

                let slot = cfg.leaf_slot_size();
                for (i, ent) in entries.iter().enumerate() {
                    validate_key_val(ent, cfg)?;
                    let off = NODE_HEADER_LEN + i * slot;
                    write_leaf_slot(&mut dst[off..off + slot], ent, cfg);
                }
            }
            Self::Internal {
                leftmost_child,
                entries,
                right_sibling,
            } => {
                if entries.len() > cfg.internal_capacity() {
                    return Err(Error::CorruptBTree {
                        reason: format!(
                            "internal has {} keys but capacity is {}",
                            entries.len(),
                            cfg.internal_capacity()
                        ),
                    });
                }
                if right_sibling.as_u32() != 0 {
                    return Err(Error::CorruptBTree {
                        reason: "internal node right_sibling must be 0".into(),
                    });
                }
                dst[OFF_KIND] = KIND_INTERNAL;
                dst[OFF_NUM_KEYS..OFF_NUM_KEYS + 2]
                    .copy_from_slice(&(entries.len() as u16).to_le_bytes());
                dst[OFF_RIGHT_SIBLING..OFF_RIGHT_SIBLING + 4].copy_from_slice(&0u32.to_le_bytes());
                dst[OFF_LEFTMOST_CHILD..OFF_LEFTMOST_CHILD + 4]
                    .copy_from_slice(&leftmost_child.as_u32().to_le_bytes());

                let slot = cfg.internal_slot_size();
                for (i, ent) in entries.iter().enumerate() {
                    if ent.key.is_empty() || ent.key.len() > cfg.max_key_len as usize {
                        return Err(Error::CorruptBTree {
                            reason: "internal key length out of range".into(),
                        });
                    }
                    if ent.child.as_u32() == 0 {
                        return Err(Error::CorruptBTree {
                            reason: "internal child page id must be non-zero".into(),
                        });
                    }
                    let off = NODE_HEADER_LEN + i * slot;
                    write_internal_slot(&mut dst[off..off + slot], ent, cfg);
                }
            }
        }
        Ok(())
    }

    pub fn decode(src: &[u8], cfg: &BTreeConfig) -> Result<Self> {
        if src.len() != PAGE_PAYLOAD_LEN {
            return Err(Error::CorruptBTree {
                reason: format!(
                    "node decode buffer length {} != {PAGE_PAYLOAD_LEN}",
                    src.len()
                ),
            });
        }
        if &src[OFF_MAGIC..OFF_MAGIC + 4] != NODE_MAGIC {
            return Err(Error::CorruptBTree {
                reason: "bad node magic".into(),
            });
        }
        if src[OFF_RESERVED0] != 0 {
            return Err(Error::CorruptBTree {
                reason: "node reserved byte must be 0".into(),
            });
        }
        let kind = src[OFF_KIND];
        let num_keys = u16::from_le_bytes([src[OFF_NUM_KEYS], src[OFF_NUM_KEYS + 1]]) as usize;
        let right_sibling = PageId(u32::from_le_bytes([
            src[OFF_RIGHT_SIBLING],
            src[OFF_RIGHT_SIBLING + 1],
            src[OFF_RIGHT_SIBLING + 2],
            src[OFF_RIGHT_SIBLING + 3],
        ]));
        let leftmost_child = PageId(u32::from_le_bytes([
            src[OFF_LEFTMOST_CHILD],
            src[OFF_LEFTMOST_CHILD + 1],
            src[OFF_LEFTMOST_CHILD + 2],
            src[OFF_LEFTMOST_CHILD + 3],
        ]));

        match kind {
            KIND_LEAF => {
                if num_keys > cfg.leaf_capacity() {
                    return Err(Error::CorruptBTree {
                        reason: format!("leaf num_keys {num_keys} exceeds capacity"),
                    });
                }
                if leftmost_child.as_u32() != 0 {
                    return Err(Error::CorruptBTree {
                        reason: "leaf leftmost_child must be 0".into(),
                    });
                }
                let slot = cfg.leaf_slot_size();
                let mut entries = Vec::with_capacity(num_keys);
                for i in 0..num_keys {
                    let off = NODE_HEADER_LEN + i * slot;
                    entries.push(read_leaf_slot(&src[off..off + slot], cfg)?);
                }
                Ok(Self::Leaf {
                    entries,
                    right_sibling,
                })
            }
            KIND_INTERNAL => {
                if num_keys > cfg.internal_capacity() {
                    return Err(Error::CorruptBTree {
                        reason: format!("internal num_keys {num_keys} exceeds capacity"),
                    });
                }
                if right_sibling.as_u32() != 0 {
                    return Err(Error::CorruptBTree {
                        reason: "internal right_sibling must be 0".into(),
                    });
                }
                if leftmost_child.as_u32() == 0 {
                    return Err(Error::CorruptBTree {
                        reason: "internal leftmost_child must be non-zero".into(),
                    });
                }
                let slot = cfg.internal_slot_size();
                let mut entries = Vec::with_capacity(num_keys);
                for i in 0..num_keys {
                    let off = NODE_HEADER_LEN + i * slot;
                    entries.push(read_internal_slot(&src[off..off + slot], cfg)?);
                }
                Ok(Self::Internal {
                    leftmost_child,
                    entries,
                    right_sibling: PageId(0),
                })
            }
            other => Err(Error::CorruptBTree {
                reason: format!("unknown node kind {other}"),
            }),
        }
    }
}

fn validate_key_val(ent: &LeafEntry, cfg: &BTreeConfig) -> Result<()> {
    if ent.key.is_empty() {
        return Err(Error::CorruptBTree {
            reason: "empty keys are not allowed in the b-tree".into(),
        });
    }
    if ent.key.len() > cfg.max_key_len as usize {
        return Err(Error::KeyTooLarge {
            size: ent.key.len(),
            max: cfg.max_key_len as usize,
        });
    }
    if ent.value.len() > cfg.max_val_len as usize {
        return Err(Error::ValueTooLarge {
            size: ent.value.len(),
            max: cfg.max_val_len as usize,
        });
    }
    Ok(())
}

fn write_leaf_slot(dst: &mut [u8], ent: &LeafEntry, cfg: &BTreeConfig) {
    let key_len = ent.key.len() as u16;
    let val_len = ent.value.len() as u16;
    dst[0..2].copy_from_slice(&key_len.to_le_bytes());
    dst[2..2 + ent.key.len()].copy_from_slice(&ent.key);
    let val_off = 2 + cfg.max_key_len as usize;
    dst[val_off..val_off + 2].copy_from_slice(&val_len.to_le_bytes());
    dst[val_off + 2..val_off + 2 + ent.value.len()].copy_from_slice(&ent.value);
}

fn read_leaf_slot(src: &[u8], cfg: &BTreeConfig) -> Result<LeafEntry> {
    let key_len = u16::from_le_bytes([src[0], src[1]]) as usize;
    if key_len == 0 || key_len > cfg.max_key_len as usize {
        return Err(Error::CorruptBTree {
            reason: format!("leaf key_len {key_len} out of range"),
        });
    }
    let key = src[2..2 + key_len].to_vec();
    let val_off = 2 + cfg.max_key_len as usize;
    let val_len = u16::from_le_bytes([src[val_off], src[val_off + 1]]) as usize;
    if val_len > cfg.max_val_len as usize {
        return Err(Error::CorruptBTree {
            reason: format!("leaf val_len {val_len} out of range"),
        });
    }
    let value = src[val_off + 2..val_off + 2 + val_len].to_vec();
    Ok(LeafEntry { key, value })
}

fn write_internal_slot(dst: &mut [u8], ent: &InternalEntry, cfg: &BTreeConfig) {
    let key_len = ent.key.len() as u16;
    dst[0..2].copy_from_slice(&key_len.to_le_bytes());
    dst[2..2 + ent.key.len()].copy_from_slice(&ent.key);
    let child_off = 2 + cfg.max_key_len as usize;
    dst[child_off..child_off + 4].copy_from_slice(&ent.child.as_u32().to_le_bytes());
}

fn read_internal_slot(src: &[u8], cfg: &BTreeConfig) -> Result<InternalEntry> {
    let key_len = u16::from_le_bytes([src[0], src[1]]) as usize;
    if key_len == 0 || key_len > cfg.max_key_len as usize {
        return Err(Error::CorruptBTree {
            reason: format!("internal key_len {key_len} out of range"),
        });
    }
    let key = src[2..2 + key_len].to_vec();
    let child_off = 2 + cfg.max_key_len as usize;
    let child = PageId(u32::from_le_bytes([
        src[child_off],
        src[child_off + 1],
        src[child_off + 2],
        src[child_off + 3],
    ]));
    if child.as_u32() == 0 {
        return Err(Error::CorruptBTree {
            reason: "internal child id is zero".into(),
        });
    }
    Ok(InternalEntry { key, child })
}

pub fn cmp_keys(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    a.cmp(b)
}

pub fn lower_bound_leaf(entries: &[LeafEntry], key: &[u8]) -> usize {
    entries.partition_point(|e| cmp_keys(&e.key, key) == std::cmp::Ordering::Less)
}

pub fn child_index_for_key(leftmost: PageId, entries: &[InternalEntry], key: &[u8]) -> PageId {
    let mut child = leftmost;
    for ent in entries {
        if cmp_keys(key, &ent.key) == std::cmp::Ordering::Less {
            return child;
        }
        child = ent.child;
    }
    child
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaf_roundtrip() {
        let cfg = BTreeConfig::default_slot();
        let node = Node::Leaf {
            entries: vec![
                LeafEntry {
                    key: b"a".to_vec(),
                    value: b"1".to_vec(),
                },
                LeafEntry {
                    key: b"b".to_vec(),
                    value: b"2".to_vec(),
                },
            ],
            right_sibling: PageId(9),
        };
        let mut buf = vec![0u8; PAGE_PAYLOAD_LEN];
        node.encode(&mut buf, &cfg).unwrap();
        let decoded = Node::decode(&buf, &cfg).unwrap();
        match decoded {
            Node::Leaf {
                entries,
                right_sibling,
            } => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].key, b"a");
                assert_eq!(entries[1].value, b"2");
                assert_eq!(right_sibling, PageId(9));
            }
            _ => panic!("expected leaf"),
        }
    }

    #[test]
    fn capacities_are_at_least_two() {
        let cfg = BTreeConfig::default_slot();
        cfg.validate().unwrap();
        assert!(cfg.leaf_capacity() >= 2);
        assert!(cfg.internal_capacity() >= 2);
    }
}
