//! HATCH TABLE + ADD INTO via `run_sql` (shell playbook path).

use shrimp_sql::PagedDatabase;
use shrimp_sql::query::{RunOutput, run_sql};
use shrimp_sql::relational::{Value, load_catalog};
use shrimp_sql::shell::default_shell_db_config;
use tempfile::tempdir;

#[test]
fn hatch_add_bringme_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("demo.db");
    let db = PagedDatabase::create_with_config(&path, default_shell_db_config()).unwrap();
    let mut cat = load_catalog(&db).unwrap();

    let out = run_sql(
        "HATCH TABLE camaroes (
           id INTEGER NOT NULL,
           nome STRING NOT NULL,
           tamanho FLOAT NULL
         );",
        &db,
        &mut cat,
    )
    .unwrap();
    assert!(matches!(out, RunOutput::Mutate { .. }));

    let out = run_sql(
        "ADD INTO camaroes (id, nome, tamanho) VALUES
           (1, 'Ana', 10.5),
           (2, 'Bia', NULL);",
        &db,
        &mut cat,
    )
    .unwrap();
    match out {
        RunOutput::Mutate { message } => assert!(message.contains("2")),
        other => panic!("{other:?}"),
    }

    let out = run_sql("BRINGME nome FROM camaroes WHERE id = 1;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Query(q) => {
            assert_eq!(q.tuples.len(), 1);
            assert_eq!(q.tuples[0].values(), &[Value::String("Ana".into())]);
        }
        other => panic!("{other:?}"),
    }

    db.flush().unwrap();
    db.close().unwrap();

    let db = PagedDatabase::open_with_config(&path, default_shell_db_config()).unwrap();
    let mut cat = load_catalog(&db).unwrap();
    let out = run_sql("BRINGME COUNT(*) FROM camaroes;", &db, &mut cat).unwrap();
    match out {
        RunOutput::Query(q) => assert_eq!(q.tuples[0].values(), &[Value::Integer(2)]),
        other => panic!("{other:?}"),
    }
}
