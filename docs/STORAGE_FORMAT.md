# ShrimpSQL Storage Format (v1)

Este documento descreve o formato append-only **`SHRIMPSQ`** usado por
`Database`. O formato paginado **`SHRPAGE`** (Phase 2) é independente: ver
`src/storage/page/format.rs`, [`BTREE.md`](BTREE.md) e
[`PAGED_DATABASE.md`](PAGED_DATABASE.md). Não há migração automática entre os
dois.

Endianness: little-endian for all multi-byte integers.
Checksum: CRC-32 (`crc32fast`, ISO 3309 / zlib polynomial).

The layout is architecture-independent. A file written on macOS must open on
Linux and Windows with the same engine version.

## File layout

```
offset 0
┌──────────────────────────────┐
│ Header (32 bytes)            │
├──────────────────────────────┤
│ Record 0                     │
├──────────────────────────────┤
│ Record 1                     │
├──────────────────────────────┤
│ …                            │
└──────────────────────────────┘
```

Records are appended sequentially. Updates and deletes do not overwrite prior
bytes; they append a new record. Compaction is not part of format v1.

## Header (32 bytes)

| Offset | Size | Type   | Field        | Value / notes                          |
|-------:|-----:|--------|--------------|----------------------------------------|
| 0      | 8    | bytes  | magic        | ASCII `SHRIMPSQ`                       |
| 8      | 2    | u16 LE | version      | `1` for this document                  |
| 10     | 2    | u16 LE | header_len   | `32`                                   |
| 12     | 4    | u32 LE | flags        | must be `0` in v1                      |
| 16     | 16   | bytes  | reserved     | must be all zeros in v1                |

### Validation rules

- Magic must equal `SHRIMPSQ`.
- `version` must equal the version supported by the opening engine (currently 1).
- `header_len` must equal 32.
- `flags` must be 0 (non-zero is `InvalidHeader`).
- reserved bytes 16..32 must be zero (non-zero is `InvalidHeader`).
- Files shorter than 32 bytes are invalid.

### Version policy

Opening a file with an unknown `version` fails with `UnsupportedVersion`.
There is no automatic migration from v1 to the paged format. Format v1 was not
changed during Phase 2; stricter validation of already-reserved fields does not
bump the version.

## Record layout

```
┌────┬──────────┬────────────┬─────────┬───────────┬────────┐
│ op │ key_len  │ value_len  │ key…    │ value…    │ crc32  │
│ 1B │ u32 LE   │ u32 LE     │ key_len │ value_len │ u32 LE │
└────┴──────────┴────────────┴─────────┴───────────┴────────┘
```

| Field       | Size        | Notes                                              |
|-------------|-------------|----------------------------------------------------|
| `op`        | 1 byte      | `1` = Put, `2` = Delete (tombstone)                |
| `key_len`   | 4 bytes     | length of key in bytes                             |
| `value_len` | 4 bytes     | length of value; must be `0` for Delete            |
| `key`       | `key_len`   | raw bytes (may be empty)                           |
| `value`     | `value_len` | raw bytes (may be empty for Put)                   |
| `crc32`     | 4 bytes     | checksum of the fields below                       |

### Checksum input

CRC-32 is computed over, in order:

- `op` (1 byte)
- `key_len` as 4 LE bytes
- `value_len` as 4 LE bytes
- key bytes
- value bytes

The CRC field itself is not included in the digest.

### Size limits

On-disk lengths are `u32`, so the hard format ceiling is `u32::MAX` bytes per
field. The engine also applies `DatabaseConfig::{max_key_len, max_value_len}`
(default 16 MiB each) before allocating. A configured maximum of `0` means only
empty keys/values are accepted.

Size calculations use checked arithmetic. Overflow is reported as corruption.

## Recovery semantics

When opening a file:

- Validate the header (magic, version, header_len, flags, reserved).
- Walk records from offset 32 to EOF.
- Incomplete tail: remaining bytes are fewer than a full record after a prefix
  that already passed opcode checks and configured max-length checks. The file
  is truncated to the last good boundary and synced. Sync failure aborts open.
- Corruption (hard error, no silent skip):
  - invalid opcode with a full 9-byte prefix
  - Delete with `value_len != 0`
  - `key_len` / `value_len` above configured maxima
  - size calculation overflow
  - checksum mismatch when all declared bytes are present (including at EOF)

Valid earlier records are never discarded to paper over later corruption.

### Format limitation

A torn write that leaves a complete 9-byte prefix whose declared lengths exceed
configured maxima cannot be distinguished from real corruption. Format v1
treats that as `CorruptRecord`. A future version could add a framed length +
prefix checksum if we need a safer classification.

Incomplete tails are recoverable. Arbitrary mid-file corruption is not silently
skipped.