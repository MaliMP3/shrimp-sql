//! Etapa 6a: interactive shell (non-TTY, scripted I/O).

use std::io::Cursor;
use std::path::PathBuf;

use shrimp_sql::query::semantic::DataType;
use shrimp_sql::relational::{ColumnDef, ColumnType, RelationStore, Value, load_catalog};
use shrimp_sql::shell::{
    Shell, ShellEvent, default_shell_db_config, format_value, help_text, parse_shell_args,
    render_table, run_repl,
};
use shrimp_sql::{Error, PagedDatabase};
use tempfile::tempdir;

fn seed_emps(path: &std::path::Path) {
    let db = PagedDatabase::create_with_config(path, default_shell_db_config()).unwrap();
    let mut cat = load_catalog(&db).unwrap();
    let tid = cat
        .create_table(
            &db,
            "emps",
            vec![
                ColumnDef::new("id", ColumnType::Integer, false),
                ColumnDef::new("nome", ColumnType::String, false),
            ],
        )
        .unwrap();
    let store = RelationStore::new(&db);
    store
        .insert_row(
            &cat,
            tid,
            vec![Value::Integer(1), Value::String("Ana".into())],
        )
        .unwrap();
    store
        .insert_row(
            &cat,
            tid,
            vec![Value::Integer(2), Value::String("Bia".into())],
        )
        .unwrap();
    db.flush().unwrap();
    db.close().unwrap();
}

fn feed(shell: &mut Shell, lines: &[&str]) -> String {
    let mut out = Vec::new();
    for line in lines {
        let _ = shell.feed_line(line, &mut out).unwrap();
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn init_and_exit() {
    let mut shell = Shell::new();
    let mut out = Vec::new();
    assert!(!shell.has_database());
    let ev = shell.feed_line("EXIT", &mut out).unwrap();
    assert_eq!(ev, ShellEvent::Exit);

    let mut shell = Shell::new();
    let ev = shell.feed_line("QUIT", &mut out).unwrap();
    assert_eq!(ev, ShellEvent::Exit);
}

#[test]
fn open_database() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("open.db");
    let mut shell = Shell::new();
    let mut out = Vec::new();
    shell.connect(&path, &mut out).unwrap();
    assert!(shell.has_database());
    assert_eq!(shell.database_path(), Some(path.as_path()));
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("opened"));
    assert!(text.contains("no relational tables") || text.contains("TABLES"));
    assert!(path.exists());
}

#[test]
fn tables_command_lists_seeded_table() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("tables.db");
    seed_emps(&path);
    let mut shell = Shell::new();
    let text = feed(
        &mut shell,
        &[&format!("CONNECT {}", path.display()), "TABLES"],
    );
    assert!(text.contains("emps"));
    assert!(text.contains("table_id"));
}

#[test]
fn switch_database() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.db");
    let b = dir.path().join("b.db");
    let mut shell = Shell::new();
    let text = feed(
        &mut shell,
        &[
            &format!("CONNECT {}", a.display()),
            &format!("CONNECT {}", b.display()),
        ],
    );
    assert!(text.contains("closed"));
    assert!(text.matches("opened").count() >= 2);
    assert_eq!(shell.database_path(), Some(b.as_path()));
}

#[test]
fn valid_query() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("q.db");
    seed_emps(&path);
    let mut shell = Shell::new();
    let text = feed(
        &mut shell,
        &[
            &format!("CONNECT {}", path.display()),
            "BRINGME nome FROM emps WHERE id = 1;",
        ],
    );
    assert!(text.contains("nome:String"));
    assert!(text.contains("Ana"));
    assert!(text.contains("1 row") || text.contains("(1 row"));
}

#[test]
fn invalid_query() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("bad.db");
    seed_emps(&path);
    let mut shell = Shell::new();
    let text = feed(
        &mut shell,
        &[
            &format!("CONNECT {}", path.display()),
            "BRINGME missing FROM emps;",
        ],
    );
    assert!(text.contains("error:"));
    assert!(
        text.contains("unknown column")
            || text.contains("missing")
            || text.contains("Semantic")
            || text.to_lowercase().contains("column")
    );
}

#[test]
fn unknown_table_hints_kv_vs_catalog() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("kv_only.db");
    // KV file with no relational tables (like README ocean.db from paged put).
    {
        let db = PagedDatabase::create_with_config(&path, default_shell_db_config()).unwrap();
        db.put(b"camaroes:sete-barbas", b"camarao").unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let mut shell = Shell::new();
    let text = feed(
        &mut shell,
        &[
            &format!("CONNECT {}", path.display()),
            "BRINGME * FROM camaroes;",
        ],
    );
    assert!(text.contains("unknown table"));
    assert!(text.contains("hint:") || text.contains("paged put"));
}

#[test]
fn multiline_query() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("multi.db");
    seed_emps(&path);
    let mut shell = Shell::new();
    let mut out = Vec::new();
    shell
        .feed_line(&format!("CONNECT {}", path.display()), &mut out)
        .unwrap();
    shell.feed_line("BRINGME nome", &mut out).unwrap();
    assert!(shell.has_pending_sql());
    shell.feed_line("FROM emps", &mut out).unwrap();
    shell.feed_line("WHERE id = 2;", &mut out).unwrap();
    assert!(!shell.has_pending_sql());
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("Bia"));
}

#[test]
fn result_formatting() {
    use shrimp_sql::query::execute::{ExecuteOutput, Tuple, TupleSchema};
    use shrimp_sql::query::physical::PhysicalField;
    use std::time::Duration;

    let out = ExecuteOutput {
        columns: vec![PhysicalField {
            name: "id".into(),
            data_type: DataType::Integer,
        }],
        schema: TupleSchema::new(vec![], 1).unwrap(),
        tuples: vec![Tuple::new(vec![Value::Integer(7)])],
    };
    let text = render_table(&out, Duration::from_micros(42));
    assert!(text.contains("id:Integer"));
    assert!(text.contains('7'));
    assert!(text.contains("1 row"));
    assert!(text.contains("µs") || text.contains("ms"));
    assert_eq!(format_value(&Value::Null), "NULL");
    assert_eq!(format_value(&Value::Boolean(true)), "TRUE");
}

#[test]
fn invalid_path() {
    let mut shell = Shell::new();
    let mut out = Vec::new();
    // Parent directory does not exist.
    let path = PathBuf::from("/this/path/definitely/does/not/exist/shell6a.db");
    shell.connect(&path, &mut out).unwrap();
    assert!(!shell.has_database());
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("error:"));
}

#[test]
fn query_without_database() {
    let mut shell = Shell::new();
    let text = feed(&mut shell, &["BRINGME * FROM emps;"]);
    assert!(text.contains("no database open"));
}

#[test]
fn help_lists_commands() {
    let mut shell = Shell::new();
    let text = feed(&mut shell, &["HELP"]);
    assert!(text.contains("CONNECT"));
    assert!(text.contains("BRINGME"));
    assert!(help_text().contains("EXIT"));
}

#[test]
fn clear_emits_ansi() {
    let mut shell = Shell::new();
    let text = feed(&mut shell, &["CLEAR"]);
    assert!(text.contains("\u{001b}[2J"));
}

#[test]
fn run_repl_script_exit() {
    let input = Cursor::new("HELP\nEXIT\n");
    let mut output = Vec::new();
    run_repl(input, &mut output, None).unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("ShrimpSQL shell"));
    assert!(text.contains("bye"));
}

#[test]
fn run_repl_with_initial_path() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("init.db");
    seed_emps(&path);
    let input = Cursor::new("BRINGME id FROM emps WHERE id = 1;\nEXIT\n");
    let mut output = Vec::new();
    run_repl(input, &mut output, Some(path.clone())).unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("opened"));
    assert!(text.contains('1'));
    assert!(text.contains("bye"));
}

#[test]
fn parse_shell_args_path_and_reject_extra() {
    let mut it = vec!["./x.db".into()].into_iter();
    let path = parse_shell_args(&mut it).unwrap();
    assert_eq!(path, Some(PathBuf::from("./x.db")));

    let mut it = vec!["./x.db".into(), "extra".into()].into_iter();
    let err = parse_shell_args(&mut it).unwrap_err();
    assert!(matches!(err, Error::Usage(_)));

    let mut it = Vec::<String>::new().into_iter();
    assert_eq!(parse_shell_args(&mut it).unwrap(), None);
}

#[test]
fn connect_not_confused_with_glue_with() {
    let mut shell = Shell::new();
    let text = feed(&mut shell, &["GLUE WITH t ON a = b;"]);
    // Treated as SQL, not as open-db.
    assert!(text.contains("no database open"));
}

#[test]
fn hatch_add_bringme_in_shell() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("play.db");
    let mut shell = Shell::new();
    let text = feed(
        &mut shell,
        &[
            &format!("CONNECT {}", path.display()),
            "HATCH TABLE camaroes (id INTEGER NOT NULL, nome STRING NOT NULL);",
            "ADD INTO camaroes (id, nome) VALUES (1, 'Ana'), (2, 'Bia');",
            "BRINGME nome FROM camaroes WHERE id = 2;",
            "TABLES",
        ],
    );
    assert!(text.contains("hatched") || text.contains("ok:"));
    assert!(text.contains("added") || text.contains("ok:"));
    assert!(text.contains("Bia"));
    assert!(text.contains("camaroes"));
}
