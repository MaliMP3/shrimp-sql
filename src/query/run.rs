use crate::engine::PagedDatabase;
use crate::error::{Error, Result};
use crate::query::ast::{
    DeleteStatement, DropTableStatement, Expression, Ident, Literal, Statement, UpdateStatement,
};
use crate::query::execute::{
    ColumnBinding, ExecuteOutput, ExecutionContext, Tuple, TupleSchema, eval, execute,
};
use crate::query::parser::parse;
use crate::query::physical::lower;
use crate::query::planner::plan;
use crate::query::semantic::analyze;
use crate::query::semantic::{
    Catalog, Scope, TableId as QueryTableId, analyze_expr, expect_boolean_like, resolution_key,
};
use crate::relational::{
    ColumnDef, ColumnType, PersistentCatalog, RelationStore, RowId, TableId, Value,
};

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
        Statement::Update(stmt) => exec_update(db, catalog, &stmt),
        Statement::Delete(stmt) => exec_delete(db, catalog, &stmt),
        Statement::DropTable(stmt) => exec_drop_table(db, catalog, &stmt),
    }
}

fn exec_update(
    db: &PagedDatabase,
    catalog: &PersistentCatalog,
    stmt: &UpdateStatement,
) -> Result<RunOutput> {
    let (query_tid, table_name, tuple_schema, rows) =
        load_table_rows(db, catalog, &stmt.table, stmt.span)?;
    let mut scope = Scope::new();
    scope.push_source(query_tid, table_name.clone(), None, stmt.span)?;

    let mut assignments = Vec::with_capacity(stmt.assignments.len());
    for (col_name, expr) in &stmt.assignments {
        let col_key = resolution_key(&Ident::unquoted(col_name.clone()));
        let column_id = catalog.resolve_column(query_tid, &col_key).ok_or_else(|| {
            Error::semantic(
                format!("unknown column '{col_name}' in table '{table_name}'"),
                stmt.span.line,
                stmt.span.column,
            )
        })?;
        let slot = tuple_schema.slot(query_tid, column_id).ok_or_else(|| {
            Error::execute(format!("UPDATE: missing binding for column '{col_name}'"))
        })?;
        let analyzed = analyze_expr(expr, catalog, &scope)?;
        if analyzed.contains_aggregate() {
            return Err(Error::semantic(
                "aggregate functions are not allowed in UPDATE SET",
                stmt.span.line,
                stmt.span.column,
            ));
        }
        assignments.push((slot, analyzed));
    }

    let predicate = match &stmt.selection {
        Some(expr) => {
            let analyzed = analyze_expr(expr, catalog, &scope)?;
            expect_boolean_like(&analyzed, "WHERE")?;
            if analyzed.contains_aggregate() {
                return Err(Error::semantic(
                    "aggregate functions are not allowed in UPDATE WHERE",
                    stmt.span.line,
                    stmt.span.column,
                ));
            }
            Some(analyzed)
        }
        None => None,
    };

    let store = RelationStore::new(db);
    let mut updated = 0usize;
    for (row_id, values) in rows {
        let tuple = Tuple::new(values.clone());
        if !row_matches(&predicate, &tuple, &tuple_schema)? {
            continue;
        }
        let mut new_values = values;
        for (slot, expr) in &assignments {
            new_values[*slot] = eval(expr, &tuple, &tuple_schema)?;
        }
        store.update_row(catalog, TableId(query_tid.0), row_id, new_values)?;
        updated += 1;
    }

    Ok(RunOutput::Mutate {
        message: format!(
            "updated {updated} row{} in '{table_name}'",
            if updated == 1 { "" } else { "s" }
        ),
    })
}

fn exec_delete(
    db: &PagedDatabase,
    catalog: &PersistentCatalog,
    stmt: &DeleteStatement,
) -> Result<RunOutput> {
    let (query_tid, table_name, tuple_schema, rows) =
        load_table_rows(db, catalog, &stmt.table, stmt.span)?;
    let mut scope = Scope::new();
    scope.push_source(query_tid, table_name.clone(), None, stmt.span)?;

    let predicate = match &stmt.selection {
        Some(expr) => {
            let analyzed = analyze_expr(expr, catalog, &scope)?;
            expect_boolean_like(&analyzed, "WHERE")?;
            if analyzed.contains_aggregate() {
                return Err(Error::semantic(
                    "aggregate functions are not allowed in FISH OUT WHERE",
                    stmt.span.line,
                    stmt.span.column,
                ));
            }
            Some(analyzed)
        }
        None => None,
    };

    let store = RelationStore::new(db);
    let mut deleted = 0usize;
    for (row_id, values) in rows {
        let tuple = Tuple::new(values);
        if !row_matches(&predicate, &tuple, &tuple_schema)? {
            continue;
        }
        if store.delete_row(TableId(query_tid.0), row_id)? {
            deleted += 1;
        }
    }

    Ok(RunOutput::Mutate {
        message: format!(
            "fished out {deleted} row{} from '{table_name}'",
            if deleted == 1 { "" } else { "s" }
        ),
    })
}

fn exec_drop_table(
    db: &PagedDatabase,
    catalog: &mut PersistentCatalog,
    stmt: &DropTableStatement,
) -> Result<RunOutput> {
    let key = resolution_key(&Ident::unquoted(stmt.table.clone()));
    if catalog.resolve_table(&key).is_none() {
        return Err(Error::semantic(
            format!("unknown table '{}'", stmt.table),
            stmt.span.line,
            stmt.span.column,
        ));
    }
    let id = catalog.drop_table(db, &stmt.table)?;
    Ok(RunOutput::Mutate {
        message: format!("sank table '{}' (id {})", stmt.table, id.0),
    })
}

type LoadedRows = (QueryTableId, String, TupleSchema, Vec<(RowId, Vec<Value>)>);

fn load_table_rows(
    db: &PagedDatabase,
    catalog: &PersistentCatalog,
    table: &str,
    span: crate::query::lexer::token::Span,
) -> Result<LoadedRows> {
    let key = resolution_key(&Ident::unquoted(table.to_string()));
    let query_tid = catalog.resolve_table(&key).ok_or_else(|| {
        Error::semantic(format!("unknown table '{table}'"), span.line, span.column)
    })?;
    let schema = catalog
        .schema(TableId(query_tid.0))
        .ok_or_else(|| Error::execute(format!("missing schema for table id {}", query_tid.0)))?;
    let table_name = schema.name.clone();

    let mut bindings = Vec::with_capacity(schema.columns.len());
    for (slot, col) in schema.columns.iter().enumerate() {
        bindings.push(ColumnBinding {
            table_id: query_tid,
            column_id: crate::query::semantic::ColumnId(col.id.0),
            slot,
        });
    }
    let tuple_schema = TupleSchema::new(bindings, schema.columns.len())?;

    let store = RelationStore::new(db);
    let scanned = store.scan_table(catalog, TableId(query_tid.0))?;
    let mut rows = Vec::with_capacity(scanned.len());
    for row in scanned {
        if row.values.len() != tuple_schema.arity() {
            return Err(Error::execute(format!(
                "row arity {} does not match schema arity {}",
                row.values.len(),
                tuple_schema.arity()
            )));
        }
        rows.push((row.row_id, row.values));
    }
    Ok((query_tid, table_name, tuple_schema, rows))
}

fn row_matches(
    predicate: &Option<crate::query::semantic::AnalyzedExpr>,
    tuple: &Tuple,
    schema: &TupleSchema,
) -> Result<bool> {
    match predicate {
        None => Ok(true),
        Some(expr) => match eval(expr, tuple, schema)? {
            Value::Boolean(true) => Ok(true),
            Value::Boolean(false) | Value::Null => Ok(false),
            other => Err(Error::execute(format!(
                "WHERE predicate must be boolean or NULL, found {other:?}"
            ))),
        },
    }
}

fn statement_kind(stmt: &Statement) -> &'static str {
    match stmt {
        Statement::Select(_) => "BRINGME",
        Statement::Insert(_) => "ADD INTO",
        Statement::CreateTable(_) => "HATCH TABLE",
        Statement::Update(_) => "UPDATE",
        Statement::Delete(_) => "FISH OUT",
        Statement::DropTable(_) => "SINK TABLE",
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
