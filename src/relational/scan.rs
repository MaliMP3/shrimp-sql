use crate::engine::PagedDatabase;
use crate::error::{Error, Result};
use crate::relational::catalog::PersistentCatalog;
use crate::relational::encode::decode_row;
use crate::relational::ids::{RowId, TableId};
use crate::relational::keys::{CatalogKeyKind, key_rows_table_prefix, parse_catalog_key};
use crate::relational::row::Row;

#[derive(Debug, Clone, Copy)]
pub struct TableScan<'a> {
    db: &'a PagedDatabase,
}

impl<'a> TableScan<'a> {
    pub fn new(db: &'a PagedDatabase) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &'a PagedDatabase {
        self.db
    }

    pub fn scan_table(&self, catalog: &PersistentCatalog, table_id: TableId) -> Result<Vec<Row>> {
        let schema = catalog
            .schema(table_id)
            .ok_or_else(|| Error::relational(format!("unknown table id {}", table_id.0)))?;

        let prefix = key_rows_table_prefix(table_id.0);
        let entries = self.db.scan_prefix(&prefix)?;

        let mut rows = Vec::with_capacity(entries.len());
        let mut last_row_id: Option<u64> = None;

        for (key, value) in entries {
            let (found_table, found_row) = match parse_catalog_key(&key)? {
                CatalogKeyKind::Row {
                    table_id: tid,
                    row_id,
                } => (tid, row_id),
                other => {
                    return Err(Error::relational(format!(
                        "unexpected key kind under table row prefix: {other:?}"
                    )));
                }
            };

            if found_table != table_id.0 {
                return Err(Error::relational(format!(
                    "row key table_id {found_table} does not match scan target {}",
                    table_id.0
                )));
            }

            if let Some(prev) = last_row_id {
                if found_row <= prev {
                    return Err(Error::relational(format!(
                        "row keys out of order or duplicate under table {}: {prev} then {found_row}",
                        table_id.0
                    )));
                }
            }
            last_row_id = Some(found_row);

            let row = decode_row(schema, RowId(found_row), &value)?;
            if row.table_id != table_id {
                return Err(Error::relational(
                    "decoded row table_id does not match scan target",
                ));
            }
            rows.push(row);
        }

        Ok(rows)
    }
}
