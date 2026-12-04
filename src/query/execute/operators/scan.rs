use crate::error::{Error, Result};
use crate::query::execute::context::ExecutionContext;
use crate::query::execute::tuple::{ColumnBinding, Tuple, TupleSchema};
use crate::query::semantic::TableId as QueryTableId;
use crate::relational::{RelationStore, TableId as RelTableId};

pub(crate) fn run_seq_scan(
    ctx: &ExecutionContext<'_>,
    table_id: QueryTableId,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    let rel_id = RelTableId(table_id.0);
    let table_schema = ctx.catalog().schema(rel_id).ok_or_else(|| {
        Error::execute(format!(
            "SeqScan: table id {} not found in persistent catalog",
            table_id.0
        ))
    })?;

    let mut bindings = Vec::with_capacity(table_schema.columns.len());
    for (slot, col) in table_schema.columns.iter().enumerate() {
        bindings.push(ColumnBinding {
            table_id,
            column_id: crate::query::semantic::ColumnId(col.id.0),
            slot,
        });
    }
    let tuple_schema = TupleSchema::new(bindings, table_schema.columns.len())?;

    let store = RelationStore::new(ctx.db());
    let rows = store.scan_table(ctx.catalog(), rel_id)?;

    let mut tuples = Vec::with_capacity(rows.len());
    for row in rows {
        if row.values.len() != tuple_schema.arity() {
            return Err(Error::execute(format!(
                "SeqScan: row arity {} does not match schema arity {}",
                row.values.len(),
                tuple_schema.arity()
            )));
        }

        let mut values = vec![crate::relational::Value::Null; tuple_schema.arity()];
        for (i, col) in table_schema.columns.iter().enumerate() {
            let slot = tuple_schema
                .slot(table_id, crate::query::semantic::ColumnId(col.id.0))
                .ok_or_else(|| {
                    Error::execute(format!(
                        "SeqScan: missing binding for column id {}",
                        col.id.0
                    ))
                })?;
            values[slot] = row.values[i].clone();
        }
        tuples.push(Tuple::new(values));
    }

    Ok((tuple_schema, tuples))
}
