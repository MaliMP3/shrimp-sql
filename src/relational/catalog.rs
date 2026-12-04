use std::collections::BTreeMap;

use crate::engine::PagedDatabase;
use crate::error::{Error, Result};
use crate::query::semantic::{
    Catalog as QueryCatalog, ColumnId as QueryColumnId, ColumnInfo, TableId as QueryTableId,
    TableInfo,
};
use crate::relational::ids::{ColumnId, TableId};
use crate::relational::keys::{
    CATALOG_FORMAT_VERSION, CatalogKeyKind, KEYSPACE_PREFIX, decode_u32_le, encode_u32_le,
    is_reserved_key, key_meta_next_row_id, key_meta_next_table_id, key_meta_version,
    key_table_name, key_table_schema, parse_catalog_key,
};
use crate::relational::schema::{ColumnSchema, ColumnType, TableSchema};
use crate::relational::schema_codec::{decode_table_schema, encode_table_schema};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: ColumnType,
    pub nullable: bool,
}

impl ColumnDef {
    pub fn new(name: impl Into<String>, data_type: ColumnType, nullable: bool) -> Self {
        Self {
            name: name.into(),
            data_type,
            nullable,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PersistentCatalog {
    schemas: BTreeMap<u32, TableSchema>,

    tables: BTreeMap<u32, TableInfo>,

    by_name: BTreeMap<String, u32>,
    next_table_id: u32,
}

impl PersistentCatalog {
    pub fn load(db: &PagedDatabase) -> Result<Self> {
        let entries = db.scan_prefix(KEYSPACE_PREFIX)?;
        if entries.is_empty() {
            return Ok(Self::empty());
        }

        let mut version_seen = false;
        let mut next_table_id: Option<u32> = None;
        let mut schemas: BTreeMap<u32, TableSchema> = BTreeMap::new();
        let mut name_links: BTreeMap<String, u32> = BTreeMap::new();

        for (key, value) in &entries {
            match parse_catalog_key(key)? {
                CatalogKeyKind::MetaVersion => {
                    let v = decode_u32_le(value)?;
                    if v != CATALOG_FORMAT_VERSION {
                        return Err(Error::relational(format!(
                            "unsupported relational catalog format version {v} (supported {CATALOG_FORMAT_VERSION})"
                        )));
                    }
                    version_seen = true;
                }
                CatalogKeyKind::MetaNextTableId => {
                    next_table_id = Some(decode_u32_le(value)?);
                }
                CatalogKeyKind::TableSchema { table_id } => {
                    let schema = decode_table_schema(value)?;
                    if schema.id.0 != table_id {
                        return Err(Error::relational(format!(
                            "schema blob table_id {} does not match key id {table_id}",
                            schema.id.0
                        )));
                    }
                    if schemas.insert(table_id, schema).is_some() {
                        return Err(Error::relational(format!(
                            "duplicate table schema for id {table_id}"
                        )));
                    }
                }
                CatalogKeyKind::TableName { name_key } => {
                    let id = decode_u32_le(value)?;
                    if name_links.insert(name_key.clone(), id).is_some() {
                        return Err(Error::relational(format!(
                            "duplicate name index entry for '{name_key}'"
                        )));
                    }
                }

                CatalogKeyKind::MetaNextRowId { .. } | CatalogKeyKind::Row { .. } => {}
            }
        }

        if !version_seen {
            return Err(Error::relational(
                "reserved keyspace has entries but missing catalog meta/version (collision or corrupt)",
            ));
        }
        let next_table_id = next_table_id.ok_or_else(|| {
            Error::relational(
                "reserved keyspace has entries but missing catalog meta/next_table_id",
            )
        })?;

        let mut by_name = BTreeMap::new();
        for (name_key, id) in &name_links {
            let schema = schemas.get(id).ok_or_else(|| {
                Error::relational(format!(
                    "name index '{name_key}' points to missing table id {id}"
                ))
            })?;
            if schema.name != *name_key {
                return Err(Error::relational(format!(
                    "name index key '{name_key}' does not match schema name '{}'",
                    schema.name
                )));
            }
            by_name.insert(name_key.clone(), *id);
        }
        for (id, schema) in &schemas {
            if by_name.get(&schema.name) != Some(id) {
                return Err(Error::relational(format!(
                    "table id {id} ('{}') missing from name index",
                    schema.name
                )));
            }
        }

        if next_table_id < schemas.keys().next_back().map(|k| k + 1).unwrap_or(0) {
            return Err(Error::relational(format!(
                "next_table_id {next_table_id} is inconsistent with existing table ids"
            )));
        }

        let mut tables = BTreeMap::new();
        for (id, schema) in &schemas {
            tables.insert(*id, table_info_from_schema(schema));
        }

        Ok(Self {
            schemas,
            tables,
            by_name,
            next_table_id,
        })
    }

    fn empty() -> Self {
        Self {
            schemas: BTreeMap::new(),
            tables: BTreeMap::new(),
            by_name: BTreeMap::new(),
            next_table_id: 0,
        }
    }

    fn ensure_initialized(&mut self, db: &PagedDatabase) -> Result<()> {
        if db.get(&key_meta_version())?.is_some() {
            return Ok(());
        }
        let existing = db.scan_prefix(KEYSPACE_PREFIX)?;
        if !existing.is_empty() {
            return Err(Error::relational(
                "reserved relational keyspace is non-empty without catalog meta/version (collision)",
            ));
        }
        db.put(&key_meta_version(), &encode_u32_le(CATALOG_FORMAT_VERSION))?;
        db.put(
            &key_meta_next_table_id(),
            &encode_u32_le(self.next_table_id),
        )?;
        Ok(())
    }

    pub fn create_table(
        &mut self,
        db: &PagedDatabase,
        name: impl AsRef<str>,
        columns: Vec<ColumnDef>,
    ) -> Result<TableId> {
        self.ensure_initialized(db)?;

        let name_key = normalize_unquoted_ident(name.as_ref())?;
        if self.by_name.contains_key(&name_key) {
            return Err(Error::relational(format!(
                "table '{name_key}' already exists"
            )));
        }

        let mut seen_cols = std::collections::BTreeSet::new();
        let mut col_schemas = Vec::with_capacity(columns.len());
        for (i, col) in columns.into_iter().enumerate() {
            let col_name = normalize_unquoted_ident(&col.name)?;
            if !seen_cols.insert(col_name.clone()) {
                return Err(Error::relational(format!(
                    "duplicate column name '{col_name}'"
                )));
            }
            col_schemas.push(ColumnSchema {
                id: ColumnId(i as u32),
                name: col_name,
                data_type: col.data_type,
                nullable: col.nullable,
            });
        }

        let table_id = TableId(self.next_table_id);
        let schema = TableSchema::new(table_id, name_key.clone(), col_schemas)?;
        let blob = encode_table_schema(&schema)?;

        db.put(&key_table_schema(table_id.0), &blob)
            .map_err(map_put_err)?;
        db.put(&key_table_name(&name_key), &encode_u32_le(table_id.0))
            .map_err(map_put_err)?;

        let new_next = self
            .next_table_id
            .checked_add(1)
            .ok_or_else(|| Error::relational("table id space exhausted"))?;
        db.put(&key_meta_next_table_id(), &encode_u32_le(new_next))
            .map_err(map_put_err)?;

        self.next_table_id = new_next;
        self.tables
            .insert(table_id.0, table_info_from_schema(&schema));
        self.by_name.insert(name_key, table_id.0);
        self.schemas.insert(table_id.0, schema);

        Ok(table_id)
    }

    pub fn schema(&self, id: TableId) -> Option<&TableSchema> {
        self.schemas.get(&id.0)
    }

    pub fn schemas(&self) -> impl Iterator<Item = &TableSchema> {
        self.schemas.values()
    }

    pub fn next_table_id(&self) -> u32 {
        self.next_table_id
    }

    pub fn is_empty(&self) -> bool {
        self.schemas.is_empty()
    }

    pub fn drop_table(&mut self, db: &PagedDatabase, name: impl AsRef<str>) -> Result<TableId> {
        let name_key = normalize_unquoted_ident(name.as_ref())?;
        let table_id = *self
            .by_name
            .get(&name_key)
            .ok_or_else(|| Error::relational(format!("unknown table '{name_key}'")))?;

        let row_prefix = crate::relational::keys::key_rows_table_prefix(table_id);
        for (key, _) in db.scan_prefix(&row_prefix)? {
            let _ = db.delete(&key)?;
        }
        let _ = db.delete(&key_meta_next_row_id(table_id))?;
        let _ = db.delete(&key_table_schema(table_id))?;
        let _ = db.delete(&key_table_name(&name_key))?;

        self.schemas.remove(&table_id);
        self.tables.remove(&table_id);
        self.by_name.remove(&name_key);
        Ok(TableId(table_id))
    }
}

impl QueryCatalog for PersistentCatalog {
    fn resolve_table(&self, key: &str) -> Option<QueryTableId> {
        self.by_name.get(key).map(|id| QueryTableId(*id))
    }

    fn table(&self, id: QueryTableId) -> Option<&TableInfo> {
        self.tables.get(&id.0)
    }

    fn resolve_column(&self, table: QueryTableId, key: &str) -> Option<QueryColumnId> {
        self.table(table)?
            .columns
            .iter()
            .find(|c| c.name == key)
            .map(|c| c.id)
    }

    fn column(&self, table: QueryTableId, column: QueryColumnId) -> Option<&ColumnInfo> {
        self.table(table)?.columns.iter().find(|c| c.id == column)
    }

    fn columns(&self, table: QueryTableId) -> Option<&[ColumnInfo]> {
        self.table(table).map(|t| t.columns.as_slice())
    }
}

pub fn load_catalog(db: &PagedDatabase) -> Result<PersistentCatalog> {
    PersistentCatalog::load(db)
}

pub fn normalize_unquoted_ident(name: &str) -> Result<String> {
    if name.is_empty() {
        return Err(Error::relational("identifier must be non-empty"));
    }
    if is_reserved_key(name.as_bytes()) {
        return Err(Error::relational(
            "identifier collides with reserved relational key bytes",
        ));
    }
    Ok(name.to_ascii_lowercase())
}

fn table_info_from_schema(schema: &TableSchema) -> TableInfo {
    TableInfo {
        id: QueryTableId(schema.id.0),
        name: schema.name.clone(),
        columns: schema
            .columns
            .iter()
            .map(|c| ColumnInfo {
                id: QueryColumnId(c.id.0),
                name: c.name.clone(),
                data_type: c.data_type.to_data_type(),
                nullable: c.nullable,
            })
            .collect(),
    }
}

fn map_put_err(err: Error) -> Error {
    match err {
        Error::ValueTooLarge { size, max } => Error::relational(format!(
            "schema blob too large for this database (size {size}, max_val_len {max}); \
             create PagedDatabase with a larger BTreeConfig::max_val_len"
        )),
        Error::KeyTooLarge { size, max } => Error::relational(format!(
            "catalog key too large (size {size}, max_key_len {max})"
        )),
        other => other,
    }
}
