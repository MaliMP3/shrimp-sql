use crate::query::ast::{Ident, JoinType};
use crate::query::semantic::{
    AnalyzedExpr, AnalyzedOrderBy, AnalyzedSelectItem, DataType, TableId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalField {
    pub name: String,
    pub data_type: DataType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LogicalPlan {
    Scan {
        table_id: TableId,
        table_name: String,
        alias: Option<Ident>,
        schema: Vec<LogicalField>,
    },
    Join {
        join_type: JoinType,
        left: Box<LogicalPlan>,
        right: Box<LogicalPlan>,
        on: Option<AnalyzedExpr>,
        schema: Vec<LogicalField>,
    },
    Filter {
        input: Box<LogicalPlan>,
        predicate: AnalyzedExpr,
        schema: Vec<LogicalField>,
    },
    Aggregate {
        input: Box<LogicalPlan>,
        group_by: Vec<AnalyzedExpr>,
        aggregates: Vec<AggregateOutput>,
        schema: Vec<LogicalField>,
    },
    Project {
        input: Box<LogicalPlan>,
        items: Vec<AnalyzedSelectItem>,
        schema: Vec<LogicalField>,
    },
    Distinct {
        input: Box<LogicalPlan>,
        schema: Vec<LogicalField>,
    },
    Sort {
        input: Box<LogicalPlan>,
        keys: Vec<AnalyzedOrderBy>,
        schema: Vec<LogicalField>,
    },
    Offset {
        input: Box<LogicalPlan>,
        count: i64,
        schema: Vec<LogicalField>,
    },
    Limit {
        input: Box<LogicalPlan>,
        count: i64,
        schema: Vec<LogicalField>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct AggregateOutput {
    pub expr: AnalyzedExpr,
    pub output_name: String,
}

impl LogicalPlan {
    pub fn schema(&self) -> &[LogicalField] {
        match self {
            Self::Scan { schema, .. }
            | Self::Join { schema, .. }
            | Self::Filter { schema, .. }
            | Self::Aggregate { schema, .. }
            | Self::Project { schema, .. }
            | Self::Distinct { schema, .. }
            | Self::Sort { schema, .. }
            | Self::Offset { schema, .. }
            | Self::Limit { schema, .. } => schema,
        }
    }

    pub fn root_op(&self) -> &'static str {
        match self {
            Self::Scan { .. } => "Scan",
            Self::Join { .. } => "Join",
            Self::Filter { .. } => "Filter",
            Self::Aggregate { .. } => "Aggregate",
            Self::Project { .. } => "Project",
            Self::Distinct { .. } => "Distinct",
            Self::Sort { .. } => "Sort",
            Self::Offset { .. } => "Offset",
            Self::Limit { .. } => "Limit",
        }
    }

    pub fn shape(&self) -> String {
        let mut parts = Vec::new();
        self.collect_shape(&mut parts);
        parts.join("/")
    }

    fn collect_shape(&self, parts: &mut Vec<&'static str>) {
        match self {
            Self::Scan { .. } => parts.push("Scan"),
            Self::Join { left, right, .. } => {
                left.collect_shape(parts);
                parts.push("Join");

                let _ = right;
            }
            Self::Filter { input, .. } => {
                input.collect_shape(parts);
                parts.push("Filter");
            }
            Self::Aggregate { input, .. } => {
                input.collect_shape(parts);
                parts.push("Aggregate");
            }
            Self::Project { input, .. } => {
                input.collect_shape(parts);
                parts.push("Project");
            }
            Self::Distinct { input, .. } => {
                input.collect_shape(parts);
                parts.push("Distinct");
            }
            Self::Sort { input, .. } => {
                input.collect_shape(parts);
                parts.push("Sort");
            }
            Self::Offset { input, .. } => {
                input.collect_shape(parts);
                parts.push("Offset");
            }
            Self::Limit { input, .. } => {
                input.collect_shape(parts);
                parts.push("Limit");
            }
        }
    }
}
