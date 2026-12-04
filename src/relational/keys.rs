pub const KEYSPACE_PREFIX: &[u8] = b"\x00SHRREL\x01";

pub const CATALOG_FORMAT_VERSION: u32 = 1;

const SEG_META: &[u8] = b"meta\0";
const SEG_TBL: &[u8] = b"tbl\0";
const SEG_NAM: &[u8] = b"nam\0";
const SEG_ROWS: &[u8] = b"rows\0";
const META_VERSION: &[u8] = b"version";
const META_NEXT_TABLE_ID: &[u8] = b"next_table_id";
const META_NEXT_ROW_ID: &[u8] = b"next_row_id\0";

pub fn is_reserved_key(key: &[u8]) -> bool {
    key.starts_with(KEYSPACE_PREFIX)
}

fn join(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}

pub fn key_meta_version() -> Vec<u8> {
    join(&[KEYSPACE_PREFIX, SEG_META, META_VERSION])
}

pub fn key_meta_next_table_id() -> Vec<u8> {
    join(&[KEYSPACE_PREFIX, SEG_META, META_NEXT_TABLE_ID])
}

pub fn key_table_schema(table_id: u32) -> Vec<u8> {
    join(&[KEYSPACE_PREFIX, SEG_TBL, &table_id.to_be_bytes()])
}

pub fn key_table_name(name_key: &str) -> Vec<u8> {
    join(&[KEYSPACE_PREFIX, SEG_NAM, name_key.as_bytes()])
}

pub fn key_meta_next_row_id(table_id: u32) -> Vec<u8> {
    join(&[
        KEYSPACE_PREFIX,
        SEG_META,
        META_NEXT_ROW_ID,
        &table_id.to_be_bytes(),
    ])
}

pub fn key_row(table_id: u32, row_id: u64) -> Vec<u8> {
    join(&[
        KEYSPACE_PREFIX,
        SEG_ROWS,
        &table_id.to_be_bytes(),
        &row_id.to_be_bytes(),
    ])
}

pub fn key_rows_table_prefix(table_id: u32) -> Vec<u8> {
    join(&[KEYSPACE_PREFIX, SEG_ROWS, &table_id.to_be_bytes()])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogKeyKind {
    MetaVersion,
    MetaNextTableId,
    MetaNextRowId { table_id: u32 },
    TableSchema { table_id: u32 },
    TableName { name_key: String },
    Row { table_id: u32, row_id: u64 },
}

pub fn parse_catalog_key(key: &[u8]) -> crate::error::Result<CatalogKeyKind> {
    use crate::error::Error;

    if !is_reserved_key(key) {
        return Err(Error::relational(
            "key is outside the reserved relational keyspace",
        ));
    }
    let rest = &key[KEYSPACE_PREFIX.len()..];

    if let Some(after) = rest.strip_prefix(SEG_META) {
        if after == META_VERSION {
            return Ok(CatalogKeyKind::MetaVersion);
        }
        if after == META_NEXT_TABLE_ID {
            return Ok(CatalogKeyKind::MetaNextTableId);
        }
        if let Some(id_bytes) = after.strip_prefix(META_NEXT_ROW_ID) {
            if id_bytes.len() != 4 {
                return Err(Error::relational(
                    "next_row_id meta key must end with 4-byte big-endian table id",
                ));
            }
            let mut arr = [0u8; 4];
            arr.copy_from_slice(id_bytes);
            return Ok(CatalogKeyKind::MetaNextRowId {
                table_id: u32::from_be_bytes(arr),
            });
        }
        return Err(Error::relational(format!(
            "unknown relational meta key under reserved prefix ({after:?})"
        )));
    }

    if let Some(after) = rest.strip_prefix(SEG_TBL) {
        if after.len() != 4 {
            return Err(Error::relational(
                "table schema key must end with 4-byte big-endian table id",
            ));
        }
        let mut id_bytes = [0u8; 4];
        id_bytes.copy_from_slice(after);
        return Ok(CatalogKeyKind::TableSchema {
            table_id: u32::from_be_bytes(id_bytes),
        });
    }

    if let Some(after) = rest.strip_prefix(SEG_NAM) {
        let name_key = std::str::from_utf8(after)
            .map_err(|e| Error::relational(format!("table name key is not valid UTF-8: {e}")))?;
        if name_key.is_empty() {
            return Err(Error::relational("table name key is empty"));
        }
        return Ok(CatalogKeyKind::TableName {
            name_key: name_key.to_owned(),
        });
    }

    if let Some(after) = rest.strip_prefix(SEG_ROWS) {
        if after.len() != 4 + 8 {
            return Err(Error::relational(
                "row key must be table_id (4 BE) + row_id (8 BE)",
            ));
        }
        let mut tid = [0u8; 4];
        let mut rid = [0u8; 8];
        tid.copy_from_slice(&after[..4]);
        rid.copy_from_slice(&after[4..]);
        return Ok(CatalogKeyKind::Row {
            table_id: u32::from_be_bytes(tid),
            row_id: u64::from_be_bytes(rid),
        });
    }

    Err(Error::relational(format!(
        "unrecognized key under reserved relational prefix ({rest:?})"
    )))
}

pub fn encode_u32_le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

pub fn decode_u32_le(bytes: &[u8]) -> crate::error::Result<u32> {
    use crate::error::Error;
    if bytes.len() != 4 {
        return Err(Error::relational(format!(
            "expected 4-byte u32, got {} bytes",
            bytes.len()
        )));
    }
    let mut arr = [0u8; 4];
    arr.copy_from_slice(bytes);
    Ok(u32::from_le_bytes(arr))
}

pub fn encode_u64_le(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

pub fn decode_u64_le(bytes: &[u8]) -> crate::error::Result<u64> {
    use crate::error::Error;
    if bytes.len() != 8 {
        return Err(Error::relational(format!(
            "expected 8-byte u64, got {} bytes",
            bytes.len()
        )));
    }
    let mut arr = [0u8; 8];
    arr.copy_from_slice(bytes);
    Ok(u64::from_le_bytes(arr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_roundtrips_and_prefix() {
        let k = key_table_schema(42);
        assert!(is_reserved_key(&k));
        match parse_catalog_key(&k).unwrap() {
            CatalogKeyKind::TableSchema { table_id } => assert_eq!(table_id, 42),
            other => panic!("{other:?}"),
        }
        let n = key_table_name("camaroes");
        match parse_catalog_key(&n).unwrap() {
            CatalogKeyKind::TableName { name_key } => assert_eq!(name_key, "camaroes"),
            other => panic!("{other:?}"),
        }
        let r = key_row(1, 99);
        match parse_catalog_key(&r).unwrap() {
            CatalogKeyKind::Row { table_id, row_id } => {
                assert_eq!(table_id, 1);
                assert_eq!(row_id, 99);
            }
            other => panic!("{other:?}"),
        }
        assert!(key_row(1, 2).starts_with(&key_rows_table_prefix(1)));
    }

    #[test]
    fn rejects_unknown_reserved_key() {
        let mut bad = KEYSPACE_PREFIX.to_vec();
        bad.extend_from_slice(b"nope");
        assert!(parse_catalog_key(&bad).is_err());
    }
}
