use crate::query::ast::{Ident, JoinType};
use crate::query::planner::AggregateOutput;
use crate::query::semantic::{
    AnalyzedExpr, AnalyzedOrderBy, AnalyzedSelectItem, DataType, TableId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalField {
    pub name: String,
    pub data_type: DataType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PhysicalPlan {
    SeqScan {
        table_id: TableId,
        table_name: String,
        alias: Option<Ident>,
        schema: Vec<PhysicalField>,
    },
    NestedLoopJoin {
        join_type: JoinType,
        left: Box<PhysicalPlan>,
        right: Box<PhysicalPlan>,
        on: Option<AnalyzedExpr>,
        schema: Vec<PhysicalField>,
    },
    Filter {
        input: Box<PhysicalPlan>,
        predicate: AnalyzedExpr,
        schema: Vec<PhysicalField>,
    },
    Project {
        input: Box<PhysicalPlan>,
        items: Vec<AnalyzedSelectItem>,
        schema: Vec<PhysicalField>,
    },
    HashAggregate {
        input: Box<PhysicalPlan>,
        group_by: Vec<AnalyzedExpr>,
        aggregates: Vec<AggregateOutput>,
        schema: Vec<PhysicalField>,
    },
    Sort {
        input: Box<PhysicalPlan>,
        keys: Vec<AnalyzedOrderBy>,
        schema: Vec<PhysicalField>,
    },
    Distinct {
        input: Box<PhysicalPlan>,
        schema: Vec<PhysicalField>,
    },
    Offset {
        input: Box<PhysicalPlan>,
        count: i64,
        schema: Vec<PhysicalField>,
    },
    Limit {
        input: Box<PhysicalPlan>,
        count: i64,
        schema: Vec<PhysicalField>,
    },
}

impl PhysicalPlan {
    pub fn schema(&self) -> &[PhysicalField] {
        match self {
            Self::SeqScan { schema, .. }
            | Self::NestedLoopJoin { schema, .. }
            | Self::Filter { schema, .. }
            | Self::Project { schema, .. }
            | Self::HashAggregate { schema, .. }
            | Self::Sort { schema, .. }
            | Self::Distinct { schema, .. }
            | Self::Offset { schema, .. }
            | Self::Limit { schema, .. } => schema,
        }
    }

    pub fn root_op(&self) -> &'static str {
        match self {
            Self::SeqScan { .. } => "SeqScan",
            Self::NestedLoopJoin { .. } => "NestedLoopJoin",
            Self::Filter { .. } => "Filter",
            Self::Project { .. } => "Project",
            Self::HashAggregate { .. } => "HashAggregate",
            Self::Sort { .. } => "Sort",
            Self::Distinct { .. } => "Distinct",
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
            Self::SeqScan { .. } => parts.push("SeqScan"),
            Self::NestedLoopJoin { left, right, .. } => {
                left.collect_shape(parts);
                parts.push("NestedLoopJoin");
                let _ = right;
            }
            Self::Filter { input, .. } => {
                input.collect_shape(parts);
                parts.push("Filter");
            }
            Self::Project { input, .. } => {
                input.collect_shape(parts);
                parts.push("Project");
            }
            Self::HashAggregate { input, .. } => {
                input.collect_shape(parts);
                parts.push("HashAggregate");
            }
            Self::Sort { input, .. } => {
                input.collect_shape(parts);
                parts.push("Sort");
            }
            Self::Distinct { input, .. } => {
                input.collect_shape(parts);
                parts.push("Distinct");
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
