//! Etapa 5f: NestedLoopJoin (INNER / CROSS / LEFT / RIGHT).

use shrimp_sql::Error;
use shrimp_sql::query::ast::{BinaryOp, Literal};
use shrimp_sql::query::physical::PhysicalPlan;
use shrimp_sql::query::semantic::{
    AnalyzedExpr, AnalyzedSelectItem, ColumnId, DataType, ResolvedColumnRef, TableId,
};
use shrimp_sql::query::{
    ExecutionContext, JoinType, PhysicalField, Span, analyze, execute, lower, parse, plan,
};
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

fn seed_join_db(path: &std::path::Path) {
    let db = relational_db(path);
    let mut cat = load_catalog(&db).unwrap();
    let emp = cat
        .create_table(
            &db,
            "emps",
            vec![
                ColumnDef::new("id", ColumnType::Integer, false),
                ColumnDef::new("nome", ColumnType::String, false),
                ColumnDef::new("dept_id", ColumnType::Integer, true),
            ],
        )
        .unwrap();
    let dept = cat
        .create_table(
            &db,
            "depts",
            vec![
                ColumnDef::new("id", ColumnType::Integer, false),
                ColumnDef::new("nome", ColumnType::String, false),
            ],
        )
        .unwrap();
    let loc = cat
        .create_table(
            &db,
            "locs",
            vec![
                ColumnDef::new("dept_id", ColumnType::Integer, false),
                ColumnDef::new("cidade", ColumnType::String, false),
            ],
        )
        .unwrap();
    let store = RelationStore::new(&db);
    for row in [
        vec![
            Value::Integer(1),
            Value::String("Ana".into()),
            Value::Integer(10),
        ],
        vec![
            Value::Integer(2),
            Value::String("Bia".into()),
            Value::Integer(20),
        ],
        vec![Value::Integer(3), Value::String("Cia".into()), Value::Null],
        vec![
            Value::Integer(4),
            Value::String("Dia".into()),
            Value::Integer(99),
        ],
    ] {
        store.insert_row(&cat, emp, row).unwrap();
    }
    for row in [
        vec![Value::Integer(10), Value::String("Eng".into())],
        vec![Value::Integer(20), Value::String("RH".into())],
        vec![Value::Integer(30), Value::String("Legal".into())],
    ] {
        store.insert_row(&cat, dept, row).unwrap();
    }
    for row in [
        vec![Value::Integer(10), Value::String("SP".into())],
        vec![Value::Integer(20), Value::String("RJ".into())],
    ] {
        store.insert_row(&cat, loc, row).unwrap();
    }
    db.flush().unwrap();
    db.close().unwrap();
}

fn run_sql(db: &PagedDatabase, sql: &str) -> shrimp_sql::query::ExecuteOutput {
    let cat = load_catalog(db).unwrap();
    let logical = plan(&analyze(&parse(sql).unwrap(), &cat).unwrap(), &cat).unwrap();
    let physical = lower(&logical).unwrap();
    execute(&physical, &ExecutionContext::new(db, &cat)).unwrap()
}

#[test]
fn inner_join_matches_and_non_matches() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("inner.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
GLUE WITH depts
  ON emps.dept_id = depts.id;",
    );
    // Ana-Eng, Bia-RH; Cia NULL and Dia 99 drop
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(
        out.tuples[0].values(),
        &[Value::String("Ana".into()), Value::String("Eng".into())]
    );
    assert_eq!(
        out.tuples[1].values(),
        &[Value::String("Bia".into()), Value::String("RH".into())]
    );
}

#[test]
fn cross_join_cartesian() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cross.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.id, depts.id FROM emps CROSS GLUE WITH depts;",
    );
    assert_eq!(out.tuples.len(), 4 * 3);
}

#[test]
fn left_join_preserves_unmatched_left() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("left.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
LEFT GLUE WITH depts
  ON emps.dept_id = depts.id;",
    );
    assert_eq!(out.tuples.len(), 4);
    let cia = out
        .tuples
        .iter()
        .find(|t| t.values()[0] == Value::String("Cia".into()))
        .unwrap();
    assert_eq!(cia.values()[1], Value::Null);
    let dia = out
        .tuples
        .iter()
        .find(|t| t.values()[0] == Value::String("Dia".into()))
        .unwrap();
    assert_eq!(dia.values()[1], Value::Null);
}

#[test]
fn right_join_preserves_unmatched_right() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("right.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
RIGHT GLUE WITH depts
  ON emps.dept_id = depts.id;",
    );
    // Matches: Ana-Eng, Bia-RH; unmatched Legal
    assert_eq!(out.tuples.len(), 3);
    let legal = out
        .tuples
        .iter()
        .find(|t| t.values()[1] == Value::String("Legal".into()))
        .unwrap();
    assert_eq!(legal.values()[0], Value::Null);
}

#[test]
fn on_with_and_and_null_condition() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("on_and.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
GLUE WITH depts
  ON emps.dept_id = depts.id AND depts.id > 10;",
    );
    // Only Bia-RH (dept 20); Ana dept 10 fails AND
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values()[0], Value::String("Bia".into()));

    // NULL = id → unknown → no match for Cia
    let out = run_sql(
        &db,
        "BRINGME emps.nome FROM emps GLUE WITH depts ON emps.dept_id = depts.id;",
    );
    assert!(
        !out.tuples
            .iter()
            .any(|t| t.values()[0] == Value::String("Cia".into()))
    );
}

#[test]
fn empty_tables() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("empty.db");
    {
        let db = relational_db(&path);
        let mut cat = load_catalog(&db).unwrap();
        cat.create_table(
            &db,
            "a",
            vec![ColumnDef::new("id", ColumnType::Integer, false)],
        )
        .unwrap();
        let bid = cat
            .create_table(
                &db,
                "b",
                vec![ColumnDef::new("id", ColumnType::Integer, false)],
            )
            .unwrap();
        // insert one row only in b
        let store = RelationStore::new(&db);
        store
            .insert_row(&cat, bid, vec![Value::Integer(1)])
            .unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = open_relational(&path);

    let out = run_sql(&db, "BRINGME a.id, b.id FROM a GLUE WITH b ON a.id = b.id;");
    assert!(out.tuples.is_empty());

    let out = run_sql(
        &db,
        "BRINGME a.id, b.id FROM a LEFT GLUE WITH b ON a.id = b.id;",
    );
    assert!(out.tuples.is_empty()); // empty left

    let out = run_sql(
        &db,
        "BRINGME a.id, b.id FROM a RIGHT GLUE WITH b ON a.id = b.id;",
    );
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::Null, Value::Integer(1)]);

    let out = run_sql(&db, "BRINGME a.id, b.id FROM a CROSS GLUE WITH b;");
    assert!(out.tuples.is_empty());
}

#[test]
fn three_table_left_deep_join() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("three.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome, depts.nome, locs.cidade
FROM emps
GLUE WITH depts ON emps.dept_id = depts.id
GLUE WITH locs ON depts.id = locs.dept_id;",
    );
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(
        out.tuples[0].values(),
        &[
            Value::String("Ana".into()),
            Value::String("Eng".into()),
            Value::String("SP".into())
        ]
    );
}

#[test]
fn project_and_filter_after_join() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("after.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome
FROM emps
GLUE WITH depts ON emps.dept_id = depts.id
WHERE depts.nome = 'Eng';",
    );
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::String("Ana".into())]);
}

#[test]
fn same_column_name_different_tables() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("names.db");
    seed_join_db(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
GLUE WITH depts ON emps.dept_id = depts.id;",
    );
    // Both columns named "nome" but different TableId bindings
    assert_eq!(out.schema.bindings().len(), 2);
    assert_ne!(
        out.schema.bindings()[0].table_id,
        out.schema.bindings()[1].table_id
    );
    assert_eq!(out.tuples[0].values().len(), 2);
}

#[test]
fn incompatible_on_expression_errors() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("badon.db");
    seed_join_db(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let logical = plan(
        &analyze(
            &parse("BRINGME emps.nome FROM emps GLUE WITH depts ON emps.dept_id = depts.id;")
                .unwrap(),
            &cat,
        )
        .unwrap(),
        &cat,
    )
    .unwrap();
    let physical = lower(&logical).unwrap();
    // Replace ON with string + int
    let bad = match physical {
        PhysicalPlan::Project { input, .. } => match *input {
            PhysicalPlan::NestedLoopJoin {
                join_type,
                left,
                right,
                schema,
                ..
            } => PhysicalPlan::Project {
                input: Box::new(PhysicalPlan::NestedLoopJoin {
                    join_type,
                    left,
                    right,
                    on: Some(AnalyzedExpr::Binary {
                        left: Box::new(AnalyzedExpr::Column {
                            column: ResolvedColumnRef {
                                table_id: TableId(0),
                                column_id: ColumnId(1),
                                data_type: DataType::String,
                                nullable: false,
                                table_name: "emps".into(),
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
                    }),
                    schema,
                }),
                items: vec![AnalyzedSelectItem {
                    expr: AnalyzedExpr::Column {
                        column: ResolvedColumnRef {
                            table_id: TableId(0),
                            column_id: ColumnId(1),
                            data_type: DataType::String,
                            nullable: false,
                            table_name: "emps".into(),
                            column_name: "nome".into(),
                        },
                        span: span(),
                    },
                    output_name: "nome".into(),
                    alias: None,
                }],
                schema: vec![PhysicalField {
                    name: "nome".into(),
                    data_type: DataType::String,
                }],
            },
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let err = execute(&bad, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
}

#[test]
fn self_join_duplicate_bindings_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("self.db");
    seed_join_db(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    // Force NestedLoopJoin of emps with itself (same TableId bindings).
    let scan = PhysicalPlan::SeqScan {
        table_id: TableId(0),
        table_name: "emps".into(),
        alias: None,
        schema: vec![],
    };
    let plan = PhysicalPlan::NestedLoopJoin {
        join_type: JoinType::Cross,
        left: Box::new(scan.clone()),
        right: Box::new(scan),
        on: None,
        schema: vec![],
    };
    let err = execute(&plan, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
    assert!(
        err.to_string().contains("duplicate") || err.to_string().contains("self-join"),
        "{err}"
    );
}
