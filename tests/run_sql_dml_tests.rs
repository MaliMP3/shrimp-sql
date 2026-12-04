use shrimp_sql::PagedDatabase;
use shrimp_sql::query::{RunOutput, run_sql};
use shrimp_sql::relational::{Value, load_catalog};
use shrimp_sql::shell::default_shell_db_config;
use tempfile::tempdir;

fn setup() -> (
    tempfile::TempDir,
    PagedDatabase,
    shrimp_sql::relational::PersistentCatalog,
) {
    let dir = tempdir().unwrap();
    let path = dir.path().join("dml.db");
    let db = PagedDatabase::create_with_config(&path, default_shell_db_config()).unwrap();
    let mut cat = load_catalog(&db).unwrap();
    run_sql(
        "HATCH TABLE camaroes (
           id INTEGER NOT NULL,
           nome STRING NOT NULL,
           tamanho FLOAT NULL
         );",
        &db,
        &mut cat,
    )
    .unwrap();
    run_sql(
        "ADD INTO camaroes (id, nome, tamanho) VALUES
           (1, 'Ana', 10.5),
           (2, 'Bia', 8.0),
           (3, 'Cia', NULL);",
        &db,
        &mut cat,
    )
    .unwrap();
    (dir, db, cat)
}

#[test]
fn update_where_and_fish_out() {
    let (_dir, db, mut cat) = setup();

    let out = run_sql(
        "UPDATE camaroes SET tamanho = 11.0 WHERE id = 1;",
        &db,
        &mut cat,
    )
    .unwrap();
    match out {
        RunOutput::Mutate { message } => assert!(message.contains("1")),
        other => panic!("{other:?}"),
    }

    let out = run_sql("BRINGME tamanho FROM camaroes WHERE id = 1;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Query(q) => {
            assert_eq!(q.tuples[0].values(), &[Value::Float(11.0)]);
        }
        other => panic!("{other:?}"),
    }

    let out = run_sql("FISH OUT camaroes WHERE id = 2;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Mutate { message } => assert!(message.contains("1")),
        other => panic!("{other:?}"),
    }

    let out = run_sql("BRINGME COUNT(*) FROM camaroes;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Query(q) => assert_eq!(q.tuples[0].values(), &[Value::Integer(2)]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn update_expression_and_sink_table() {
    let (_dir, db, mut cat) = setup();

    run_sql(
        "UPDATE camaroes SET tamanho = tamanho + 1.0 WHERE nome = 'Bia';",
        &db,
        &mut cat,
    )
    .unwrap();
    let out = run_sql("BRINGME tamanho FROM camaroes WHERE id = 2;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Query(q) => assert_eq!(q.tuples[0].values(), &[Value::Float(9.0)]),
        other => panic!("{other:?}"),
    }

    run_sql("HATCH TABLE tmp (id INTEGER NOT NULL);", &db, &mut cat).unwrap();
    run_sql("ADD INTO tmp (id) VALUES (1);", &db, &mut cat).unwrap();
    let out = run_sql("SINK TABLE tmp;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Mutate { message } => assert!(message.contains("tmp")),
        other => panic!("{other:?}"),
    }

    let err = run_sql("BRINGME * FROM tmp;", &db, &mut cat).unwrap_err();
    assert!(format!("{err}").contains("unknown table") || format!("{err:?}").contains("tmp"));
}

#[test]
fn fish_out_all_and_persist() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("persist.db");
    {
        let db = PagedDatabase::create_with_config(&path, default_shell_db_config()).unwrap();
        let mut cat = load_catalog(&db).unwrap();
        run_sql(
            "HATCH TABLE t (id INTEGER NOT NULL, nome STRING NOT NULL);",
            &db,
            &mut cat,
        )
        .unwrap();
        run_sql(
            "ADD INTO t (id, nome) VALUES (1, 'a'), (2, 'b');",
            &db,
            &mut cat,
        )
        .unwrap();
        run_sql("FISH OUT t;", &db, &mut cat).unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open_with_config(&path, default_shell_db_config()).unwrap();
    let mut cat = load_catalog(&db).unwrap();
    let out = run_sql("BRINGME COUNT(*) FROM t;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Query(q) => assert_eq!(q.tuples[0].values(), &[Value::Integer(0)]),
        other => panic!("{other:?}"),
    }
}
