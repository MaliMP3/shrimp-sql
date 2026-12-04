pub mod ast;
pub mod execute;
pub mod lexer;
pub mod parser;
pub mod physical;
pub mod planner;
pub mod run;
pub mod semantic;

pub use ast::{
    BinaryOp, ColumnDefinition, ColumnReference, CreateTableStatement, DeleteStatement,
    DropTableStatement, Expression, FunctionArg, Ident, InsertStatement, JoinClause, JoinType,
    Literal, OrderByClause, SelectItem, SelectStatement, Statement, TableReference, UnaryOp,
    UpdateStatement,
};
pub use execute::{
    AggregateBinding, ColumnBinding, ExecuteOutput, ExecutionContext, Tuple, TupleSchema, eval,
    execute,
};
pub use lexer::{Span, Token, TokenKind, tokenize};
pub use parser::parse;
pub use physical::{PhysicalField, PhysicalPlan, lower};
pub use planner::{AggregateOutput, LogicalField, LogicalPlan, plan, plan_select};
pub use run::{RunOutput, run_bringme, run_sql};
pub use semantic::{
    AnalyzedExpr, AnalyzedFunctionArg, AnalyzedJoin, AnalyzedOrderBy, AnalyzedSelect,
    AnalyzedSelectItem, AnalyzedStatement, AnalyzedTableRef, Catalog, ColumnId, ColumnInfo,
    DataType, MemoryCatalog, ResolvedColumnRef, TableId, TableInfo, analyze, analyze_select,
    demo_catalog,
};
