#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TableId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ColumnId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowId(pub u64);

impl TableId {
    pub fn as_u32(self) -> u32 {
        self.0
    }
}

impl ColumnId {
    pub fn as_u32(self) -> u32 {
        self.0
    }
}

impl RowId {
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

impl From<crate::query::semantic::TableId> for TableId {
    fn from(id: crate::query::semantic::TableId) -> Self {
        Self(id.0)
    }
}

impl From<TableId> for crate::query::semantic::TableId {
    fn from(id: TableId) -> Self {
        Self(id.0)
    }
}

impl From<crate::query::semantic::ColumnId> for ColumnId {
    fn from(id: crate::query::semantic::ColumnId) -> Self {
        Self(id.0)
    }
}

impl From<ColumnId> for crate::query::semantic::ColumnId {
    fn from(id: ColumnId) -> Self {
        Self(id.0)
    }
}
