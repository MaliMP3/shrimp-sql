//! Etapa 5e: HashAggregate, GROUP BY, HAVING, COUNT.

use shrimp_sql::Error;
use shrimp_sql::query::physical::PhysicalPlan;
use shrimp_sql::query::planner::AggregateOutput;
use shrimp_sql::query::semantic::{
    AnalyzedExpr, AnalyzedFunctionArg, AnalyzedSelectItem, ColumnId, DataType, ResolvedColumnRef,
    TableId,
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

fn seed_sales(path: &std::path::Path) {
    let db = relational_db(path);
    let mut cat = load_catalog(&db).unwrap();
    let tid = cat
        .create_table(
            &db,
            "sales",
            vec![
                ColumnDef::new("regiao", ColumnType::String, false),
                ColumnDef::new("produto", ColumnType::String, false),
                ColumnDef::new("qtd", ColumnType::Integer, true),
                ColumnDef::new("preco", ColumnType::Float, true),
            ],
        )
        .unwrap();
    let store = RelationStore::new(&db);
    let rows = [
        ("sul", "a", Some(1), Some(1.0)),
        ("sul", "a", Some(2), Some(-0.0)),
        ("sul", "b", None, Some(f64::NAN)),
        ("norte", "a", Some(3), Some(0.0)),
        ("norte", "a", Some(4), Some(2.0)),
    ];
    for (r, p, q, pr) in rows {
        store
            .insert_row(
                &cat,
                tid,
                vec![
                    Value::String(r.into()),
                    Value::String(p.into()),
                    match q {
                        Some(i) => Value::Integer(i),
                        None => Value::Null,
                    },
                    match pr {
                        Some(f) if f.is_nan() => Value::Float(f64::NAN),
                        Some(f) => Value::Float(f),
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
fn count_star_global() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cstar.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME COUNT(*) FROM sales;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(5)]);
}

#[test]
fn count_expr_skips_null() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cexpr.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME COUNT(qtd) FROM sales;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(4)]); // one NULL qtd
}

#[test]
fn group_by_multiple_keys() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("gmulti.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let out = run_sql(
        &db,
        "BRINGME regiao, produto, COUNT(*) FROM sales GROUP BY regiao, produto;",
    );
    assert_eq!(out.tuples.len(), 3);
    // first-seen: (sul,a), (sul,b), (norte,a)
    assert_eq!(
        out.tuples[0].values(),
        &[
            Value::String("sul".into()),
            Value::String("a".into()),
            Value::Integer(2)
        ]
    );
    assert_eq!(
        out.tuples[1].values(),
        &[
            Value::String("sul".into()),
            Value::String("b".into()),
            Value::Integer(1)
        ]
    );
    assert_eq!(
        out.tuples[2].values(),
        &[
            Value::String("norte".into()),
            Value::String("a".into()),
            Value::Integer(2)
        ]
    );
}

#[test]
fn empty_input_global_vs_grouped() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("empty.db");
    {
        let db = relational_db(&path);
        let mut cat = load_catalog(&db).unwrap();
        cat.create_table(
            &db,
            "t",
            vec![
                ColumnDef::new("g", ColumnType::Integer, false),
                ColumnDef::new("x", ColumnType::Integer, true),
            ],
        )
        .unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = open_relational(&path);

    let out = run_sql(&db, "BRINGME COUNT(*) FROM t;");
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(0)]);

    let out = run_sql(&db, "BRINGME COUNT(x) FROM t;");
    assert_eq!(out.tuples[0].values(), &[Value::Integer(0)]);

    let out = run_sql(&db, "BRINGME g, COUNT(*) FROM t GROUP BY g;");
    assert!(out.tuples.is_empty());
}

#[test]
fn having_true_false_null() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("having.db");
    seed_sales(&path);
    let db = open_relational(&path);

    let out = run_sql(
        &db,
        "BRINGME regiao, COUNT(*) FROM sales GROUP BY regiao HAVING COUNT(*) > 2;",
    );
    // sul has 3, norte has 2 → only sul
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values()[0], Value::String("sul".into()));
    assert_eq!(out.tuples[0].values()[1], Value::Integer(3));

    let out = run_sql(
        &db,
        "BRINGME regiao, COUNT(*) FROM sales GROUP BY regiao HAVING COUNT(*) > 10;",
    );
    assert!(out.tuples.is_empty());

    // HAVING with NULL comparison → unknown → drop
    let out = run_sql(
        &db,
        "BRINGME regiao, COUNT(*) FROM sales GROUP BY regiao HAVING COUNT(*) = NULL;",
    );
    assert!(out.tuples.is_empty());
}

#[test]
fn chained_with_filter_sort_limit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("chain.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let out = run_sql(
        &db,
        "BRINGME regiao, COUNT(*)
FROM sales
WHERE qtd > 0
GROUP BY regiao
HAVING COUNT(*) >= 2
SORT BY regiao ASC
LIMIT 10;",
    );
    // sul: qtd 1,2 (b has NULL filtered) → 2; norte: 3,4 → 2. Both pass HAVING.
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(out.tuples[0].values()[0], Value::String("norte".into()));
    assert_eq!(out.tuples[1].values()[0], Value::String("sul".into()));
}

#[test]
fn group_by_float_nan_and_signed_zero() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("gfloat.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME preco, COUNT(*) FROM sales GROUP BY preco;");
    // +0 and -0 collapse; NaN collapses; 1.0; 2.0 → 4 groups
    assert_eq!(out.tuples.len(), 4);
}

#[test]
fn aggregate_binding_missing_errors() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("badbind.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    // Project COUNT without going through HashAggregate
    let logical = plan(
        &analyze(&parse("BRINGME regiao FROM sales;").unwrap(), &cat).unwrap(),
        &cat,
    )
    .unwrap();
    let physical = lower(&logical).unwrap();
    let bad = PhysicalPlan::Project {
        input: Box::new(physical),
        items: vec![AnalyzedSelectItem {
            expr: AnalyzedExpr::Function {
                name: "count".into(),
                args: vec![AnalyzedFunctionArg::Star],
                data_type: DataType::Integer,
                span: span(),
            },
            output_name: "c".into(),
            alias: None,
        }],
        schema: vec![PhysicalField {
            name: "c".into(),
            data_type: DataType::Integer,
        }],
    };
    let err = execute(&bad, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
    assert!(err.to_string().contains("aggregate") || err.to_string().contains("count"));
}

#[test]
fn unsupported_aggregate_function() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("badagg.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let scan = PhysicalPlan::SeqScan {
        table_id: TableId(0),
        table_name: "sales".into(),
        alias: None,
        schema: vec![],
    };
    let bad = PhysicalPlan::HashAggregate {
        input: Box::new(scan),
        group_by: vec![],
        aggregates: vec![AggregateOutput {
            expr: AnalyzedExpr::Function {
                name: "sum".into(),
                args: vec![AnalyzedFunctionArg::Expression(AnalyzedExpr::Column {
                    column: ResolvedColumnRef {
                        table_id: TableId(0),
                        column_id: ColumnId(2),
                        data_type: DataType::Integer,
                        nullable: true,
                        table_name: "sales".into(),
                        column_name: "qtd".into(),
                    },
                    span: span(),
                })],
                data_type: DataType::Integer,
                span: span(),
            },
            output_name: "s".into(),
        }],
        schema: vec![PhysicalField {
            name: "s".into(),
            data_type: DataType::Integer,
        }],
    };
    let err = execute(&bad, &ExecutionContext::new(&db, &cat)).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
    assert!(err.to_string().contains("sum") || err.to_string().contains("unsupported"));
}

#[test]
fn count_star_and_count_expr_together() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("both.db");
    seed_sales(&path);
    let db = open_relational(&path);
    let out = run_sql(&db, "BRINGME COUNT(*), COUNT(qtd) FROM sales;");
    assert_eq!(
        out.tuples[0].values(),
        &[Value::Integer(5), Value::Integer(4)]
    );
}
