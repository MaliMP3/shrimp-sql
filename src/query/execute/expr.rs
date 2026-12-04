use crate::error::{Error, Result};
use crate::query::ast::{BinaryOp, Literal, UnaryOp};
use crate::query::execute::tuple::{Tuple, TupleSchema};
use crate::query::semantic::{AnalyzedExpr, is_aggregate_name};
use crate::relational::Value;

pub fn eval(expr: &AnalyzedExpr, tuple: &Tuple, schema: &TupleSchema) -> Result<Value> {
    match expr {
        AnalyzedExpr::Literal { value, .. } => Ok(literal_to_value(value)),
        AnalyzedExpr::Column { column, .. } => {
            let slot = schema
                .slot(column.table_id, column.column_id)
                .ok_or_else(|| {
                    Error::execute(format!(
                        "no column binding for table_id={} column_id={} ('{}.{}')",
                        column.table_id.0,
                        column.column_id.0,
                        column.table_name,
                        column.column_name
                    ))
                })?;
            tuple.get(slot).cloned().ok_or_else(|| {
                Error::execute(format!(
                    "tuple missing slot {slot} (arity {}) for column '{}.{}'",
                    tuple.len(),
                    column.table_name,
                    column.column_name
                ))
            })
        }
        AnalyzedExpr::Unary {
            op, expr: inner, ..
        } => {
            let v = eval(inner, tuple, schema)?;
            eval_unary(*op, v)
        }
        AnalyzedExpr::Binary {
            left, op, right, ..
        } => match op {
            BinaryOp::And | BinaryOp::Or => {
                let l = eval(left, tuple, schema)?;
                let r = eval(right, tuple, schema)?;
                eval_bool_binop(*op, l, r)
            }
            _ => {
                let l = eval(left, tuple, schema)?;
                let r = eval(right, tuple, schema)?;
                eval_binop(*op, l, r)
            }
        },
        AnalyzedExpr::Function { name, .. } if is_aggregate_name(name) => {
            let slot = schema.aggregate_slot(expr).ok_or_else(|| {
                Error::execute(format!(
                    "no aggregate binding for '{name}' (not in HashAggregate output)"
                ))
            })?;
            tuple.get(slot).cloned().ok_or_else(|| {
                Error::execute(format!(
                    "tuple missing aggregate slot {slot} (arity {})",
                    tuple.len()
                ))
            })
        }
        AnalyzedExpr::Function { name, .. } => Err(Error::execute(format!(
            "function '{name}' cannot be evaluated as a scalar expression in this stage"
        ))),
    }
}

fn literal_to_value(lit: &Literal) -> Value {
    match lit {
        Literal::Null => Value::Null,
        Literal::Boolean(b) => Value::Boolean(*b),
        Literal::Integer(i) => Value::Integer(*i),
        Literal::Float(f) => Value::Float(*f),
        Literal::String(s) => Value::String(s.clone()),
    }
}

fn eval_unary(op: UnaryOp, v: Value) -> Result<Value> {
    match op {
        UnaryOp::Not => match truth(v)? {
            Truth::True => Ok(Value::Boolean(false)),
            Truth::False => Ok(Value::Boolean(true)),
            Truth::Unknown => Ok(Value::Null),
        },
        UnaryOp::Plus => match v {
            Value::Null => Ok(Value::Null),
            Value::Integer(i) => Ok(Value::Integer(i)),
            Value::Float(f) => Ok(Value::Float(f)),
            other => Err(Error::execute(format!(
                "unary + requires a numeric operand, found {other:?}"
            ))),
        },
        UnaryOp::Minus => match v {
            Value::Null => Ok(Value::Null),
            Value::Integer(i) => i
                .checked_neg()
                .map(Value::Integer)
                .ok_or_else(|| Error::execute("integer overflow in unary -")),
            Value::Float(f) => Ok(Value::Float(-f)),
            other => Err(Error::execute(format!(
                "unary - requires a numeric operand, found {other:?}"
            ))),
        },
    }
}

fn eval_binop(op: BinaryOp, left: Value, right: Value) -> Result<Value> {
    match op {
        BinaryOp::And | BinaryOp::Or => eval_bool_binop(op, left, right),
        BinaryOp::Eq
        | BinaryOp::Neq
        | BinaryOp::Lt
        | BinaryOp::Lte
        | BinaryOp::Gt
        | BinaryOp::Gte => eval_compare(op, left, right),
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
            eval_arith(op, left, right)
        }
    }
}

fn eval_bool_binop(op: BinaryOp, left: Value, right: Value) -> Result<Value> {
    let l = truth(left)?;
    let r = truth(right)?;
    let out = match op {
        BinaryOp::And => match (l, r) {
            (Truth::False, _) | (_, Truth::False) => Truth::False,
            (Truth::True, Truth::True) => Truth::True,
            _ => Truth::Unknown,
        },
        BinaryOp::Or => match (l, r) {
            (Truth::True, _) | (_, Truth::True) => Truth::True,
            (Truth::False, Truth::False) => Truth::False,
            _ => Truth::Unknown,
        },
        _ => unreachable!("eval_bool_binop only for And/Or"),
    };
    Ok(match out {
        Truth::True => Value::Boolean(true),
        Truth::False => Value::Boolean(false),
        Truth::Unknown => Value::Null,
    })
}

#[derive(Clone, Copy)]
enum Truth {
    True,
    False,
    Unknown,
}

fn truth(v: Value) -> Result<Truth> {
    match v {
        Value::Null => Ok(Truth::Unknown),
        Value::Boolean(true) => Ok(Truth::True),
        Value::Boolean(false) => Ok(Truth::False),
        other => Err(Error::execute(format!(
            "boolean operator requires boolean or NULL, found {other:?}"
        ))),
    }
}

fn eval_compare(op: BinaryOp, left: Value, right: Value) -> Result<Value> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }

    let ord = partial_cmp_values(&left, &right)?;
    let result = match op {
        BinaryOp::Eq => match (&left, &right) {
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Integer(a), Value::Float(b)) => *a as f64 == *b,
            (Value::Float(a), Value::Integer(b)) => *a == *b as f64,
            _ => ord == Some(std::cmp::Ordering::Equal),
        },
        BinaryOp::Neq => match (&left, &right) {
            (Value::Float(a), Value::Float(b)) => a != b,
            (Value::Integer(a), Value::Float(b)) => *a as f64 != *b,
            (Value::Float(a), Value::Integer(b)) => *a != *b as f64,
            _ => ord != Some(std::cmp::Ordering::Equal),
        },
        BinaryOp::Lt => ord == Some(std::cmp::Ordering::Less),
        BinaryOp::Lte => matches!(
            ord,
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ),
        BinaryOp::Gt => ord == Some(std::cmp::Ordering::Greater),
        BinaryOp::Gte => matches!(
            ord,
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
        ),
        _ => unreachable!(),
    };

    Ok(Value::Boolean(result))
}

fn partial_cmp_values(left: &Value, right: &Value) -> Result<Option<std::cmp::Ordering>> {
    match (left, right) {
        (Value::Boolean(a), Value::Boolean(b)) => Ok(a.partial_cmp(b)),
        (Value::Integer(a), Value::Integer(b)) => Ok(a.partial_cmp(b)),
        (Value::Float(a), Value::Float(b)) => Ok(a.partial_cmp(b)),
        (Value::Integer(a), Value::Float(b)) => Ok((*a as f64).partial_cmp(b)),
        (Value::Float(a), Value::Integer(b)) => Ok(a.partial_cmp(&(*b as f64))),
        (Value::String(a), Value::String(b)) => Ok(Some(a.cmp(b))),
        (Value::Null, _) | (_, Value::Null) => Ok(None),
        (l, r) => Err(Error::execute(format!(
            "incompatible types for comparison: {l:?} and {r:?}"
        ))),
    }
}

fn eval_arith(op: BinaryOp, left: Value, right: Value) -> Result<Value> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }

    let use_float = matches!(left, Value::Float(_)) || matches!(right, Value::Float(_));
    if use_float {
        let a = as_f64(&left)?;
        let b = as_f64(&right)?;
        if matches!(op, BinaryOp::Div | BinaryOp::Mod) && b == 0.0 {
            return Err(Error::execute("division by zero"));
        }
        let out = match op {
            BinaryOp::Add => a + b,
            BinaryOp::Sub => a - b,
            BinaryOp::Mul => a * b,
            BinaryOp::Div => a / b,
            BinaryOp::Mod => a % b,
            _ => unreachable!(),
        };
        Ok(Value::Float(out))
    } else {
        let a = as_i64(&left)?;
        let b = as_i64(&right)?;
        if matches!(op, BinaryOp::Div | BinaryOp::Mod) && b == 0 {
            return Err(Error::execute("division by zero"));
        }
        let out = match op {
            BinaryOp::Add => a
                .checked_add(b)
                .ok_or_else(|| Error::execute("integer overflow in +"))?,
            BinaryOp::Sub => a
                .checked_sub(b)
                .ok_or_else(|| Error::execute("integer overflow in -"))?,
            BinaryOp::Mul => a
                .checked_mul(b)
                .ok_or_else(|| Error::execute("integer overflow in *"))?,
            BinaryOp::Div => a
                .checked_div(b)
                .ok_or_else(|| Error::execute("integer overflow in /"))?,

            BinaryOp::Mod => a
                .checked_rem(b)
                .ok_or_else(|| Error::execute("integer overflow in %"))?,
            _ => unreachable!(),
        };
        Ok(Value::Integer(out))
    }
}

fn as_i64(v: &Value) -> Result<i64> {
    match v {
        Value::Integer(i) => Ok(*i),
        other => Err(Error::execute(format!(
            "arithmetic requires numeric operands, found {other:?}"
        ))),
    }
}

fn as_f64(v: &Value) -> Result<f64> {
    match v {
        Value::Integer(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        other => Err(Error::execute(format!(
            "arithmetic requires numeric operands, found {other:?}"
        ))),
    }
}
