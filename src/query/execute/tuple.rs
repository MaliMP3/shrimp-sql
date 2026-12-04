use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::query::execute::expr_match::exprs_match;
use crate::query::semantic::{AnalyzedExpr, ColumnId, TableId};
use crate::relational::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnBinding {
    pub table_id: TableId,
    pub column_id: ColumnId,
    pub slot: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AggregateBinding {
    pub expr: AnalyzedExpr,
    pub slot: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TupleSchema {
    arity: usize,

    by_column: HashMap<(TableId, ColumnId), usize>,
    bindings: Vec<ColumnBinding>,
    aggregates: Vec<AggregateBinding>,
}

impl TupleSchema {
    pub fn new(bindings: Vec<ColumnBinding>, arity: usize) -> Result<Self> {
        Self::new_with_aggregates(bindings, Vec::new(), arity)
    }

    pub fn new_with_aggregates(
        bindings: Vec<ColumnBinding>,
        aggregates: Vec<AggregateBinding>,
        arity: usize,
    ) -> Result<Self> {
        let mut by_column = HashMap::with_capacity(bindings.len());
        for b in &bindings {
            if b.slot >= arity {
                return Err(Error::execute(format!(
                    "column binding slot {} out of range for tuple arity {arity}",
                    b.slot
                )));
            }
            let key = (b.table_id, b.column_id);
            if by_column.insert(key, b.slot).is_some() {
                return Err(Error::execute(format!(
                    "duplicate column binding for table_id={} column_id={}",
                    b.table_id.0, b.column_id.0
                )));
            }
        }
        for a in &aggregates {
            if a.slot >= arity {
                return Err(Error::execute(format!(
                    "aggregate binding slot {} out of range for tuple arity {arity}",
                    a.slot
                )));
            }
        }
        Ok(Self {
            arity,
            by_column,
            bindings,
            aggregates,
        })
    }

    pub fn arity(&self) -> usize {
        self.arity
    }

    pub fn bindings(&self) -> &[ColumnBinding] {
        &self.bindings
    }

    pub fn aggregates(&self) -> &[AggregateBinding] {
        &self.aggregates
    }

    pub fn slot(&self, table_id: TableId, column_id: ColumnId) -> Option<usize> {
        self.by_column.get(&(table_id, column_id)).copied()
    }

    pub fn aggregate_slot(&self, expr: &AnalyzedExpr) -> Option<usize> {
        self.aggregates
            .iter()
            .find(|a| exprs_match(&a.expr, expr))
            .map(|a| a.slot)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tuple {
    values: Vec<Value>,
}

impl Tuple {
    pub fn new(values: Vec<Value>) -> Self {
        Self { values }
    }

    pub fn values(&self) -> &[Value] {
        &self.values
    }

    pub fn into_values(self) -> Vec<Value> {
        self.values
    }

    pub fn get(&self, slot: usize) -> Option<&Value> {
        self.values.get(slot)
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}
