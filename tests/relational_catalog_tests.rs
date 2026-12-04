use shrimp_sql::query::semantic::Catalog;
use shrimp_sql::query::{analyze, parse};
use shrimp_sql::relational::{
    ColumnDef, ColumnType, KEYSPACE_PREFIX, is_reserved_key, key_meta_version, load_catalog,
};
use shrimp_sql::{BTreeConfig, Durability, Error, PagedDatabase, PagedDatabaseConfig};
use tempfile::tempdir;

fn relational_db(path: &std::path::Path) -> PagedDatabase {
    PagedDatabase::create_with_config(
        path,
        PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 16,
            // Slot size must leave leaf capacity >= 2 within a 4 KiB page.
            btree: BTreeConfig {
                max_key_len: 64,
                max_val_len: 512,
            },
        },
    )
    .unwrap()
}

fn camaroes_cols() -> Vec<ColumnDef> {
    vec![
        ColumnDef::new("id", ColumnType::Integer, false),
        ColumnDef::new("Nome", ColumnType::String, false),
        ColumnDef::new("tamanho", ColumnType::Float, true),
    ]
}

#[test]
fn create_and_load_tables() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cat.db");
    let db = relational_db(&path);

    let mut cat = load_catalog(&db).unwrap();
    assert!(cat.is_empty());

    let tid = cat.create_table(&db, "Camaroes", camaroes_cols()).unwrap();
    assert_eq!(tid.0, 0);
    assert_eq!(cat.next_table_id(), 1);

    let schema = cat.schema(tid).unwrap();
    assert_eq!(schema.name, "camaroes");
    assert_eq!(schema.columns[1].name, "nome");

    assert_eq!(cat.resolve_table("camaroes").map(|t| t.0), Some(0));
    assert!(cat.resolve_table("Camaroes").is_none()); // lookup uses resolution key as-is
}

#[test]
fn persists_ids_across_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("reopen.db");
    {
        let db = relational_db(&path);
        let mut cat = load_catalog(&db).unwrap();
        let a = cat
            .create_table(
                &db,
                "a",
                vec![ColumnDef::new("x", ColumnType::Integer, true)],
            )
            .unwrap();
        let b = cat
            .create_table(
                &db,
                "b",
                vec![ColumnDef::new("y", ColumnType::String, false)],
            )
            .unwrap();
        assert_eq!(a.0, 0);
        assert_eq!(b.0, 1);
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open_with_config(
        &path,
        PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 16,
            btree: BTreeConfig::default_slot(), // btree config ignored on open
        },
    )
    .unwrap();
    let cat = load_catalog(&db).unwrap();
    assert_eq!(cat.next_table_id(), 2);
    assert_eq!(cat.resolve_table("a").unwrap().0, 0);
    assert_eq!(cat.resolve_table("b").unwrap().0, 1);
    assert_eq!(
        cat.schema(shrimp_sql::relational::TableId(1)).unwrap().name,
        "b"
    );
}

#[test]
fn rejects_duplicate_table_and_column_names() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("dup.db"));
    let mut cat = load_catalog(&db).unwrap();
    cat.create_table(&db, "t", camaroes_cols()).unwrap();
    let err = cat.create_table(&db, "T", camaroes_cols()).unwrap_err();
    assert!(err.to_string().contains("already exists"));

    let err = cat
        .create_table(
            &db,
            "other",
            vec![
                ColumnDef::new("a", ColumnType::Integer, true),
                ColumnDef::new("A", ColumnType::String, true),
            ],
        )
        .unwrap_err();
    assert!(err.to_string().contains("duplicate column"));
}

#[test]
fn empty_catalog_on_fresh_db() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("empty.db"));
    let cat = load_catalog(&db).unwrap();
    assert!(cat.is_empty());
    assert_eq!(cat.next_table_id(), 0);
}

#[test]
fn coexist_with_ordinary_kv_entries() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("kv.db"));
    db.put(b"user:1", b"Ana").unwrap();
    db.put(b"cfg", b"x").unwrap();

    let mut cat = load_catalog(&db).unwrap();
    cat.create_table(
        &db,
        "habitats",
        vec![ColumnDef::new("tipo", ColumnType::String, false)],
    )
    .unwrap();

    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Ana".to_vec()));
    assert!(is_reserved_key(&key_meta_version()));
    assert!(!is_reserved_key(b"user:1"));

    let users = db.scan_prefix(b"user:").unwrap();
    assert_eq!(users.len(), 1);

    let rel = db.scan_prefix(KEYSPACE_PREFIX).unwrap();
    assert!(rel.len() >= 3); // version, next_id, schema, name
}

#[test]
fn collision_when_reserved_prefix_polluted() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("collide.db"));
    let mut junk = KEYSPACE_PREFIX.to_vec();
    junk.extend_from_slice(b"garbage");
    db.put(&junk, b"x").unwrap();

    let err = load_catalog(&db).unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
    assert!(
        err.to_string().contains("unrecognized")
            || err.to_string().contains("collision")
            || err.to_string().contains("missing"),
        "{err}"
    );
}

#[test]
fn corrupt_schema_blob_rejected_on_load() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("corrupt.db"));
    let mut cat = load_catalog(&db).unwrap();
    cat.create_table(&db, "t", camaroes_cols()).unwrap();

    // Overwrite schema blob with truncated bytes.
    let tid = 0u32;
    let key = shrimp_sql::relational::key_table_schema(tid);
    db.put(&key, &[1, 2, 3]).unwrap();

    let err = load_catalog(&db).unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
}

#[test]
fn works_with_semantic_analyzer() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("sem.db"));
    let mut cat = load_catalog(&db).unwrap();
    cat.create_table(&db, "camaroes", camaroes_cols()).unwrap();
    cat.create_table(
        &db,
        "habitats",
        vec![
            ColumnDef::new("id", ColumnType::Integer, false),
            ColumnDef::new("tipo", ColumnType::String, false),
        ],
    )
    .unwrap();

    let stmt = parse("BRINGME nome, tamanho FROM camaroes WHERE tamanho > 5;").unwrap();
    let analyzed = analyze(&stmt, &cat).unwrap();
    match analyzed {
        shrimp_sql::query::AnalyzedStatement::Select(sel) => {
            assert_eq!(sel.projection.len(), 2);
            assert!(sel.selection.is_some());
        }
    }

    let err = analyze(&parse("BRINGME missing FROM camaroes;").unwrap(), &cat).unwrap_err();
    assert!(matches!(err, Error::Semantic { .. }));
}

#[test]
fn memory_catalog_still_works() {
    let mem = shrimp_sql::query::demo_catalog();
    assert!(mem.resolve_table("camaroes").is_some());
    let stmt = parse("BRINGME * FROM habitats;").unwrap();
    assert!(analyze(&stmt, &mem).is_ok());
}
