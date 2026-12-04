use crate::query::semantic::types::DataType;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TableId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColumnId(pub u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    pub id: ColumnId,

    pub name: String,
    pub data_type: DataType,
    pub nullable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableInfo {
    pub id: TableId,

    pub name: String,
    pub columns: Vec<ColumnInfo>,
}

pub trait Catalog {
    fn resolve_table(&self, key: &str) -> Option<TableId>;

    fn table(&self, id: TableId) -> Option<&TableInfo>;

    fn resolve_column(&self, table: TableId, key: &str) -> Option<ColumnId>;

    fn column(&self, table: TableId, column: ColumnId) -> Option<&ColumnInfo>;

    fn columns(&self, table: TableId) -> Option<&[ColumnInfo]>;
}

#[derive(Debug, Default, Clone)]
pub struct MemoryCatalog {
    tables: Vec<TableInfo>,
}

impl MemoryCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_table(
        &mut self,
        name: impl Into<String>,
        columns: impl IntoIterator<Item = (impl Into<String>, DataType, bool)>,
    ) -> TableId {
        let id = TableId(self.tables.len() as u32);
        let cols: Vec<ColumnInfo> = columns
            .into_iter()
            .enumerate()
            .map(|(i, (col_name, ty, nullable))| ColumnInfo {
                id: ColumnId(i as u32),
                name: col_name.into(),
                data_type: ty,
                nullable,
            })
            .collect();
        self.tables.push(TableInfo {
            id,
            name: name.into(),
            columns: cols,
        });
        id
    }
}

impl Catalog for MemoryCatalog {
    fn resolve_table(&self, key: &str) -> Option<TableId> {
        self.tables.iter().find(|t| t.name == key).map(|t| t.id)
    }

    fn table(&self, id: TableId) -> Option<&TableInfo> {
        self.tables.get(id.0 as usize)
    }

    fn resolve_column(&self, table: TableId, key: &str) -> Option<ColumnId> {
        self.table(table)?
            .columns
            .iter()
            .find(|c| c.name == key)
            .map(|c| c.id)
    }

    fn column(&self, table: TableId, column: ColumnId) -> Option<&ColumnInfo> {
        self.table(table)?.columns.get(column.0 as usize)
    }

    fn columns(&self, table: TableId) -> Option<&[ColumnInfo]> {
        self.table(table).map(|t| t.columns.as_slice())
    }
}

pub fn demo_catalog() -> MemoryCatalog {
    let mut catalog = MemoryCatalog::new();
    catalog.add_table(
        "camaroes",
        [
            ("id", DataType::Integer, false),
            ("nome", DataType::String, false),
            ("especie", DataType::String, true),
            ("tamanho", DataType::Float, true),
            ("habitat_id", DataType::Integer, true),
            ("active", DataType::Boolean, false),
            ("deleted", DataType::Boolean, false),
            ("note", DataType::String, true),
        ],
    );
    catalog.add_table(
        "habitats",
        [
            ("id", DataType::Integer, false),
            ("tipo", DataType::String, false),
        ],
    );
    catalog
}
