use shrimp_sql::query::Catalog;
use shrimp_sql::relational::{
    ColumnDef, ColumnType, KEYSPACE_PREFIX, RelationStore, RowId, TableId, Value, key_row,
    load_catalog,
};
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

fn setup_two_tables(
    db: &PagedDatabase,
) -> (shrimp_sql::relational::PersistentCatalog, TableId, TableId) {
    let mut cat = load_catalog(db).unwrap();
    let a = cat
        .create_table(
            db,
            "camaroes",
            vec![
                ColumnDef::new("nome", ColumnType::String, false),
                ColumnDef::new("tamanho", ColumnType::Float, true),
            ],
        )
        .unwrap();
    let b = cat
        .create_table(
            db,
            "habitats",
            vec![ColumnDef::new("tipo", ColumnType::String, false)],
        )
        .unwrap();
    (cat, a, b)
}

#[test]
fn insert_and_get_row() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("rows.db"));
    let (cat, tid, _) = setup_two_tables(&db);
    let store = RelationStore::new(&db);

    let id = store
        .insert_row(
            &cat,
            tid,
            vec![Value::String("pistola".into()), Value::Float(12.5)],
        )
        .unwrap();
    assert_eq!(id, RowId(0));

    let row = store.get_row(&cat, tid, id).unwrap().unwrap();
    assert_eq!(row.table_id, tid);
    assert_eq!(row.row_id, id);
    assert_eq!(row.values[0], Value::String("pistola".into()));
    assert_eq!(row.values[1], Value::Float(12.5));
}

#[test]
fn monotonic_ids_per_table_and_isolation() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("iso.db"));
    let (cat, a, b) = setup_two_tables(&db);
    let store = RelationStore::new(&db);

    let a0 = store
        .insert_row(&cat, a, vec![Value::String("a0".into()), Value::Null])
        .unwrap();
    let a1 = store
        .insert_row(&cat, a, vec![Value::String("a1".into()), Value::Float(1.0)])
        .unwrap();
    let b0 = store
        .insert_row(&cat, b, vec![Value::String("reef".into())])
        .unwrap();

    assert_eq!(a0, RowId(0));
    assert_eq!(a1, RowId(1));
    assert_eq!(b0, RowId(0)); // independent counter

    assert!(store.get_row(&cat, a, RowId(0)).unwrap().is_some());
    assert!(store.get_row(&cat, b, RowId(1)).unwrap().is_none());
    assert_ne!(key_row(a.0, 0), key_row(b.0, 0));
}

#[test]
fn persists_across_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("persist.db");
    let tid;
    {
        let db = relational_db(&path);
        let (cat, t, _) = setup_two_tables(&db);
        tid = t;
        let store = RelationStore::new(&db);
        store
            .insert_row(
                &cat,
                tid,
                vec![Value::String("x".into()), Value::Float(3.0)],
            )
            .unwrap();
        store
            .insert_row(&cat, tid, vec![Value::String("y".into()), Value::Null])
            .unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open(&path).unwrap();
    let cat = load_catalog(&db).unwrap();
    let store = RelationStore::new(&db);
    let r0 = store.get_row(&cat, tid, RowId(0)).unwrap().unwrap();
    let r1 = store.get_row(&cat, tid, RowId(1)).unwrap().unwrap();
    assert_eq!(r0.values[0], Value::String("x".into()));
    assert_eq!(r1.values[0], Value::String("y".into()));
    // next insert continues monotonically
    let id = store
        .insert_row(&cat, tid, vec![Value::String("z".into()), Value::Null])
        .unwrap();
    assert_eq!(id, RowId(2));
}

#[test]
fn missing_row_and_missing_table() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("miss.db"));
    let (cat, tid, _) = setup_two_tables(&db);
    let store = RelationStore::new(&db);

    assert!(store.get_row(&cat, tid, RowId(99)).unwrap().is_none());

    let err = store
        .insert_row(&cat, TableId(999), vec![Value::Integer(1)])
        .unwrap_err();
    assert!(err.to_string().contains("unknown table"));

    let err = store.get_row(&cat, TableId(999), RowId(0)).unwrap_err();
    assert!(err.to_string().contains("unknown table"));
}

#[test]
fn rejects_invalid_values() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("bad.db"));
    let (cat, tid, _) = setup_two_tables(&db);
    let store = RelationStore::new(&db);

    let err = store
        .insert_row(&cat, tid, vec![Value::Null, Value::Float(1.0)])
        .unwrap_err();
    assert!(err.to_string().contains("NOT NULL"));

    let err = store
        .insert_row(&cat, tid, vec![Value::Integer(1), Value::Float(1.0)])
        .unwrap_err();
    assert!(err.to_string().contains("expects") || err.to_string().contains("Integer"));
}

#[test]
fn coexist_with_kv_and_catalog_reload() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("mix.db"));
    db.put(b"user:1", b"Ana").unwrap();
    let (cat, tid, _) = setup_two_tables(&db);
    let store = RelationStore::new(&db);
    store
        .insert_row(&cat, tid, vec![Value::String("ok".into()), Value::Null])
        .unwrap();

    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Ana".to_vec()));
    let cat2 = load_catalog(&db).unwrap();
    assert!(cat2.resolve_table("camaroes").is_some());
    let row = RelationStore::new(&db)
        .get_row(&cat2, tid, RowId(0))
        .unwrap()
        .unwrap();
    assert_eq!(row.values[0], Value::String("ok".into()));
    assert!(!db.scan_prefix(KEYSPACE_PREFIX).unwrap().is_empty());
}

#[test]
fn value_too_large_is_relational_error() {
    let dir = tempdir().unwrap();
    // Tiny max_val_len still with capacity >= 2: key 8 + val 32 → slot ~44
    let db = PagedDatabase::create_with_config(
        dir.path().join("tiny.db"),
        PagedDatabaseConfig {
            durability: Durability::Buffered,
            pool_frames: 16,
            btree: BTreeConfig {
                max_key_len: 32,
                max_val_len: 32,
            },
        },
    )
    .unwrap();
    let mut cat = load_catalog(&db).unwrap();
    let tid = cat
        .create_table(
            &db,
            "t",
            vec![ColumnDef::new("s", ColumnType::String, false)],
        )
        .unwrap();
    let store = RelationStore::new(&db);
    let huge = "x".repeat(64);
    let err = store
        .insert_row(&cat, tid, vec![Value::String(huge)])
        .unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
    assert!(err.to_string().contains("max_val_len") || err.to_string().contains("too large"));
}
