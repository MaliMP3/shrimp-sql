use std::collections::HashMap;

use crate::storage::record::RecordPosition;

#[derive(Debug, Default)]
pub struct MemoryIndex {
    map: HashMap<Vec<u8>, RecordPosition>,
}

impl MemoryIndex {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    pub fn insert(&mut self, key: Vec<u8>, position: RecordPosition) {
        self.map.insert(key, position);
    }

    pub fn remove(&mut self, key: &[u8]) -> Option<RecordPosition> {
        self.map.remove(key)
    }

    pub fn get(&self, key: &[u8]) -> Option<&RecordPosition> {
        self.map.get(key)
    }

    pub fn contains_key(&self, key: &[u8]) -> bool {
        self.map.contains_key(key)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Vec<u8>, &RecordPosition)> {
        self.map.iter()
    }
}
