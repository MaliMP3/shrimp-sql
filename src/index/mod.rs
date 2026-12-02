//! In-memory key index (Phase 1: HashMap).
//!
//! The index maps each live key to the byte offset of its latest record in the
//! append-only file. It is rebuilt from the file on every open. A B-Tree
//! index is planned for a later phase and is intentionally not implemented
//! here.

use std::collections::HashMap;

use crate::storage::record::RecordPosition;

/// HashMap-backed index of live keys to on-disk record positions.
#[derive(Debug, Default)]
pub struct MemoryIndex {
    map: HashMap<Vec<u8>, RecordPosition>,
}

impl MemoryIndex {
    /// Create an empty index.
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    /// Insert or replace the position for `key`.
    pub fn insert(&mut self, key: Vec<u8>, position: RecordPosition) {
        self.map.insert(key, position);
    }

    /// Remove `key` from the index (after a tombstone is written).
    pub fn remove(&mut self, key: &[u8]) -> Option<RecordPosition> {
        self.map.remove(key)
    }

    /// Look up the latest position for `key`.
    pub fn get(&self, key: &[u8]) -> Option<&RecordPosition> {
        self.map.get(key)
    }

    /// Whether `key` is currently live.
    pub fn contains_key(&self, key: &[u8]) -> bool {
        self.map.contains_key(key)
    }

    /// Number of live keys.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// True when no live keys remain.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Iterate live keys and their positions in arbitrary HashMap order.
    pub fn iter(&self) -> impl Iterator<Item = (&Vec<u8>, &RecordPosition)> {
        self.map.iter()
    }
}
