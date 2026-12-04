use shrimp_sql::Error;
use shrimp_sql::query::DataType;
use shrimp_sql::relational::{
    ColumnId, ColumnSchema, ColumnType, MAX_STRING_BYTES, ROW_ENCODING_VERSION, Row, RowId,
    TableId, TableSchema, Value, decode_row, encode_row,
};

fn schema_all_types() -> TableSchema {
    TableSchema::new(
        TableId(3),
        "demo",
        vec![
            ColumnSchema {
                id: ColumnId(0),
                name: "b".into(),
                data_type: ColumnType::Boolean,
                nullable: false,
            },
            ColumnSchema {
                id: ColumnId(1),
                name: "i".into(),
                data_type: ColumnType::Integer,
                nullable: true,
            },
            ColumnSchema {
                id: ColumnId(2),
                name: "f".into(),
                data_type: ColumnType::Float,
                nullable: false,
            },
            ColumnSchema {
                id: ColumnId(3),
                name: "s".into(),
                data_type: ColumnType::String,
                nullable: true,
            },
        ],
    )
    .unwrap()
}

#[test]
fn roundtrip_all_types_and_nulls() {
    let schema = schema_all_types();
    let row = Row::new(
        TableId(3),
        RowId(99),
        vec![
            Value::Boolean(false),
            Value::Null,
            Value::Float(-0.0),
            Value::String(String::new()),
        ],
    );
    let bytes = encode_row(&schema, &row).unwrap();
    assert_eq!(bytes[0], ROW_ENCODING_VERSION);
    let decoded = decode_row(&schema, RowId(99), &bytes).unwrap();
    assert_eq!(decoded.table_id, TableId(3));
    assert_eq!(decoded.row_id, RowId(99));
    assert_eq!(decoded.values[0], Value::Boolean(false));
    assert_eq!(decoded.values[1], Value::Null);
    assert!(matches!(decoded.values[2], Value::Float(v) if v == -0.0));
    assert_eq!(decoded.values[3], Value::String(String::new()));
}

#[test]
fn unicode_string_roundtrip() {
    let schema = TableSchema::new(
        TableId(1),
        "t",
        vec![ColumnSchema {
            id: ColumnId(0),
            name: "nome".into(),
            data_type: ColumnType::String,
            nullable: false,
        }],
    )
    .unwrap();
    let text = "camarão 🦐 東京";
    let row = Row::new(TableId(1), RowId(1), vec![Value::String(text.into())]);
    let bytes = encode_row(&schema, &row).unwrap();
    let decoded = decode_row(&schema, RowId(1), &bytes).unwrap();
    assert_eq!(decoded.values[0], Value::String(text.into()));
}

#[test]
fn empty_schema_roundtrip() {
    let schema = TableSchema::new(TableId(0), "empty", vec![]).unwrap();
    let row = Row::new(TableId(0), RowId(0), vec![]);
    let bytes = encode_row(&schema, &row).unwrap();
    assert_eq!(bytes, vec![ROW_ENCODING_VERSION]);
    let decoded = decode_row(&schema, RowId(0), &bytes).unwrap();
    assert!(decoded.values.is_empty());
}

#[test]
fn rejects_null_in_not_null_column() {
    let schema = schema_all_types();
    let row = Row::new(
        TableId(3),
        RowId(1),
        vec![
            Value::Null,
            Value::Integer(1),
            Value::Float(1.0),
            Value::Null,
        ],
    );
    let err = encode_row(&schema, &row).unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
    assert!(err.to_string().contains("NOT NULL"));
}

#[test]
fn rejects_wrong_arity_and_type() {
    let schema = schema_all_types();
    let short = Row::new(TableId(3), RowId(1), vec![Value::Boolean(true)]);
    assert!(
        encode_row(&schema, &short)
            .unwrap_err()
            .to_string()
            .contains("values")
    );

    let bad_type = Row::new(
        TableId(3),
        RowId(1),
        vec![
            Value::String("nope".into()),
            Value::Null,
            Value::Float(1.0),
            Value::Null,
        ],
    );
    let err = encode_row(&schema, &bad_type).unwrap_err();
    assert!(err.to_string().contains("expects"));
}

#[test]
fn rejects_wrong_table_id() {
    let schema = schema_all_types();
    let row = Row::new(
        TableId(999),
        RowId(1),
        vec![
            Value::Boolean(true),
            Value::Null,
            Value::Float(1.0),
            Value::Null,
        ],
    );
    let err = encode_row(&schema, &row).unwrap_err();
    assert!(err.to_string().contains("table_id"));
}

#[test]
fn rejects_truncated_unknown_version_and_trailing_bytes() {
    let schema = schema_all_types();
    let row = Row::new(
        TableId(3),
        RowId(1),
        vec![
            Value::Boolean(true),
            Value::Integer(1),
            Value::Float(1.0),
            Value::String("x".into()),
        ],
    );
    let mut bytes = encode_row(&schema, &row).unwrap();

    let err = decode_row(&schema, RowId(1), &bytes[..3]).unwrap_err();
    assert!(
        err.to_string().to_ascii_lowercase().contains("truncated"),
        "{err}"
    );

    bytes[0] = 99;
    let err = decode_row(&schema, RowId(1), &bytes).unwrap_err();
    assert!(err.to_string().contains("version"));

    bytes[0] = ROW_ENCODING_VERSION;
    bytes.push(0xFF);
    let err = decode_row(&schema, RowId(1), &bytes).unwrap_err();
    assert!(err.to_string().contains("trailing"));
}

#[test]
fn rejects_empty_blob_and_invalid_bool() {
    let schema = schema_all_types();
    let err = decode_row(&schema, RowId(1), &[]).unwrap_err();
    assert!(err.to_string().contains("empty"));

    let mut good = encode_row(
        &schema,
        &Row::new(
            TableId(3),
            RowId(1),
            vec![
                Value::Boolean(true),
                Value::Null,
                Value::Float(1.0),
                Value::Null,
            ],
        ),
    )
    .unwrap();
    // After version+bitmap, first payload byte is boolean.
    let bitmap_len = schema.columns.len().div_ceil(8);
    good[1 + bitmap_len] = 7;
    let err = decode_row(&schema, RowId(1), &good).unwrap_err();
    assert!(err.to_string().contains("boolean"));
}

#[test]
fn column_type_data_type_bridge() {
    assert_eq!(ColumnType::Integer.to_data_type(), DataType::Integer);
    assert_eq!(
        ColumnType::from_data_type(DataType::String).unwrap(),
        ColumnType::String
    );
    let err = ColumnType::from_data_type(DataType::Null).unwrap_err();
    assert!(matches!(err, Error::Relational { .. }));
    assert!(err.to_string().contains("Null"));
}

#[test]
fn rejects_duplicate_column_names_in_schema() {
    let err = TableSchema::new(
        TableId(1),
        "t",
        vec![
            ColumnSchema {
                id: ColumnId(0),
                name: "a".into(),
                data_type: ColumnType::Integer,
                nullable: true,
            },
            ColumnSchema {
                id: ColumnId(1),
                name: "a".into(),
                data_type: ColumnType::Integer,
                nullable: true,
            },
        ],
    )
    .unwrap_err();
    assert!(err.to_string().contains("duplicate"));
}

#[test]
fn string_size_limit_on_encode() {
    let schema = TableSchema::new(
        TableId(1),
        "t",
        vec![ColumnSchema {
            id: ColumnId(0),
            name: "s".into(),
            data_type: ColumnType::String,
            nullable: false,
        }],
    )
    .unwrap();
    let huge = "x".repeat(MAX_STRING_BYTES + 1);
    let row = Row::new(TableId(1), RowId(1), vec![Value::String(huge)]);
    let err = encode_row(&schema, &row).unwrap_err();
    assert!(err.to_string().contains("max length"));
}

#[test]
fn decoded_null_bitmap_respected_for_nullable_only() {
    let schema = TableSchema::new(
        TableId(1),
        "t",
        vec![
            ColumnSchema {
                id: ColumnId(0),
                name: "a".into(),
                data_type: ColumnType::Integer,
                nullable: true,
            },
            ColumnSchema {
                id: ColumnId(1),
                name: "b".into(),
                data_type: ColumnType::Integer,
                nullable: false,
            },
        ],
    )
    .unwrap();
    // version, bitmap with bit0 set (a NULL), then i64 for b
    let mut blob = vec![ROW_ENCODING_VERSION, 0b0000_0001];
    blob.extend_from_slice(&7i64.to_le_bytes());
    let row = decode_row(&schema, RowId(5), &blob).unwrap();
    assert_eq!(row.values[0], Value::Null);
    assert_eq!(row.values[1], Value::Integer(7));
}
