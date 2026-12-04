//! Etapa 5c: execute SeqScan / Filter / Project / Offset / Limit on disk data.

use shrimp_sql::Error;
use shrimp_sql::query::ast::{BinaryOp, Literal};
use shrimp_sql::query::physical::PhysicalPlan;
use shrimp_sql::query::semantic::{
    AnalyzedExpr, AnalyzedSelectItem, ColumnId, DataType, ResolvedColumnRef, TableId,
};
use shrimp_sql::query::{ExecutionContext, Span, analyze, execute, lower, parse, plan};
use shrimp_sql::relational::{ColumnDef, ColumnType, RelationStore, Value, load_catalog};
use shrimp_sql::{BTreeConfig, Durability, PagedDatabase, PagedDatabaseConfig};
use tempfile::tempdir;

fn relational_db(path: &std::path::Path) -> PagedDatabase {
    PagedDatabase::create_with_config(
        path,
        PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 16,
            btree: BTreeConfig {
                max_key_len: 64,
                max_val_len: 512,
            },
        },
    )
    .unwrap()
}

fn open_relational(path: &std::path::Path) -> PagedDatabase {
    PagedDatabase::open_with_config(
        path,
        PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 16,
            btree: BTreeConfig::default_slot(),
        },
    )
    .unwrap()
}

fn span() -> Span {
    Span {
        line: 1,
        column: 1,
        offset: 0,
    }
}

fn seed_camaroes(path: &std::path::Path) {
    let db = relational_db(path);
    let mut cat = load_catalog(&db).unwrap();
    let tid = cat
        .create_table(
            &db,
            "camaroes",
            vec![
                ColumnDef::new("id", ColumnType::Integer, false),
                ColumnDef::new("nome", ColumnType::String, false),
                ColumnDef::new("tamanho", ColumnType::Float, true),
            ],
        )
        .unwrap();
    let store = RelationStore::new(&db);
    store
        .insert_row(
            &cat,
            tid,
            vec![
                Value::Integer(1),
                Value::String("Ana".into()),
                Value::Float(10.0),
            ],
        )
        .unwrap();
    store
        .insert_row(
            &cat,
            tid,
            vec![Value::Integer(2), Value::String("Bia".into()), Value::Null],
        )
        .unwrap();
    store
        .insert_row(
            &cat,
            tid,
            vec![
                Value::Integer(3),
                Value::String("Cia".into()),
                Value::Float(3.0),
            ],
        )
        .unwrap();
    db.flush().unwrap();
    db.close().unwrap();
}

fn run_sql(db: &PagedDatabase, sql: &str) -> shrimp_sql::query::ExecuteOutput {
    let cat = load_catalog(db).unwrap();
    let logical = plan(&analyze(&parse(sql).unwrap(), &cat).unwrap(), &cat).unwrap();
    let physical = lower(&logical).unwrap();
    let ctx = ExecutionContext::new(db, &cat);
    execute(&physical, &ctx).unwrap()
}

#[test]
fn scan_empty_table() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("empty.db");
    {
        let db = relational_db(&path);
        let mut cat = load_catalog(&db).unwrap();
        cat.create_table(
            &db,
            "t",
            vec![ColumnDef::new("x", ColumnType::Integer, true)],
        )
        .unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME * FROM t;");
    assert!(out.tuples.is_empty());
    assert_eq!(out.schema.arity(), 1);
}

#[test]
fn scan_filled_and_project() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("filled.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME id, nome FROM camaroes;");
    assert_eq!(out.tuples.len(), 3);
    assert_eq!(
        out.tuples[0].values(),
        &[Value::Integer(1), Value::String("Ana".into())]
    );
    assert_eq!(out.tuples[1].values()[1], Value::String("Bia".into()));
    assert_eq!(out.tuples[2].values()[0], Value::Integer(3));
}

#[test]
fn persists_across_reopen_execute() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reopen.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME nome FROM camaroes;");
    assert_eq!(out.tuples.len(), 3);
    assert_eq!(out.tuples[0].values(), &[Value::String("Ana".into())]);
}

#[test]
fn filter_true_false_null() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("filter.db");
    seed_camaroes(&path);
    let db = open_relational(&path);

    // tamanho > 5 → Ana (10.0) only; Bia NULL discarded; Cia 3.0 false
    let out = run_sql(&db, "BRINGME nome FROM camaroes WHERE tamanho > 5;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::String("Ana".into())]);

    // NULL comparison yields unknown → no rows for `tamanho = NULL` style eq
    let out = run_sql(&db, "BRINGME nome FROM camaroes WHERE tamanho = 3;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::String("Cia".into())]);
}

#[test]
fn project_with_expression() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("proj.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME id + 1 FROM camaroes;");
    assert_eq!(out.tuples.len(), 3);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(2)]);
    assert_eq!(out.tuples[1].values(), &[Value::Integer(3)]);
    // computed expr: no column binding for result slot
    assert!(out.schema.bindings().is_empty());
}

#[test]
fn limit_and_offset() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("lim.db");
    seed_camaroes(&path);
    let db = open_relational(&path);

    let out = run_sql(&db, "BRINGME id FROM camaroes LIMIT 2;");
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(1)]);
    assert_eq!(out.tuples[1].values(), &[Value::Integer(2)]);

    let out = run_sql(&db, "BRINGME id FROM camaroes OFFSET 1 LIMIT 1;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(2)]);

    let out = run_sql(&db, "BRINGME id FROM camaroes LIMIT 0;");
    assert!(out.tuples.is_empty());

    let out = run_sql(&db, "BRINGME id FROM camaroes OFFSET 100;");
    assert!(out.tuples.is_empty());
}

#[test]
fn chained_filter_project_limit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("chain.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME nome FROM camaroes WHERE id > 1 LIMIT 1;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::String("Bia".into())]);
}

#[test]
fn unknown_table_on_execute() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("missing.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let phantom = PhysicalPlan::SeqScan {
        table_id: TableId(99),
        table_name: "ghost".into(),
        alias: None,
        schema: vec![],
    };
    let ctx = ExecutionContext::new(&db, &cat);
    let err = execute(&phantom, &ctx).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(err.to_string().contains("not found") || err.to_string().contains("99"));
}

#[test]
fn unsupported_ops_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("unsup.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let ctx = ExecutionContext::new(&db, &cat);

    let scan = PhysicalPlan::SeqScan {
        table_id: TableId(0),
        table_name: "camaroes".into(),
        alias: None,
        schema: vec![],
    };
    // INNER without ON is invalid; also same-table sides collide on merge.
    let join = PhysicalPlan::NestedLoopJoin {
        join_type: shrimp_sql::query::JoinType::Inner,
        left: Box::new(scan.clone()),
        right: Box::new(scan),
        on: None,
        schema: vec![],
    };
    let err = execute(&join, &ctx).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(
        err.to_string().contains("NestedLoopJoin") || err.to_string().contains("ON condition"),
        "{err}"
    );
}

#[test]
fn incompatible_expression_at_runtime() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("badexpr.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    // Hand-built Project: string + integer (bypasses semantic analysis).
    let logical = plan(
        &analyze(&parse("BRINGME * FROM camaroes;").unwrap(), &cat).unwrap(),
        &cat,
    )
    .unwrap();
    let physical = lower(&logical).unwrap();
    let bad = match physical {
        PhysicalPlan::Project { input, .. } => PhysicalPlan::Project {
            input,
            items: vec![AnalyzedSelectItem {
                expr: AnalyzedExpr::Binary {
                    left: Box::new(AnalyzedExpr::Column {
                        column: ResolvedColumnRef {
                            table_id: TableId(0),
                            column_id: ColumnId(1), // nome
                            data_type: DataType::String,
                            nullable: false,
                            table_name: "camaroes".into(),
                            column_name: "nome".into(),
                        },
                        span: span(),
                    }),
                    op: BinaryOp::Add,
                    right: Box::new(AnalyzedExpr::Literal {
                        value: Literal::Integer(1),
                        data_type: DataType::Integer,
                        span: span(),
                    }),
                    data_type: DataType::Integer,
                    span: span(),
                },
                output_name: "bad".into(),
                alias: None,
            }],
            schema: vec![shrimp_sql::query::PhysicalField {
                name: "bad".into(),
                data_type: DataType::Integer,
            }],
        },
        other => panic!("{other:?}"),
    };
    let ctx = ExecutionContext::new(&db, &cat);
    let err = execute(&bad, &ctx).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
}

#[test]
fn invalid_binding_after_project() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("badbind.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let logical = plan(
        &analyze(&parse("BRINGME nome FROM camaroes;").unwrap(), &cat).unwrap(),
        &cat,
    )
    .unwrap();
    let physical = lower(&logical).unwrap();
    // Filter on tamanho after projecting only nome → missing binding.
    let bad = PhysicalPlan::Filter {
        input: Box::new(physical),
        predicate: AnalyzedExpr::Column {
            column: ResolvedColumnRef {
                table_id: TableId(0),
                column_id: ColumnId(2),
                data_type: DataType::Float,
                nullable: true,
                table_name: "camaroes".into(),
                column_name: "tamanho".into(),
            },
            span: span(),
        },
        schema: vec![],
    };
    let ctx = ExecutionContext::new(&db, &cat);
    let err = execute(&bad, &ctx).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
    assert!(
        err.to_string().contains("binding") || err.to_string().contains("column"),
        "{err}"
    );
}

#[test]
fn binding_not_column_id_as_slot() {
    // Ensure SeqScan bindings resolve by ColumnId even when ids are non-dense
    // in the sense that lookup uses the map (create_table uses 0..n, so we
    // verify eval via binding after project of non-leading column).
    let dir = tempdir().unwrap();
    let path = dir.path().join("bind.db");
    seed_camaroes(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME tamanho, id FROM camaroes;");
    assert_eq!(out.tuples[0].values()[0], Value::Float(10.0));
    assert_eq!(out.tuples[0].values()[1], Value::Integer(1));
    // id is ColumnId(0) but lives in slot 1 after project
    let slot = out
        .schema
        .slot(TableId(0), ColumnId(0))
        .expect("id binding");
    assert_eq!(slot, 1);
    let slot_tam = out.schema.slot(TableId(0), ColumnId(2)).unwrap();
    assert_eq!(slot_tam, 0);
}
