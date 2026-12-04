use std::collections::HashSet;

use crate::error::Result;
use crate::query::execute::tuple::{Tuple, TupleSchema};
use crate::query::execute::value_key::TupleKey;

pub(crate) fn run_distinct(
    schema: TupleSchema,
    tuples: Vec<Tuple>,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(tuples.len());
    for tuple in tuples {
        let key = TupleKey::from_tuple_values(tuple.values());
        if seen.insert(key) {
            out.push(tuple);
        }
    }
    Ok((schema, out))
}
