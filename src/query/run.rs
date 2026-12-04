use crate::engine::PagedDatabase;
use crate::error::{Error, Result};
use crate::query::ast::{Expression, Ident, Literal, Statement};
use crate::query::execute::{ExecuteOutput, ExecutionContext, execute};
use crate::query::parser::parse;
use crate::query::physical::lower;
use crate::query::planner::plan;
use crate::query::semantic::analyze;
use crate::query::semantic::{Catalog, resolution_key};
use crate::relational::{ColumnDef, ColumnType, PersistentCatalog, RelationStore, TableId, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum RunOutput {
    Query(ExecuteOutput),

    Mutate { message: String },
}

pub fn run_bringme(
    sql: &str,
    db: &PagedDatabase,
    catalog: &PersistentCatalog,
) -> Result<ExecuteOutput> {
    let statement = parse(sql)?;
    match statement {
        Statement::Select(_) => {
            let analyzed = analyze(&statement, catalog)?;
            let logical = plan(&analyzed, catalog)?;
            let physical = lower(&logical)?;
            execute(&physical, &ExecutionContext::new(db, catalog))
        }
        other => Err(Error::execute(format!(
            "run_bringme only accepts BRINGME, found {}",
            statement_kind(&other)
        ))),
    }
}

pub fn run_sql(
    sql: &str,
    db: &PagedDatabase,
    catalog: &mut PersistentCatalog,
) -> Result<RunOutput> {
    let statement = parse(sql)?;
    match statement {
        Statement::Select(_) => {
            let analyzed = analyze(&statement, catalog)?;
            let logical = plan(&analyzed, catalog)?;
            let physical = lower(&logical)?;
            let out = execute(&physical, &ExecutionContext::new(db, catalog))?;
            Ok(RunOutput::Query(out))
        }
        Statement::CreateTable(stmt) => {
            let mut cols = Vec::with_capacity(stmt.columns.len());
            for col in &stmt.columns {
                let data_type = parse_column_type(&col.type_name)
                    .map_err(|msg| Error::parse(msg, col.span.line, col.span.column))?;
                cols.push(ColumnDef::new(
                    col.name.text.clone(),
                    data_type,
                    col.nullable,
                ));
            }
            let id = catalog.create_table(db, stmt.table.text.clone(), cols)?;
            Ok(RunOutput::Mutate {
                message: format!("hatched table '{}' (id {})", stmt.table.text, id.0),
            })
        }
        Statement::Insert(stmt) => {
            let key = resolution_key(&Ident::unquoted(stmt.table.clone()));
            let table_id = catalog.resolve_table(&key).ok_or_else(|| {
                Error::semantic(
                    format!("unknown table '{}'", stmt.table),
                    stmt.span.line,
                    stmt.span.column,
                )
            })?;
            let schema = catalog.schema(TableId(table_id.0)).ok_or_else(|| {
                Error::execute(format!("missing schema for table id {}", table_id.0))
            })?;
            let col_names: Vec<String> = schema.columns.iter().map(|c| c.name.clone()).collect();
            let col_nullability: Vec<bool> = schema.columns.iter().map(|c| c.nullable).collect();
            let arity = col_names.len();

            let col_index: Vec<usize> = stmt
                .columns
                .iter()
                .map(|name| {
                    let want = resolution_key(&Ident::unquoted(name.clone()));
                    col_names
                        .iter()
                        .position(|c| resolution_key(&Ident::unquoted(c.clone())) == want)
                        .ok_or_else(|| {
                            Error::semantic(
                                format!("unknown column '{}' in table '{}'", name, stmt.table),
                                stmt.span.line,
                                stmt.span.column,
                            )
                        })
                })
                .collect::<Result<Vec<_>>>()?;

            let store = RelationStore::new(db);
            let mut inserted = 0usize;
            for row_exprs in &stmt.values {
                let mut values = vec![Value::Null; arity];
                for (listed_i, expr) in row_exprs.iter().enumerate() {
                    let slot = col_index[listed_i];
                    values[slot] = literal_to_value(expr)?;
                }
                for (i, nullable) in col_nullability.iter().enumerate() {
                    if matches!(values[i], Value::Null) && !*nullable && !col_index.contains(&i) {
                        return Err(Error::relational(format!(
                            "column '{}' is NOT NULL and was omitted from ADD INTO",
                            col_names[i]
                        )));
                    }
                }
                store.insert_row(catalog, TableId(table_id.0), values)?;
                inserted += 1;
            }
            Ok(RunOutput::Mutate {
                message: format!(
                    "added {inserted} row{} into '{}'",
                    if inserted == 1 { "" } else { "s" },
                    stmt.table
                ),
            })
        }
        Statement::Update(s) => Err(Error::semantic(
            "UPDATE is not supported yet",
            s.span.line,
            s.span.column,
        )),
        Statement::Delete(s) => Err(Error::semantic(
            "FISH OUT is not supported yet",
            s.span.line,
            s.span.column,
        )),
    }
}

fn statement_kind(stmt: &Statement) -> &'static str {
    match stmt {
        Statement::Select(_) => "BRINGME",
        Statement::Insert(_) => "ADD INTO",
        Statement::CreateTable(_) => "HATCH TABLE",
        Statement::Update(_) => "UPDATE",
        Statement::Delete(_) => "FISH OUT",
    }
}

fn parse_column_type(name: &str) -> std::result::Result<ColumnType, String> {
    match name.to_ascii_uppercase().as_str() {
        "INTEGER" | "INT" => Ok(ColumnType::Integer),
        "FLOAT" | "REAL" | "DOUBLE" => Ok(ColumnType::Float),
        "STRING" | "TEXT" | "VARCHAR" => Ok(ColumnType::String),
        "BOOLEAN" | "BOOL" => Ok(ColumnType::Boolean),
        other => Err(format!(
            "unknown column type '{other}' (use INTEGER, FLOAT, STRING, BOOLEAN)"
        )),
    }
}

fn literal_to_value(expr: &Expression) -> Result<Value> {
    match expr {
        Expression::Literal(value) => Ok(match value {
            Literal::Null => Value::Null,
            Literal::Boolean(b) => Value::Boolean(*b),
            Literal::Integer(i) => Value::Integer(*i),
            Literal::Float(f) => Value::Float(*f),
            Literal::String(s) => Value::String(s.clone()),
        }),
        _ => Err(Error::execute(
            "ADD INTO VALUES only supports literals in this stage",
        )),
    }
}
