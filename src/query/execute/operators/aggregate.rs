use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::query::execute::expr::eval;
use crate::query::execute::tuple::{AggregateBinding, ColumnBinding, Tuple, TupleSchema};
use crate::query::execute::value_key::TupleKey;
use crate::query::planner::AggregateOutput;
use crate::query::semantic::{AnalyzedExpr, AnalyzedFunctionArg, is_aggregate_name};
use crate::relational::Value;

pub(crate) fn run_hash_aggregate(
    input_schema: &TupleSchema,
    tuples: Vec<Tuple>,
    group_by: &[AnalyzedExpr],
    aggregates: &[AggregateOutput],
) -> Result<(TupleSchema, Vec<Tuple>)> {
    let out_schema = build_output_schema(group_by, aggregates)?;

    if group_by.is_empty() {
        let mut acc = Acc::new(aggregates.len());
        for tuple in &tuples {
            acc.update(aggregates, tuple, input_schema)?;
        }
        let values = acc.finalize(Vec::new());
        return Ok((out_schema, vec![Tuple::new(values)]));
    }

    if tuples.is_empty() {
        return Ok((out_schema, Vec::new()));
    }

    let mut order: Vec<TupleKey> = Vec::new();
    let mut groups: HashMap<TupleKey, (Vec<Value>, Acc)> = HashMap::new();

    for tuple in &tuples {
        let mut key_vals = Vec::with_capacity(group_by.len());
        for g in group_by {
            key_vals.push(eval(g, tuple, input_schema)?);
        }
        let key = TupleKey::from_tuple_values(&key_vals);
        if let Some((_, acc)) = groups.get_mut(&key) {
            acc.update(aggregates, tuple, input_schema)?;
        } else {
            let mut acc = Acc::new(aggregates.len());
            acc.update(aggregates, tuple, input_schema)?;
            order.push(key.clone());
            groups.insert(key, (key_vals, acc));
        }
    }

    let mut out = Vec::with_capacity(order.len());
    for key in order {
        let (key_vals, acc) = groups.remove(&key).expect("group key in order");
        out.push(Tuple::new(acc.finalize(key_vals)));
    }
    Ok((out_schema, out))
}

fn build_output_schema(
    group_by: &[AnalyzedExpr],
    aggregates: &[AggregateOutput],
) -> Result<TupleSchema> {
    let arity = group_by.len() + aggregates.len();
    let mut bindings = Vec::new();
    for (slot, g) in group_by.iter().enumerate() {
        if let AnalyzedExpr::Column { column, .. } = g {
            bindings.push(ColumnBinding {
                table_id: column.table_id,
                column_id: column.column_id,
                slot,
            });
        }
    }
    let mut agg_bindings = Vec::with_capacity(aggregates.len());
    for (i, agg) in aggregates.iter().enumerate() {
        validate_aggregate_expr(&agg.expr)?;
        agg_bindings.push(AggregateBinding {
            expr: agg.expr.clone(),
            slot: group_by.len() + i,
        });
    }
    TupleSchema::new_with_aggregates(bindings, agg_bindings, arity)
}

fn validate_aggregate_expr(expr: &AnalyzedExpr) -> Result<()> {
    match expr {
        AnalyzedExpr::Function { name, args, .. } if is_aggregate_name(name) => {
            if args.len() != 1 {
                return Err(Error::execute(format!(
                    "COUNT expects 1 argument, found {}",
                    args.len()
                )));
            }
            Ok(())
        }
        AnalyzedExpr::Function { name, .. } => Err(Error::execute(format!(
            "unsupported aggregate function '{name}' in HashAggregate"
        ))),
        _ => Err(Error::execute(
            "HashAggregate aggregate entry is not a function",
        )),
    }
}

struct Acc {
    counts: Vec<i64>,
}

impl Acc {
    fn new(n: usize) -> Self {
        Self { counts: vec![0; n] }
    }

    fn update(
        &mut self,
        aggregates: &[AggregateOutput],
        tuple: &Tuple,
        schema: &TupleSchema,
    ) -> Result<()> {
        for (i, agg) in aggregates.iter().enumerate() {
            match &agg.expr {
                AnalyzedExpr::Function { name, args, .. } if is_aggregate_name(name) => {
                    match args.first() {
                        Some(AnalyzedFunctionArg::Star) => {
                            self.counts[i] = self.counts[i]
                                .checked_add(1)
                                .ok_or_else(|| Error::execute("COUNT overflow"))?;
                        }
                        Some(AnalyzedFunctionArg::Expression(e)) => {
                            let v = eval(e, tuple, schema)?;
                            if !v.is_null() {
                                self.counts[i] = self.counts[i]
                                    .checked_add(1)
                                    .ok_or_else(|| Error::execute("COUNT overflow"))?;
                            }
                        }
                        None => {
                            return Err(Error::execute("COUNT missing argument"));
                        }
                    }
                }
                _ => {
                    return Err(Error::execute(
                        "unsupported aggregate in HashAggregate update",
                    ));
                }
            }
        }
        Ok(())
    }

    fn finalize(self, mut key_vals: Vec<Value>) -> Vec<Value> {
        key_vals.reserve(self.counts.len());
        for c in self.counts {
            key_vals.push(Value::Integer(c));
        }
        key_vals
    }
}
