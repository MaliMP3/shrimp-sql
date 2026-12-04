use shrimp_sql::query::Catalog;
use shrimp_sql::relational::{
    ColumnDef, ColumnType, KEYSPACE_PREFIX, RelationStore, RowId, TableId, TableScan, Value,
    key_row, key_rows_table_prefix, load_catalog,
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

fn setup(db: &PagedDatabase) -> (shrimp_sql::relational::PersistentCatalog, TableId, TableId) {
    let mut cat = load_catalog(db).unwrap();
    let a = cat
        .create_table(
            db,
            "camaroes",
            vec![
                ColumnDef::new("nome", ColumnType::String, false),
                ColumnDef::new("n", ColumnType::Integer, true),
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
fn empty_table_scan() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("empty.db"));
    let (cat, a, _) = setup(&db);
    let rows = TableScan::new(&db).scan_table(&cat, a).unwrap();
    assert!(rows.is_empty());
}

#[test]
fn single_and_multiple_rows_ordered_by_row_id() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("ord.db"));
    let (cat, a, _) = setup(&db);
    let store = RelationStore::new(&db);

    let id0 = store
        .insert_row(&cat, a, vec![Value::String("c".into()), Value::Integer(3)])
        .unwrap();
    let id1 = store
        .insert_row(&cat, a, vec![Value::String("a".into()), Value::Null])
        .unwrap();
    let id2 = store
        .insert_row(&cat, a, vec![Value::String("b".into()), Value::Integer(1)])
        .unwrap();
    assert_eq!((id0, id1, id2), (RowId(0), RowId(1), RowId(2)));

    let rows = TableScan::new(&db).scan_table(&cat, a).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].row_id, RowId(0));
    assert_eq!(rows[1].row_id, RowId(1));
    assert_eq!(rows[2].row_id, RowId(2));
    assert_eq!(rows[0].values[0], Value::String("c".into()));
    assert_eq!(rows[2].values[0], Value::String("b".into()));

    // RelationStore::scan_table delegates
    let via_store = store.scan_table(&cat, a).unwrap();
    assert_eq!(via_store, rows);
}

#[test]
fn isolation_between_tables() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("iso.db"));
    let (cat, a, b) = setup(&db);
    let store = RelationStore::new(&db);
    store
        .insert_row(&cat, a, vec![Value::String("shrimp".into()), Value::Null])
        .unwrap();
    store
        .insert_row(&cat, b, vec![Value::String("reef".into())])
        .unwrap();
    store
        .insert_row(&cat, b, vec![Value::String("lagoon".into())])
        .unwrap();

    let rows_a = TableScan::new(&db).scan_table(&cat, a).unwrap();
    let rows_b = TableScan::new(&db).scan_table(&cat, b).unwrap();
    assert_eq!(rows_a.len(), 1);
    assert_eq!(rows_b.len(), 2);
    assert!(rows_a.iter().all(|r| r.table_id == a));
    assert!(rows_b.iter().all(|r| r.table_id == b));
}

#[test]
fn persists_across_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("re.db");
    let tid;
    {
        let db = relational_db(&path);
        let (cat, a, _) = setup(&db);
        tid = a;
        let store = RelationStore::new(&db);
        store
            .insert_row(&cat, a, vec![Value::String("x".into()), Value::Integer(9)])
            .unwrap();
        store
            .insert_row(&cat, a, vec![Value::String("y".into()), Value::Null])
            .unwrap();
        db.flush().unwrap();
        db.close().unwrap();
    }
    let db = PagedDatabase::open(&path).unwrap();
    let cat = load_catalog(&db).unwrap();
    let rows = TableScan::new(&db).scan_table(&cat, tid).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].values[0], Value::String("x".into()));
    assert_eq!(rows[1].values[0], Value::String("y".into()));
}

#[test]
fn corrupt_row_blob_propagates() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("corrupt.db"));
    let (cat, a, _) = setup(&db);
    let store = RelationStore::new(&db);
    let id = store
        .insert_row(&cat, a, vec![Value::String("ok".into()), Value::Null])
        .unwrap();
    db.put(&key_row(a.0, id.0), &[1, 2, 3]).unwrap();

    let err = TableScan::new(&db).scan_table(&cat, a).unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
}

#[test]
fn malformed_key_under_table_prefix() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("mal.db"));
    let (cat, a, _) = setup(&db);

    let mut bad = key_rows_table_prefix(a.0);
    bad.extend_from_slice(&[0x00, 0x01]); // not a full 8-byte row id
    db.put(&bad, b"x").unwrap();

    let err = TableScan::new(&db).scan_table(&cat, a).unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
    assert!(
        err.to_string().contains("row key") || err.to_string().contains("must be"),
        "{err}"
    );
}

#[test]
fn unknown_table_and_kv_coexistence() {
    let dir = tempdir().unwrap();
    let db = relational_db(&dir.path().join("mix.db"));
    db.put(b"user:1", b"Ana").unwrap();
    let (cat, a, _) = setup(&db);
    RelationStore::new(&db)
        .insert_row(&cat, a, vec![Value::String("z".into()), Value::Null])
        .unwrap();

    let err = TableScan::new(&db)
        .scan_table(&cat, TableId(999))
        .unwrap_err();
    assert!(err.to_string().contains("unknown table"));

    assert_eq!(db.get(b"user:1").unwrap(), Some(b"Ana".to_vec()));
    assert!(cat.resolve_table("camaroes").is_some());
    assert!(!db.scan_prefix(KEYSPACE_PREFIX).unwrap().is_empty());
    assert_eq!(TableScan::new(&db).scan_table(&cat, a).unwrap().len(), 1);
}
