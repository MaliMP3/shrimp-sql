use crate::error::{Error, Result};
use crate::relational::ids::{RowId, TableId};
use crate::relational::schema::TableSchema;
use crate::relational::value::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub table_id: TableId,
    pub row_id: RowId,

    pub values: Vec<Value>,
}

impl Row {
    pub fn new(table_id: TableId, row_id: RowId, values: Vec<Value>) -> Self {
        Self {
            table_id,
            row_id,
            values,
        }
    }

    pub fn validate_against(&self, schema: &TableSchema) -> Result<()> {
        if self.table_id != schema.id {
            return Err(Error::relational(format!(
                "row table_id {:?} does not match schema {:?}",
                self.table_id, schema.id
            )));
        }
        if self.values.len() != schema.columns.len() {
            return Err(Error::relational(format!(
                "row has {} values but table '{}' has {} columns",
                self.values.len(),
                schema.name,
                schema.columns.len()
            )));
        }
        for (value, col) in self.values.iter().zip(schema.columns.iter()) {
            if value.is_null() && !col.nullable {
                return Err(Error::relational(format!(
                    "NULL not allowed in NOT NULL column '{}'",
                    col.name
                )));
            }
            value.expect_compatible(col.data_type, &col.name)?;
        }
        Ok(())
    }
}
