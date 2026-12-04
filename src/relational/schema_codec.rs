use crate::error::{Error, Result};
use crate::relational::ids::{ColumnId, TableId};
use crate::relational::schema::{ColumnSchema, ColumnType, TableSchema};

pub const TABLE_SCHEMA_ENCODING_VERSION: u8 = 1;

const MAX_NAME_BYTES: usize = 1024;
const MAX_COLUMNS: usize = 4096;

pub fn encode_table_schema(schema: &TableSchema) -> Result<Vec<u8>> {
    schema.validate()?;
    if schema.name.len() > MAX_NAME_BYTES {
        return Err(Error::relational(format!(
            "table name exceeds max length {MAX_NAME_BYTES}"
        )));
    }
    if schema.columns.len() > MAX_COLUMNS {
        return Err(Error::relational(format!(
            "table has too many columns ({})",
            schema.columns.len()
        )));
    }

    let mut buf = Vec::new();
    buf.push(TABLE_SCHEMA_ENCODING_VERSION);
    buf.extend_from_slice(&schema.id.0.to_le_bytes());
    write_str(&mut buf, &schema.name)?;
    let col_count = u32::try_from(schema.columns.len())
        .map_err(|_| Error::relational("column count does not fit in u32"))?;
    buf.extend_from_slice(&col_count.to_le_bytes());

    for col in &schema.columns {
        if col.name.len() > MAX_NAME_BYTES {
            return Err(Error::relational(format!(
                "column name '{}' exceeds max length {MAX_NAME_BYTES}",
                col.name
            )));
        }
        buf.extend_from_slice(&col.id.0.to_le_bytes());
        write_str(&mut buf, &col.name)?;
        buf.push(col.data_type.tag());
        buf.push(u8::from(col.nullable));
    }
    Ok(buf)
}

pub fn decode_table_schema(data: &[u8]) -> Result<TableSchema> {
    if data.is_empty() {
        return Err(Error::relational("table schema blob is empty"));
    }
    let mut offset = 0usize;
    let version = read_u8(data, &mut offset)?;
    if version != TABLE_SCHEMA_ENCODING_VERSION {
        return Err(Error::relational(format!(
            "unsupported table schema encoding version {version} (supported {TABLE_SCHEMA_ENCODING_VERSION})"
        )));
    }

    let table_id = TableId(read_u32(data, &mut offset)?);
    let name = read_str(data, &mut offset)?;
    let col_count = read_u32(data, &mut offset)? as usize;
    if col_count > MAX_COLUMNS {
        return Err(Error::relational(format!(
            "table schema column count {col_count} exceeds max {MAX_COLUMNS}"
        )));
    }

    let mut columns = Vec::with_capacity(col_count);
    for _ in 0..col_count {
        let id = ColumnId(read_u32(data, &mut offset)?);
        let col_name = read_str(data, &mut offset)?;
        let tag = read_u8(data, &mut offset)?;
        let data_type = ColumnType::from_tag(tag)?;
        let nullable_byte = read_u8(data, &mut offset)?;
        let nullable = match nullable_byte {
            0 => false,
            1 => true,
            other => {
                return Err(Error::relational(format!(
                    "invalid nullable flag {other} for column '{col_name}'"
                )));
            }
        };
        columns.push(ColumnSchema {
            id,
            name: col_name,
            data_type,
            nullable,
        });
    }

    if offset != data.len() {
        return Err(Error::relational(format!(
            "trailing {} byte(s) after table schema payload",
            data.len() - offset
        )));
    }

    TableSchema::new(table_id, name, columns)
}

fn write_str(buf: &mut Vec<u8>, s: &str) -> Result<()> {
    let len = u32::try_from(s.len())
        .map_err(|_| Error::relational("string length does not fit in u32"))?;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
    Ok(())
}

fn read_u8(data: &[u8], offset: &mut usize) -> Result<u8> {
    let b = read_exact(data, offset, 1)?;
    Ok(b[0])
}

fn read_u32(data: &[u8], offset: &mut usize) -> Result<u32> {
    let b = read_exact(data, offset, 4)?;
    let mut arr = [0u8; 4];
    arr.copy_from_slice(b);
    Ok(u32::from_le_bytes(arr))
}

fn read_str(data: &[u8], offset: &mut usize) -> Result<String> {
    let len = read_u32(data, offset)? as usize;
    if len > MAX_NAME_BYTES {
        return Err(Error::relational(format!(
            "encoded name length {len} exceeds max {MAX_NAME_BYTES}"
        )));
    }
    let raw = read_exact(data, offset, len)?;
    let s = std::str::from_utf8(raw)
        .map_err(|e| Error::relational(format!("invalid UTF-8 in schema name: {e}")))?;
    if s.is_empty() {
        return Err(Error::relational("encoded schema name is empty"));
    }
    Ok(s.to_owned())
}

fn read_exact<'a>(data: &'a [u8], offset: &mut usize, len: usize) -> Result<&'a [u8]> {
    let end = offset
        .checked_add(len)
        .ok_or_else(|| Error::relational("offset overflow while decoding table schema"))?;
    if end > data.len() {
        return Err(Error::relational(
            "table schema blob truncated while decoding",
        ));
    }
    let slice = &data[*offset..end];
    *offset = end;
    Ok(slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_codec_roundtrip() {
        let schema = TableSchema::new(
            TableId(2),
            "camaroes",
            vec![
                ColumnSchema {
                    id: ColumnId(0),
                    name: "id".into(),
                    data_type: ColumnType::Integer,
                    nullable: false,
                },
                ColumnSchema {
                    id: ColumnId(1),
                    name: "nome".into(),
                    data_type: ColumnType::String,
                    nullable: true,
                },
            ],
        )
        .unwrap();
        let bytes = encode_table_schema(&schema).unwrap();
        assert_eq!(decode_table_schema(&bytes).unwrap(), schema);
    }

    #[test]
    fn rejects_bad_version_and_trailing() {
        let schema = TableSchema::new(TableId(0), "t", vec![]).unwrap();
        let mut bytes = encode_table_schema(&schema).unwrap();
        bytes[0] = 9;
        assert!(
            decode_table_schema(&bytes)
                .unwrap_err()
                .to_string()
                .contains("version")
        );
        bytes[0] = TABLE_SCHEMA_ENCODING_VERSION;
        bytes.push(1);
        assert!(
            decode_table_schema(&bytes)
                .unwrap_err()
                .to_string()
                .contains("trailing")
        );
    }
}
