use std::cmp::Ordering;

use crate::error::{Error, Result};
use crate::query::execute::expr::eval;
use crate::query::execute::tuple::{Tuple, TupleSchema};
use crate::query::semantic::AnalyzedOrderBy;
use crate::relational::Value;

pub(crate) fn run_sort(
    schema: TupleSchema,
    mut tuples: Vec<Tuple>,
    keys: &[AnalyzedOrderBy],
) -> Result<(TupleSchema, Vec<Tuple>)> {
    if keys.is_empty() {
        return Err(Error::execute("Sort requires at least one key"));
    }

    let mut keyed: Vec<(Vec<Value>, Tuple)> = Vec::with_capacity(tuples.len());
    for tuple in tuples.drain(..) {
        let mut row_keys = Vec::with_capacity(keys.len());
        for k in keys {
            row_keys.push(eval(&k.expr, &tuple, &schema)?);
        }
        keyed.push((row_keys, tuple));
    }

    ensure_keys_comparable(&keyed)?;

    let ascending: Vec<bool> = keys.iter().map(|k| k.ascending).collect();
    keyed.sort_by(|(a_keys, _), (b_keys, _)| {
        for (i, (av, bv)) in a_keys.iter().zip(b_keys.iter()).enumerate() {
            let mut ord = cmp_sort_values(av, bv);
            if !ascending[i] {
                ord = ord.reverse();
            }
            if ord != Ordering::Equal {
                return ord;
            }
        }
        Ordering::Equal
    });

    Ok((schema, keyed.into_iter().map(|(_, t)| t).collect()))
}

fn cmp_sort_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Greater,
        (_, Value::Null) => Ordering::Less,
        (Value::Boolean(a), Value::Boolean(b)) => a.cmp(b),
        (Value::Integer(a), Value::Integer(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => a.total_cmp(b),
        (Value::Integer(a), Value::Float(b)) => (*a as f64).total_cmp(b),
        (Value::Float(a), Value::Integer(b)) => a.total_cmp(&(*b as f64)),
        (Value::String(a), Value::String(b)) => a.cmp(b),

        (a, b) => sort_type_rank(a).cmp(&sort_type_rank(b)),
    }
}

fn sort_type_rank(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Boolean(_) => 1,
        Value::Integer(_) => 2,
        Value::Float(_) => 3,
        Value::String(_) => 4,
    }
}

fn ensure_keys_comparable(keyed: &[(Vec<Value>, Tuple)]) -> Result<()> {
    if keyed.is_empty() {
        return Ok(());
    }
    let width = keyed[0].0.len();
    for col in 0..width {
        let mut sample: Option<&Value> = None;
        for (keys, _) in keyed {
            let v = &keys[col];
            if matches!(v, Value::Null) {
                continue;
            }
            match sample {
                None => sample = Some(v),
                Some(s) => {
                    if !sort_compatible(s, v) {
                        return Err(Error::execute(format!(
                            "Sort key {col}: incompatible types {s:?} and {v:?}"
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

fn sort_compatible(a: &Value, b: &Value) -> bool {
    matches!(
        (a, b),
        (Value::Boolean(_), Value::Boolean(_))
            | (Value::Integer(_), Value::Integer(_))
            | (Value::Float(_), Value::Float(_))
            | (Value::Integer(_), Value::Float(_))
            | (Value::Float(_), Value::Integer(_))
            | (Value::String(_), Value::String(_))
            | (Value::Null, _)
            | (_, Value::Null)
    )
}
