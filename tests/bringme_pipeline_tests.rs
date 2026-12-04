//! Etapa 5g: `run_bringme` end-to-end integration.

use shrimp_sql::Error;
use shrimp_sql::query::run_bringme;
use shrimp_sql::query::semantic::DataType;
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

fn seed_demo(path: &std::path::Path) {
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
                ColumnDef::new("salario", ColumnType::Integer, true),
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
    let store = RelationStore::new(&db);
    for row in [
        vec![
            Value::Integer(1),
            Value::String("Ana".into()),
            Value::Integer(10),
            Value::Integer(100),
        ],
        vec![
            Value::Integer(2),
            Value::String("Bia".into()),
            Value::Integer(20),
            Value::Integer(200),
        ],
        vec![
            Value::Integer(3),
            Value::String("Cia".into()),
            Value::Null,
            Value::Integer(50),
        ],
        vec![
            Value::Integer(4),
            Value::String("Dia".into()),
            Value::Integer(10),
            Value::Integer(150),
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
    db.flush().unwrap();
    db.close().unwrap();
}

fn bringme(db: &PagedDatabase, sql: &str) -> shrimp_sql::query::ExecuteOutput {
    let cat = load_catalog(db).unwrap();
    run_bringme(sql, db, &cat).unwrap()
}

#[test]
fn simple_bringme_with_where() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("where.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let out = bringme(&db, "BRINGME nome FROM emps WHERE id = 2;");
    assert_eq!(out.columns.len(), 1);
    assert_eq!(out.columns[0].name, "nome");
    assert_eq!(out.columns[0].data_type, DataType::String);
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(out.tuples[0].values(), &[Value::String("Bia".into())]);
}

#[test]
fn expression_projection() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("expr.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let out = bringme(&db, "BRINGME id + 1 AS next_id FROM emps WHERE id = 1;");
    assert_eq!(out.columns[0].name, "next_id");
    assert_eq!(out.columns[0].data_type, DataType::Integer);
    assert_eq!(out.tuples[0].values(), &[Value::Integer(2)]);
}

#[test]
fn order_by_limit_offset() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sort.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let out = bringme(
        &db,
        "BRINGME nome FROM emps SORT BY nome ASC OFFSET 1 LIMIT 2;",
    );
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(out.tuples[0].values(), &[Value::String("Bia".into())]);
    assert_eq!(out.tuples[1].values(), &[Value::String("Cia".into())]);
}

#[test]
fn unique_distinct() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("uniq.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let out = bringme(&db, "BRINGME UNIQUE dept_id FROM emps;");
    // 10, 20, NULL (order of first occurrence)
    assert_eq!(out.tuples.len(), 3);
}

#[test]
fn count_group_by_having() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("agg.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let out = bringme(
        &db,
        "BRINGME dept_id, COUNT(*) AS n
FROM emps
GROUP BY dept_id
HAVING COUNT(*) > 1
SORT BY dept_id;",
    );
    assert_eq!(out.columns.len(), 2);
    assert_eq!(out.columns[0].name, "dept_id");
    assert_eq!(out.columns[1].name, "n");
    // dept 10 has Ana + Dia
    assert_eq!(out.tuples.len(), 1);
    assert_eq!(
        out.tuples[0].values(),
        &[Value::Integer(10), Value::Integer(2)]
    );
}

#[test]
fn inner_cross_left_right_joins() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("joins.db");
    seed_demo(&path);
    let db = open_relational(&path);

    let inner = bringme(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
GLUE WITH depts ON emps.dept_id = depts.id;",
    );
    assert_eq!(inner.tuples.len(), 3); // Ana, Bia, Dia

    let cross = bringme(
        &db,
        "BRINGME emps.id, depts.id FROM emps CROSS GLUE WITH depts;",
    );
    assert_eq!(cross.tuples.len(), 4 * 3);

    let left = bringme(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
LEFT GLUE WITH depts ON emps.dept_id = depts.id;",
    );
    assert_eq!(left.tuples.len(), 4);
    assert!(
        left.tuples
            .iter()
            .any(|t| t.values() == [Value::String("Cia".into()), Value::Null])
    );

    let right = bringme(
        &db,
        "BRINGME emps.nome, depts.nome
FROM emps
RIGHT GLUE WITH depts ON emps.dept_id = depts.id;",
    );
    assert!(
        right
            .tuples
            .iter()
            .any(|t| t.values() == [Value::Null, Value::String("Legal".into())])
    );
}

#[test]
fn join_with_filter_and_projection() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("join_f.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let out = bringme(
        &db,
        "BRINGME emps.nome AS emp, depts.nome AS dept
FROM emps
GLUE WITH depts ON emps.dept_id = depts.id
WHERE depts.nome = 'Eng'
SORT BY emps.nome;",
    );
    assert_eq!(out.columns[0].name, "emp");
    assert_eq!(out.columns[1].name, "dept");
    assert_eq!(out.tuples.len(), 2);
    assert_eq!(
        out.tuples[0].values(),
        &[Value::String("Ana".into()), Value::String("Eng".into())]
    );
    assert_eq!(
        out.tuples[1].values(),
        &[Value::String("Dia".into()), Value::String("Eng".into())]
    );
}

#[test]
fn works_after_close_and_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reopen.db");
    seed_demo(&path);
    // seed_demo already closed; reopen twice more
    {
        let db = open_relational(&path);
        let cat = load_catalog(&db).unwrap();
        let out = run_bringme("BRINGME COUNT(*) FROM emps;", &db, &cat).unwrap();
        assert_eq!(out.tuples[0].values(), &[Value::Integer(4)]);
        db.close().unwrap();
    }
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let out = run_bringme("BRINGME nome FROM emps WHERE id = 1;", &db, &cat).unwrap();
    assert_eq!(out.tuples[0].values(), &[Value::String("Ana".into())]);
    assert_eq!(out.columns[0].name, "nome");
}

#[test]
fn error_lex_parse_semantic_plan_execute() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("errs.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let err = run_bringme("BRINGME @ FROM emps;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Lex { .. }), "{err}");

    let err = run_bringme("BRINGME FROM;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Parse { .. }), "{err}");

    let err = run_bringme("BRINGME id FROM missing;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }), "{err}");

    let err = run_bringme("BRINGME no_col FROM emps;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }), "{err}");

    // run_bringme rejects non-BRINGME (use run_sql for ADD INTO / HATCH TABLE)
    let err = run_bringme("ADD INTO emps (id) VALUES (9);", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");

    // Runtime execute: division by zero
    let err = run_bringme("BRINGME id / 0 FROM emps;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");

    // Plan errors: valid analyze + inconsistent limit surviving to lower is
    // unreachable via the parser (LIMIT is non-negative). Cover `Error::Plan`
    // via the same public stages `run_bringme` uses.
    use shrimp_sql::query::{analyze, lower, parse, plan};
    let analyzed = analyze(&parse("BRINGME id FROM emps;").unwrap(), &cat).unwrap();
    let mut logical = plan(&analyzed, &cat).unwrap();
    // Force a negative Limit node the parser would never emit.
    logical = shrimp_sql::query::LogicalPlan::Limit {
        input: Box::new(logical),
        count: -1,
        schema: vec![],
    };
    let err = lower(&logical).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }), "{err}");
}

#[test]
fn unknown_table_and_column() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("unknown.db");
    seed_demo(&path);
    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let err = run_bringme("BRINGME * FROM peixes;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }));
    assert!(
        err.to_string().contains("unknown table") || err.to_string().contains("peixes"),
        "{err}"
    );

    let err = run_bringme("BRINGME missing FROM emps;", &db, &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }));
    assert!(
        err.to_string().contains("unknown column") || err.to_string().contains("missing"),
        "{err}"
    );
}
