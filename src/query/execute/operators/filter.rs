use crate::error::{Error, Result};
use crate::query::execute::expr::eval;
use crate::query::execute::tuple::{Tuple, TupleSchema};
use crate::query::semantic::AnalyzedExpr;
use crate::relational::Value;

pub(crate) fn run_filter(
    input_schema: &TupleSchema,
    tuples: Vec<Tuple>,
    predicate: &AnalyzedExpr,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    let mut out = Vec::new();
    for tuple in tuples {
        match eval(predicate, &tuple, input_schema)? {
            Value::Boolean(true) => out.push(tuple),
            Value::Boolean(false) | Value::Null => {}
            other => {
                return Err(Error::execute(format!(
                    "Filter predicate must be boolean or NULL, found {other:?}"
                )));
            }
        }
    }
    Ok((input_schema.clone(), out))
}
