use crate::error::{Error, Result};
use crate::query::execute::tuple::{Tuple, TupleSchema};

pub(crate) fn run_offset(
    schema: TupleSchema,
    tuples: Vec<Tuple>,
    count: i64,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    if count < 0 {
        return Err(Error::execute(format!(
            "OFFSET must be non-negative, got {count}"
        )));
    }
    let n = count as usize;
    let out = if n >= tuples.len() {
        Vec::new()
    } else {
        tuples.into_iter().skip(n).collect()
    };
    Ok((schema, out))
}

pub(crate) fn run_limit(
    schema: TupleSchema,
    tuples: Vec<Tuple>,
    count: i64,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    if count < 0 {
        return Err(Error::execute(format!(
            "LIMIT must be non-negative, got {count}"
        )));
    }
    let n = count as usize;
    let out = tuples.into_iter().take(n).collect();
    Ok((schema, out))
}
