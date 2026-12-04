use std::collections::HashSet;

use crate::error::Result;
use crate::query::execute::expr::eval;
use crate::query::execute::tuple::{AggregateBinding, ColumnBinding, Tuple, TupleSchema};
use crate::query::semantic::{
    AnalyzedExpr, AnalyzedSelectItem, ColumnId, TableId, is_aggregate_name,
};

pub(crate) fn run_project(
    input_schema: &TupleSchema,
    tuples: Vec<Tuple>,
    items: &[AnalyzedSelectItem],
) -> Result<(TupleSchema, Vec<Tuple>)> {
    let mut seen: HashSet<(TableId, ColumnId)> = HashSet::new();
    let mut bindings = Vec::new();
    let mut aggregates = Vec::new();
    for (slot, item) in items.iter().enumerate() {
        match &item.expr {
            AnalyzedExpr::Column { column, .. } => {
                let key = (column.table_id, column.column_id);
                if seen.insert(key) {
                    bindings.push(ColumnBinding {
                        table_id: column.table_id,
                        column_id: column.column_id,
                        slot,
                    });
                }
            }
            AnalyzedExpr::Function { name, .. }
                if is_aggregate_name(name) && input_schema.aggregate_slot(&item.expr).is_some() =>
            {
                aggregates.push(AggregateBinding {
                    expr: item.expr.clone(),
                    slot,
                });
            }
            _ => {}
        }
    }
    let out_schema = TupleSchema::new_with_aggregates(bindings, aggregates, items.len())?;

    let mut out = Vec::with_capacity(tuples.len());
    for tuple in tuples {
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            values.push(eval(&item.expr, &tuple, input_schema)?);
        }
        out.push(Tuple::new(values));
    }
    Ok((out_schema, out))
}
