use crate::error::{Error, Result};
use crate::query::ast::JoinType;
use crate::query::execute::expr::eval;
use crate::query::execute::tuple::{AggregateBinding, ColumnBinding, Tuple, TupleSchema};
use crate::query::semantic::AnalyzedExpr;
use crate::relational::Value;

pub(crate) fn run_nested_loop_join(
    join_type: JoinType,
    left_schema: &TupleSchema,
    left_tuples: Vec<Tuple>,
    right_schema: &TupleSchema,
    right_tuples: Vec<Tuple>,
    on: Option<&AnalyzedExpr>,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    match (join_type, on) {
        (JoinType::Cross, Some(_)) => {
            return Err(Error::execute("CROSS JOIN must not have an ON condition"));
        }
        (JoinType::Cross, None) => {}
        (_, None) => {
            return Err(Error::execute(
                "non-CROSS NestedLoopJoin requires an ON condition",
            ));
        }
        (_, Some(_)) => {}
    }

    let out_schema = merge_schemas(left_schema, right_schema)?;
    let left_arity = left_schema.arity();
    let right_arity = right_schema.arity();

    let out = match join_type {
        JoinType::Cross => {
            let mut out = Vec::with_capacity(left_tuples.len().saturating_mul(right_tuples.len()));
            for l in &left_tuples {
                for r in &right_tuples {
                    out.push(concat_tuples(l, r));
                }
            }
            out
        }
        JoinType::Inner => {
            let on = on.expect("INNER has ON");
            let mut out = Vec::new();
            for l in &left_tuples {
                for r in &right_tuples {
                    let combined = concat_tuples(l, r);
                    if on_matches(on, &combined, &out_schema)? {
                        out.push(combined);
                    }
                }
            }
            out
        }
        JoinType::Left => {
            let on = on.expect("LEFT has ON");
            let mut out = Vec::new();
            for l in &left_tuples {
                let mut matched = false;
                for r in &right_tuples {
                    let combined = concat_tuples(l, r);
                    if on_matches(on, &combined, &out_schema)? {
                        out.push(combined);
                        matched = true;
                    }
                }
                if !matched {
                    out.push(pad_right(l, right_arity));
                }
            }
            out
        }
        JoinType::Right => {
            let on = on.expect("RIGHT has ON");
            let mut out = Vec::new();
            for r in &right_tuples {
                let mut matched = false;
                for l in &left_tuples {
                    let combined = concat_tuples(l, r);
                    if on_matches(on, &combined, &out_schema)? {
                        out.push(combined);
                        matched = true;
                    }
                }
                if !matched {
                    out.push(pad_left(r, left_arity));
                }
            }
            out
        }
    };

    Ok((out_schema, out))
}

fn on_matches(on: &AnalyzedExpr, tuple: &Tuple, schema: &TupleSchema) -> Result<bool> {
    match eval(on, tuple, schema)? {
        Value::Boolean(true) => Ok(true),
        Value::Boolean(false) | Value::Null => Ok(false),
        other => Err(Error::execute(format!(
            "JOIN ON must be boolean or NULL, found {other:?}"
        ))),
    }
}

fn concat_tuples(left: &Tuple, right: &Tuple) -> Tuple {
    let mut values = Vec::with_capacity(left.len() + right.len());
    values.extend_from_slice(left.values());
    values.extend_from_slice(right.values());
    Tuple::new(values)
}

fn pad_right(left: &Tuple, right_arity: usize) -> Tuple {
    let mut values = left.values().to_vec();
    values.extend(std::iter::repeat_n(Value::Null, right_arity));
    Tuple::new(values)
}

fn pad_left(right: &Tuple, left_arity: usize) -> Tuple {
    let mut values = Vec::with_capacity(left_arity + right.len());
    values.extend(std::iter::repeat_n(Value::Null, left_arity));
    values.extend_from_slice(right.values());
    Tuple::new(values)
}

fn merge_schemas(left: &TupleSchema, right: &TupleSchema) -> Result<TupleSchema> {
    let offset = left.arity();
    let arity = offset + right.arity();

    let mut bindings = left.bindings().to_vec();
    for b in right.bindings() {
        bindings.push(ColumnBinding {
            table_id: b.table_id,
            column_id: b.column_id,
            slot: b.slot + offset,
        });
    }

    let mut aggregates = left.aggregates().to_vec();
    for a in right.aggregates() {
        aggregates.push(AggregateBinding {
            expr: a.expr.clone(),
            slot: a.slot + offset,
        });
    }

    TupleSchema::new_with_aggregates(bindings, aggregates, arity).map_err(|err| match err {
        Error::Execute { message } if message.contains("duplicate column binding") => {
            Error::execute(format!(
                "{message}; NestedLoopJoin cannot merge sides that share the same \
                     (TableId, ColumnId) (self-join is not supported in stage 5f)"
            ))
        }
        other => other,
    })
}
