//! Etapa 4f: PersistentCatalog + analyze/plan over a real on-disk PagedDatabase.
//!
//! These tests create schemas, reopen the file, reload the catalog, then run
//! semantic analysis and logical planning. They do not execute queries or read
//! row payloads during analyze/plan.

use shrimp_sql::query::semantic::{AnalyzedExpr, AnalyzedStatement, Catalog, DataType};
use shrimp_sql::query::{LogicalPlan, analyze, demo_catalog, parse, plan};
use shrimp_sql::relational::{ColumnDef, ColumnType, RelationStore, TableId, Value, load_catalog};
use shrimp_sql::{BTreeConfig, Durability, Error, PagedDatabase, PagedDatabaseConfig};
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

fn seed_demo_tables(path: &std::path::Path) {
    let db = relational_db(path);
    let mut cat = load_catalog(&db).unwrap();
    cat.create_table(
        &db,
        "Camaroes",
        vec![
            ColumnDef::new("id", ColumnType::Integer, false),
            ColumnDef::new("Nome", ColumnType::String, false),
            ColumnDef::new("especie", ColumnType::String, true),
            ColumnDef::new("tamanho", ColumnType::Float, true),
            ColumnDef::new("habitat_id", ColumnType::Integer, true),
        ],
    )
    .unwrap();
    cat.create_table(
        &db,
        "habitats",
        vec![
            ColumnDef::new("id", ColumnType::Integer, false),
            ColumnDef::new("tipo", ColumnType::String, false),
        ],
    )
    .unwrap();

    // Row data must not be required by analyze/plan; insert one anyway to prove
    // the pipeline ignores RelationStore payloads.
    let camaroes = TableId(cat.resolve_table("camaroes").unwrap().0);
    let store = RelationStore::new(&db);
    store
        .insert_row(
            &cat,
            camaroes,
            vec![
                Value::Integer(1),
                Value::String("Ana".into()),
                Value::String("pistola".into()),
                Value::Float(12.5),
                Value::Integer(10),
            ],
        )
        .unwrap();

    db.flush().unwrap();
    db.close().unwrap();
}

#[test]
fn analyze_after_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("analyze.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let analyzed = analyze(
        &parse("BRINGME nome, tamanho FROM camaroes WHERE tamanho > 5;").unwrap(),
        &cat,
    )
    .unwrap();
    match analyzed {
        AnalyzedStatement::Select(sel) => {
            assert_eq!(sel.from.table_id.0, 0);
            assert_eq!(sel.projection.len(), 2);
            match &sel.projection[0].expr {
                AnalyzedExpr::Column { column, .. } => {
                    assert_eq!(column.column_name, "nome");
                    assert_eq!(column.data_type, DataType::String);
                }
                other => panic!("{other:?}"),
            }
            match &sel.projection[1].expr {
                AnalyzedExpr::Column { column, .. } => {
                    assert_eq!(column.data_type, DataType::Float);
                    assert!(column.nullable);
                }
                other => panic!("{other:?}"),
            }
            assert!(sel.selection.is_some());
        }
    }
}

#[test]
fn plan_after_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("plan.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let analyzed = analyze(
        &parse("BRINGME nome, tamanho FROM camaroes WHERE tamanho > 5;").unwrap(),
        &cat,
    )
    .unwrap();
    let logical = plan(&analyzed, &cat).unwrap();
    assert_eq!(logical.shape(), "Scan/Filter/Project");
    let names: Vec<_> = logical.schema().iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["nome", "tamanho"]);
    assert_eq!(logical.schema()[0].data_type, DataType::String);
    assert_eq!(logical.schema()[1].data_type, DataType::Float);

    match logical {
        LogicalPlan::Project { input, .. } => match *input {
            LogicalPlan::Filter { input, .. } => match *input {
                LogicalPlan::Scan { table_id, .. } => assert_eq!(table_id.0, 0),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn star_expansion_uses_persisted_schema() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("star.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let analyzed = analyze(&parse("BRINGME * FROM habitats;").unwrap(), &cat).unwrap();
    match analyzed {
        AnalyzedStatement::Select(sel) => {
            assert_eq!(sel.projection.len(), 2);
            assert_eq!(sel.projection[0].output_name, "id");
            assert_eq!(sel.projection[1].output_name, "tipo");
        }
    }

    let logical = plan(
        &analyze(&parse("BRINGME * FROM habitats;").unwrap(), &cat).unwrap(),
        &cat,
    )
    .unwrap();
    let names: Vec<_> = logical.schema().iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["id", "tipo"]);
}

#[test]
fn aliases_and_column_resolution() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("alias.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let analyzed = analyze(
        &parse("BRINGME c.nome AS n FROM camaroes AS c WHERE c.tamanho > 1;").unwrap(),
        &cat,
    )
    .unwrap();

    match analyzed {
        AnalyzedStatement::Select(sel) => {
            assert_eq!(sel.from.alias.as_ref().map(|a| a.text.as_str()), Some("c"));
            assert_eq!(sel.projection[0].output_name, "n");
            match &sel.projection[0].expr {
                AnalyzedExpr::Column { column, .. } => {
                    assert_eq!(column.column_name, "nome");
                    assert_eq!(column.table_id.0, 0);
                }
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn persisted_column_types_flow_into_plan_schema() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("types.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let logical = plan(
        &analyze(
            &parse("BRINGME id, nome, tamanho FROM camaroes;").unwrap(),
            &cat,
        )
        .unwrap(),
        &cat,
    )
    .unwrap();
    assert_eq!(logical.schema()[0].data_type, DataType::Integer);
    assert_eq!(logical.schema()[1].data_type, DataType::String);
    assert_eq!(logical.schema()[2].data_type, DataType::Float);

    // Nullability is carried in analyzed column refs (LogicalField is name+type).
    let analyzed = analyze(&parse("BRINGME id, tamanho FROM camaroes;").unwrap(), &cat).unwrap();
    match analyzed {
        AnalyzedStatement::Select(sel) => {
            match &sel.projection[0].expr {
                AnalyzedExpr::Column { column, .. } => assert!(!column.nullable),
                other => panic!("{other:?}"),
            }
            match &sel.projection[1].expr {
                AnalyzedExpr::Column { column, .. } => assert!(column.nullable),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn join_between_persisted_tables() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("join.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();
    let sql = "BRINGME camaroes.nome, habitats.tipo
FROM camaroes
GLUE WITH habitats
  ON camaroes.habitat_id = habitats.id;";
    let analyzed = analyze(&parse(sql).unwrap(), &cat).unwrap();
    match &analyzed {
        AnalyzedStatement::Select(sel) => {
            assert_eq!(sel.joins.len(), 1);
            assert_eq!(sel.joins[0].table.table_id.0, 1);
        }
    }
    let logical = plan(&analyzed, &cat).unwrap();
    assert!(logical.shape().contains("Join"), "{}", logical.shape());
    let names: Vec<_> = logical.schema().iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["nome", "tipo"]);
}

#[test]
fn unknown_table_and_column_after_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("missing.db");
    seed_demo_tables(&path);

    let db = open_relational(&path);
    let cat = load_catalog(&db).unwrap();

    let err = analyze(&parse("BRINGME id FROM peixes;").unwrap(), &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }));
    assert!(
        err.to_string().contains("unknown table") || err.to_string().contains("peixes"),
        "{err}"
    );

    let err = analyze(&parse("BRINGME missing FROM camaroes;").unwrap(), &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }));
    assert!(
        err.to_string().contains("unknown column") || err.to_string().contains("missing"),
        "{err}"
    );
}

#[test]
fn memory_catalog_regression() {
    let mem = demo_catalog();
    assert!(mem.resolve_table("camaroes").is_some());
    assert!(mem.resolve_table("habitats").is_some());

    let analyzed = analyze(&parse("BRINGME * FROM habitats;").unwrap(), &mem).unwrap();
    let logical = plan(&analyzed, &mem).unwrap();
    assert!(logical.shape().contains("Scan"));
    assert_eq!(logical.schema().len(), 2);

    let analyzed = analyze(
        &parse(
            "BRINGME camaroes.nome, habitats.tipo
FROM camaroes
GLUE WITH habitats
  ON camaroes.habitat_id = habitats.id;",
        )
        .unwrap(),
        &mem,
    )
    .unwrap();
    assert!(plan(&analyzed, &mem).is_ok());
}
