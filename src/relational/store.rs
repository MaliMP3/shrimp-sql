use crate::engine::PagedDatabase;
use crate::error::{Error, Result};
use crate::relational::catalog::PersistentCatalog;
use crate::relational::encode::{decode_row, encode_row};
use crate::relational::ids::{RowId, TableId};
use crate::relational::keys::{decode_u64_le, encode_u64_le, key_meta_next_row_id, key_row};
use crate::relational::row::Row;
use crate::relational::value::Value;

#[derive(Debug, Clone, Copy)]
pub struct RelationStore<'a> {
    db: &'a PagedDatabase,
}

impl<'a> RelationStore<'a> {
    pub fn new(db: &'a PagedDatabase) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &'a PagedDatabase {
        self.db
    }

    pub fn insert_row(
        &self,
        catalog: &PersistentCatalog,
        table_id: TableId,
        values: Vec<Value>,
    ) -> Result<RowId> {
        let schema = catalog
            .schema(table_id)
            .ok_or_else(|| Error::relational(format!("unknown table id {}", table_id.0)))?;

        let row_id = self.alloc_row_id(table_id)?;

        let row = Row::new(table_id, row_id, values);

        let blob = encode_row(schema, &row)?;

        self.db
            .put(&key_row(table_id.0, row_id.0), &blob)
            .map_err(map_put_err)?;

        Ok(row_id)
    }

    pub fn get_row(
        &self,
        catalog: &PersistentCatalog,
        table_id: TableId,
        row_id: RowId,
    ) -> Result<Option<Row>> {
        let schema = catalog
            .schema(table_id)
            .ok_or_else(|| Error::relational(format!("unknown table id {}", table_id.0)))?;

        match self.db.get(&key_row(table_id.0, row_id.0))? {
            None => Ok(None),
            Some(bytes) => Ok(Some(decode_row(schema, row_id, &bytes)?)),
        }
    }

    fn alloc_row_id(&self, table_id: TableId) -> Result<RowId> {
        let key = key_meta_next_row_id(table_id.0);
        let current = match self.db.get(&key)? {
            Some(bytes) => decode_u64_le(&bytes)?,
            None => 0,
        };
        let next = current
            .checked_add(1)
            .ok_or_else(|| Error::relational("row id space exhausted"))?;
        self.db
            .put(&key, &encode_u64_le(next))
            .map_err(map_put_err)?;
        Ok(RowId(current))
    }

    pub fn scan_table(&self, catalog: &PersistentCatalog, table_id: TableId) -> Result<Vec<Row>> {
        crate::relational::scan::TableScan::new(self.db).scan_table(catalog, table_id)
    }

    pub fn update_row(
        &self,
        catalog: &PersistentCatalog,
        table_id: TableId,
        row_id: RowId,
        values: Vec<Value>,
    ) -> Result<()> {
        let schema = catalog
            .schema(table_id)
            .ok_or_else(|| Error::relational(format!("unknown table id {}", table_id.0)))?;
        let row = Row::new(table_id, row_id, values);
        let blob = encode_row(schema, &row)?;
        self.db
            .put(&key_row(table_id.0, row_id.0), &blob)
            .map_err(map_put_err)?;
        Ok(())
    }

    pub fn delete_row(&self, table_id: TableId, row_id: RowId) -> Result<bool> {
        self.db.delete(&key_row(table_id.0, row_id.0))
    }
}

fn map_put_err(err: Error) -> Error {
    match err {
        Error::ValueTooLarge { size, max } => Error::relational(format!(
            "row blob too large for this database (size {size}, max_val_len {max}); \
             create PagedDatabase with a larger BTreeConfig::max_val_len \
             (keep leaf capacity >= 2 on 4 KiB pages)"
        )),
        Error::KeyTooLarge { size, max } => Error::relational(format!(
            "row key too large (size {size}, max_key_len {max})"
        )),
        other => other,
    }
}
