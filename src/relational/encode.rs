use crate::error::{Error, Result};
use crate::relational::ids::RowId;
use crate::relational::row::Row;
use crate::relational::schema::{ColumnType, TableSchema};
use crate::relational::value::Value;

pub const ROW_ENCODING_VERSION: u8 = 1;

pub const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;

pub const MAX_ROW_BYTES: usize = 32 * 1024 * 1024;

pub fn encode_row(schema: &TableSchema, row: &Row) -> Result<Vec<u8>> {
    row.validate_against(schema)?;

    let n = schema.columns.len();
    let bitmap_len = null_bitmap_len(n);
    let mut buf = Vec::with_capacity(1 + bitmap_len + n * 8);
    buf.push(ROW_ENCODING_VERSION);

    let bitmap_start = buf.len();
    buf.resize(bitmap_start + bitmap_len, 0);

    for (i, (value, col)) in row.values.iter().zip(schema.columns.iter()).enumerate() {
        match value {
            Value::Null => {
                set_null_bit(&mut buf[bitmap_start..bitmap_start + bitmap_len], i);
            }
            Value::Boolean(b) => {
                buf.push(u8::from(*b));
            }
            Value::Integer(v) => {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            Value::Float(v) => {
                buf.extend_from_slice(&v.to_le_bytes());
            }
            Value::String(s) => {
                if s.len() > MAX_STRING_BYTES {
                    return Err(Error::relational(format!(
                        "string in column '{}' exceeds max length {} (got {})",
                        col.name,
                        MAX_STRING_BYTES,
                        s.len()
                    )));
                }
                let len = u32::try_from(s.len()).map_err(|_| {
                    Error::relational(format!(
                        "string in column '{}' is too large to encode",
                        col.name
                    ))
                })?;
                buf.extend_from_slice(&len.to_le_bytes());
                buf.extend_from_slice(s.as_bytes());
            }
        }
        if buf.len() > MAX_ROW_BYTES {
            return Err(Error::relational(format!(
                "encoded row exceeds max size {MAX_ROW_BYTES}"
            )));
        }
    }

    Ok(buf)
}

pub fn decode_row(schema: &TableSchema, row_id: RowId, data: &[u8]) -> Result<Row> {
    if data.is_empty() {
        return Err(Error::relational("row blob is empty"));
    }
    if data.len() > MAX_ROW_BYTES {
        return Err(Error::relational(format!(
            "row blob length {} exceeds max {MAX_ROW_BYTES}",
            data.len()
        )));
    }

    let version = data[0];
    if version != ROW_ENCODING_VERSION {
        return Err(Error::relational(format!(
            "unsupported row encoding version {version} (supported {ROW_ENCODING_VERSION})"
        )));
    }

    let n = schema.columns.len();
    let bitmap_len = null_bitmap_len(n);
    if data.len() < 1 + bitmap_len {
        return Err(Error::relational(
            "row blob truncated in version/null bitmap",
        ));
    }

    let bitmap = &data[1..1 + bitmap_len];
    let mut offset = 1 + bitmap_len;
    let mut values = Vec::with_capacity(n);

    for (i, col) in schema.columns.iter().enumerate() {
        if null_bit_is_set(bitmap, i) {
            if !col.nullable {
                return Err(Error::relational(format!(
                    "decoded NULL for NOT NULL column '{}'",
                    col.name
                )));
            }
            values.push(Value::Null);
            continue;
        }

        let value = match col.data_type {
            ColumnType::Boolean => {
                let b = read_u8(data, &mut offset, &col.name)?;
                match b {
                    0 => Value::Boolean(false),
                    1 => Value::Boolean(true),
                    other => {
                        return Err(Error::relational(format!(
                            "invalid boolean byte {other} in column '{}'",
                            col.name
                        )));
                    }
                }
            }
            ColumnType::Integer => {
                let bytes = read_exact(data, &mut offset, 8, &col.name)?;
                let mut arr = [0u8; 8];
                arr.copy_from_slice(bytes);
                Value::Integer(i64::from_le_bytes(arr))
            }
            ColumnType::Float => {
                let bytes = read_exact(data, &mut offset, 8, &col.name)?;
                let mut arr = [0u8; 8];
                arr.copy_from_slice(bytes);
                Value::Float(f64::from_le_bytes(arr))
            }
            ColumnType::String => {
                let len_bytes = read_exact(data, &mut offset, 4, &col.name)?;
                let mut arr = [0u8; 4];
                arr.copy_from_slice(len_bytes);
                let len = u32::from_le_bytes(arr) as usize;
                if len > MAX_STRING_BYTES {
                    return Err(Error::relational(format!(
                        "string length {len} in column '{}' exceeds max {MAX_STRING_BYTES}",
                        col.name
                    )));
                }
                let raw = read_exact(data, &mut offset, len, &col.name)?;
                let s = std::str::from_utf8(raw).map_err(|e| {
                    Error::relational(format!("invalid UTF-8 in column '{}': {e}", col.name))
                })?;
                Value::String(s.to_owned())
            }
        };
        values.push(value);
    }

    if offset != data.len() {
        return Err(Error::relational(format!(
            "trailing {} byte(s) after row payload",
            data.len() - offset
        )));
    }

    let row = Row::new(schema.id, row_id, values);
    row.validate_against(schema)?;
    Ok(row)
}

fn null_bitmap_len(n_cols: usize) -> usize {
    n_cols.div_ceil(8)
}

fn set_null_bit(bitmap: &mut [u8], index: usize) {
    let byte = index / 8;
    let bit = index % 8;
    bitmap[byte] |= 1 << bit;
}

fn null_bit_is_set(bitmap: &[u8], index: usize) -> bool {
    let byte = index / 8;
    let bit = index % 8;
    bitmap[byte] & (1 << bit) != 0
}

fn read_u8(data: &[u8], offset: &mut usize, column: &str) -> Result<u8> {
    let bytes = read_exact(data, offset, 1, column)?;
    Ok(bytes[0])
}

fn read_exact<'a>(
    data: &'a [u8],
    offset: &mut usize,
    len: usize,
    column: &str,
) -> Result<&'a [u8]> {
    let end = offset
        .checked_add(len)
        .ok_or_else(|| Error::relational(format!("offset overflow reading column '{column}'")))?;
    if end > data.len() {
        return Err(Error::relational(format!(
            "row blob truncated while reading column '{column}' (need {len} bytes at offset {offset})"
        )));
    }
    let slice = &data[*offset..end];
    *offset = end;
    Ok(slice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relational::ids::{ColumnId, TableId};
    use crate::relational::schema::ColumnSchema;

    fn demo_schema() -> TableSchema {
        TableSchema::new(
            TableId(1),
            "t",
            vec![
                ColumnSchema {
                    id: ColumnId(0),
                    name: "flag".into(),
                    data_type: ColumnType::Boolean,
                    nullable: false,
                },
                ColumnSchema {
                    id: ColumnId(1),
                    name: "n".into(),
                    data_type: ColumnType::Integer,
                    nullable: true,
                },
                ColumnSchema {
                    id: ColumnId(2),
                    name: "x".into(),
                    data_type: ColumnType::Float,
                    nullable: false,
                },
                ColumnSchema {
                    id: ColumnId(3),
                    name: "label".into(),
                    data_type: ColumnType::String,
                    nullable: true,
                },
            ],
        )
        .unwrap()
    }

    #[test]
    fn roundtrip_all_types() {
        let schema = demo_schema();
        let row = Row::new(
            TableId(1),
            RowId(7),
            vec![
                Value::Boolean(true),
                Value::Integer(-42),
                Value::Float(2.5),
                Value::String("camarão".into()),
            ],
        );
        let bytes = encode_row(&schema, &row).unwrap();
        let decoded = decode_row(&schema, RowId(7), &bytes).unwrap();
        assert_eq!(decoded, row);
    }
}
