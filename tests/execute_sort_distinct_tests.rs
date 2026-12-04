//! Etapa 5d: Sort and Distinct execution.

use shrimp_sql::Error;
use shrimp_sql::query::ast::{BinaryOp, Literal};
use shrimp_sql::query::physical::PhysicalPlan;
use shrimp_sql::query::semantic::{
    AnalyzedExpr, AnalyzedOrderBy, ColumnId, DataType, ResolvedColumnRef, TableId,
};
use shrimp_sql::query::{
    ExecutionContext, PhysicalField, Span, analyze, execute, lower, parse, plan,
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

fn seed_sort_table(path: &std::path::Path) {
    let db = relational_db(path);
    let mut cat = load_catalog(&db).unwrap();
    let tid = cat
        .create_table(
            &db,
            "items",
            vec![
                ColumnDef::new("grp", ColumnType::Integer, false),
                ColumnDef::new("nome", ColumnType::String, false),
                ColumnDef::new("val", ColumnType::Float, true),
            ],
        )
        .unwrap();
    let store = RelationStore::new(&db);
    // Insert order: used to verify Sort stability and Distinct first-wins.
    let rows = [
        (1, "c", Some(2.0)),
        (1, "a", Some(1.0)),
        (2, "b", None),
        (1, "a", Some(1.0)), // duplicate of (grp,nome,val) for distinct tests
        (2, "a", Some(3.0)),
        (1, "b", Some(f64::NAN)),
    ];
    for (grp, nome, val) in rows {
        store
            .insert_row(
                &cat,
                tid,
                vec![
                    Value::Integer(grp),
                    Value::String(nome.into()),
                    match val {
                        Some(v) if v.is_nan() => Value::Float(f64::NAN),
                        Some(v) => Value::Float(v),
                        None => Value::Null,
                    },
                ],
            )
            .unwrap();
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
fn sort_asc_and_desc() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sort_ad.db");
    seed_sort_table(&path);
    let db = open_relational(&path);

    let out = run_sql(&db, "BRINGME nome FROM items SORT BY nome ASC;");
    let names: Vec<_> = out
        .tuples
        .iter()
        .map(|t| match &t.values()[0] {
            Value::String(s) => s.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(names, ["a", "a", "a", "b", "b", "c"]);

    let out = run_sql(&db, "BRINGME nome FROM items SORT BY nome DESC;");
    let names: Vec<_> = out
        .tuples
        .iter()
        .map(|t| match &t.values()[0] {
            Value::String(s) => s.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(names, ["c", "b", "b", "a", "a", "a"]);
}

#[test]
fn sort_multi_key_and_stability() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sort_multi.db");
    seed_sort_table(&path);
    let db = open_relational(&path);

    // Same grp=1, nome='a' appears twice with same keys; stable sort keeps insert order.
    let out = run_sql(
        &db,
        "BRINGME grp, nome, val FROM items SORT BY grp ASC, nome ASC;",
    );
    let pairs: Vec<_> = out
        .tuples
        .iter()
        .map(|t| {
            (
                match t.values()[0] {
                    Value::Integer(i) => i,
                    _ => panic!(),
                },
                match &t.values()[1] {
                    Value::String(s) => s.clone(),
                    _ => panic!(),
                },
            )
        })
        .collect();
    // Within grp=1: a, a, b, c — two 'a' rows keep relative order (both val=1.0).
    assert_eq!(pairs[0], (1, "a".into()));
    assert_eq!(pairs[1], (1, "a".into()));
    assert_eq!(pairs[2], (1, "b".into()));
    assert_eq!(pairs[3], (1, "c".into()));
    assert_eq!(pairs[4].0, 2);
}

#[test]
fn sort_nulls_last_asc_first_desc() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sort_null.db");
    seed_sort_table(&path);
    let db = open_relational(&path);

    let out = run_sql(&db, "BRINGME val FROM items SORT BY val ASC;");
    let last = out.tuples.last().unwrap().values()[0].clone();
    assert_eq!(last, Value::Null); // NULLS LAST

    let finites_then_nan: Vec<_> = out
        .tuples
        .iter()
        .map(|t| t.values()[0].clone())
        .filter(|v| !matches!(v, Value::Null))
        .collect();
    // NaN is last among non-NULL via total_cmp
    assert!(matches!(finites_then_nan.last(), Some(Value::Float(f)) if f.is_nan()));

    let out = run_sql(&db, "BRINGME val FROM items SORT BY val DESC;");
    assert_eq!(out.tuples[0].values()[0], Value::Null); // NULLS FIRST
}

#[test]
fn distinct_keeps_first_occurrence() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("dist.db");
    seed_sort_table(&path);
    let db = open_relational(&path);

    let out = run_sql(&db, "BRINGME UNIQUE grp, nome, val FROM items;");
    // 6 inserted, one exact duplicate of (1,a,1.0) → 5
    assert_eq!(out.tuples.len(), 5);

    let out = run_sql(&db, "BRINGME UNIQUE nome FROM items;");
    let names: Vec<_> = out
        .tuples
        .iter()
        .map(|t| match &t.values()[0] {
            Value::String(s) => s.clone(),
            _ => panic!(),
        })
        .collect();
    // First occurrence order: c, a, b (from insert order of unique nomes)
    assert_eq!(names, ["c", "a", "b"]);
}

#[test]
fn distinct_float_nan_and_signed_zero() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("float_d.db");
    {
        let db = relational_db(&path);
        let mut cat = load_catalog(&db).unwrap();
        let tid = cat
            .create_table(&db, "f", vec![ColumnDef::new("x", ColumnType::Float, true)])
            .unwrap();
        let store = RelationStore::new(&db);
        for v in [
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Float(f64::NAN),
            Value::Float((-1.0_f64).sqrt()), // another NaN
            Value::Float(1.0),
            Value::Null,
            Value::Null,
        ] {
            store.insert_row(&cat, tid, vec![v]).unwrap();
        }
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME UNIQUE x FROM f;");
    // +0/-0 → 1, all NaN → 1, 1.0, NULL → 4 distinct
    assert_eq!(out.tuples.len(), 4);
}

#[test]
fn chained_filter_project_sort_distinct_offset_limit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("chain.db");
    seed_sort_table(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME UNIQUE nome FROM items WHERE grp = 1 SORT BY nome ASC OFFSET 0 LIMIT 2;",
    );
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(out.tuples[0].values(), &[Value::String("a".into())]);
    assert_eq!(out.tuples[1].values(), &[Value::String("b".into())]);
}

#[test]
fn sort_incompatible_types_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("bad_sort.db");
    seed_sort_table(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    // Hand-built Sort keys: mix string and integer across rows via a bogus
    // binary expression is hard; instead Sort comparing projected slots after
    // injecting a Filter that isn't needed — build Sort with two different
    // literal types by using a custom plan: SeqScan + Project of nome, then
    // Sort by a constant that we replace... Simpler: Sort keys as Column nome
    // vs evaluating Add of string — use Project that yields mixed types? Can't
    // with one column.
    //
    // Build Sort whose key expr is a Binary Add of string column + int literal
    // so eval fails (incompatible), not ensure_keys_comparable.
    let logical = plan(
        &analyze(&parse("BRINGME nome FROM items;").unwrap(), &cat).unwrap(),
        &cat,
    )
    .unwrap();
    let physical = lower(&logical).unwrap();
    let bad = PhysicalPlan::Sort {
        input: Box::new(physical),
        keys: vec![AnalyzedOrderBy {
            expr: AnalyzedExpr::Binary {
                left: Box::new(AnalyzedExpr::Column {
                    column: ResolvedColumnRef {
                        table_id: TableId(0),
                        column_id: ColumnId(1),
                        data_type: DataType::String,
                        nullable: false,
                        table_name: "items".into(),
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
            ascending: true,
        }],
        schema: vec![PhysicalField {
            name: "nome".into(),
            data_type: DataType::String,
        }],
    };
    let err = execute(&bad, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
}

#[test]
fn empty_sort_keys_error() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("empty_keys.db");
    seed_sort_table(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let logical = plan(
        &analyze(&parse("BRINGME nome FROM items;").unwrap(), &cat).unwrap(),
        &cat,
    )
    .unwrap();
    let physical = lower(&logical).unwrap();
    let bad = PhysicalPlan::Sort {
        input: Box::new(physical),
        keys: vec![],
        schema: vec![PhysicalField {
            name: "nome".into(),
            data_type: DataType::String,
        }],
    };
    let err = execute(&bad, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(err.to_string().contains("Sort"));
}

#[test]
fn join_without_on_still_errors() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("join.db");
    seed_sort_table(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let plan = PhysicalPlan::NestedLoopJoin {
        join_type: shrimp_sql::query::JoinType::Inner,
        left: Box::new(PhysicalPlan::SeqScan {
            table_id: TableId(0),
            table_name: "items".into(),
            alias: None,
            schema: vec![],
        }),
        right: Box::new(PhysicalPlan::SeqScan {
            table_id: TableId(0),
            table_name: "items".into(),
            alias: None,
            schema: vec![],
        }),
        on: None,
        schema: vec![],
    };
    let err = execute(&plan, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(
        err.to_string().contains("NestedLoopJoin") || err.to_string().contains("ON condition"),
        "{err}"
    );
}

#[test]
fn distinct_partial_difference() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("partial.db");
    seed_sort_table(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME UNIQUE grp FROM items;");
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(1)]);
    assert_eq!(out.tuples[1].values(), &[Value::Integer(2)]);
}
