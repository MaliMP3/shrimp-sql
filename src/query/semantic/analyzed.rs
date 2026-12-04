use crate::query::ast::{BinaryOp, Ident, JoinType, Literal, UnaryOp};
use crate::query::lexer::token::Span;
use crate::query::semantic::catalog::{ColumnId, TableId};
use crate::query::semantic::types::DataType;

#[derive(Debug, Clone, PartialEq)]
pub enum AnalyzedStatement {
    Select(Box<AnalyzedSelect>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnalyzedSelect {
    pub distinct: bool,
    pub projection: Vec<AnalyzedSelectItem>,
    pub from: AnalyzedTableRef,
    pub joins: Vec<AnalyzedJoin>,
    pub selection: Option<AnalyzedExpr>,
    pub group_by: Vec<AnalyzedExpr>,
    pub having: Option<AnalyzedExpr>,
    pub order_by: Vec<AnalyzedOrderBy>,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnalyzedSelectItem {
    pub expr: AnalyzedExpr,

    pub output_name: String,
    pub alias: Option<Ident>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzedTableRef {
    pub table_id: TableId,
    pub name: Ident,
    pub alias: Option<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnalyzedJoin {
    pub join_type: JoinType,
    pub table: AnalyzedTableRef,
    pub on: Option<AnalyzedExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnalyzedOrderBy {
    pub expr: AnalyzedExpr,
    pub ascending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedColumnRef {
    pub table_id: TableId,
    pub column_id: ColumnId,
    pub data_type: DataType,
    pub nullable: bool,
    pub table_name: String,
    pub column_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnalyzedExpr {
    Literal {
        value: Literal,
        data_type: DataType,
        span: Span,
    },
    Column {
        column: ResolvedColumnRef,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<AnalyzedExpr>,
        data_type: DataType,
        span: Span,
    },
    Binary {
        left: Box<AnalyzedExpr>,
        op: BinaryOp,
        right: Box<AnalyzedExpr>,
        data_type: DataType,
        span: Span,
    },
    Function {
        name: String,
        args: Vec<AnalyzedFunctionArg>,
        data_type: DataType,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnalyzedFunctionArg {
    Expression(AnalyzedExpr),
    Star,
}

impl AnalyzedExpr {
    pub fn data_type(&self) -> DataType {
        match self {
            Self::Literal { data_type, .. }
            | Self::Unary { data_type, .. }
            | Self::Binary { data_type, .. }
            | Self::Function { data_type, .. } => *data_type,
            Self::Column { column, .. } => column.data_type,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            Self::Literal { span, .. }
            | Self::Column { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::Function { span, .. } => *span,
        }
    }

    pub fn is_aggregate(&self) -> bool {
        match self {
            Self::Function { name, .. } => is_aggregate_name(name),
            Self::Unary { expr, .. } => expr.is_aggregate(),
            Self::Binary { left, right, .. } => left.is_aggregate() || right.is_aggregate(),
            Self::Literal { .. } | Self::Column { .. } => false,
        }
    }

    pub fn contains_aggregate(&self) -> bool {
        match self {
            Self::Function { name, args, .. } => {
                if is_aggregate_name(name) {
                    return true;
                }
                args.iter().any(|a| match a {
                    AnalyzedFunctionArg::Expression(e) => e.contains_aggregate(),
                    AnalyzedFunctionArg::Star => false,
                })
            }
            Self::Unary { expr, .. } => expr.contains_aggregate(),
            Self::Binary { left, right, .. } => {
                left.contains_aggregate() || right.contains_aggregate()
            }
            Self::Literal { .. } | Self::Column { .. } => false,
        }
    }
}

pub fn is_aggregate_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("count")
}
