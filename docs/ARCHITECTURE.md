# ShrimpSQL Architecture (Phase 1)

ShrimpSQL Phase 1 is a single-process, append-only key-value storage engine
written in Rust. It does not implement SQL, Seahorse, networking, or ACID
transactions.

## Module map

```
src/
├── lib.rs              Public crate surface
├── main.rs             shrimp-cli binary
├── config/             DatabaseConfig + Durability + validate()
├── error/              Typed thiserror errors (incl. Faulted)
├── engine/             Database API (set/get/delete/exists/scan/flush/close)
├── index/              HashMap key → RecordPosition
└── storage/
    ├── backend.rs      OsBackend + MemBackend (fault injection in tests)
    ├── file.rs         DatabaseFile over the backend
    ├── record.rs       OpType, Record, RecordPosition
    ├── codec.rs        Header + record encode/decode + CRC32
    └── recovery.rs     Open-time scan, index rebuild, tail truncation
```

## Data flow

```
Caller
  │
  ▼
Database (Mutex<Inner>)
  │
  ├─► MemoryIndex          (live keys only)
  │
  └─► DatabaseFile
        │
        ▼
      append-only *.db file
      [HEADER][RECORD]…[RECORD]
```

### Write path (`set` / `delete`)

- Validate key/value sizes against `DatabaseConfig`.
- Encode a binary record (`Put` or `Delete`).
- Remember the current file length.
- Append the record.
- If `Durability::Synchronous`, call `sync_data`.
- Only after those steps succeed, update the in-memory index.
- On append or sync failure, roll back:
  - always `truncate` to the previous length;
  - under `Synchronous`, also `sync_data` the truncated image before treating
    rollback as successful;
  - under `Buffered`, truncate success is enough for the in-process view (no
    forced sync of the restoration).
- If truncate or a required rollback sync fails, mark the handle **faulted**
  and refuse further ops. The diagnostic keeps both the original write error
  and the rollback error.

### Read path (`get` / `scan`)

- Resolve the key in `MemoryIndex`.
- Seek to the stored offset and decode the record (checksum verified again).
- Return the value bytes.

### Open path

- Validate `DatabaseConfig`.
- `open_or_create` uses `create_new`, falling back on `AlreadyExists` (no
  `exists()` TOCTOU race).
- Validate magic, version, header length, flags, and reserved bytes.
- Sequentially decode records with checked size math.
- Truncate an incomplete trailing record if present, then sync.
- Rebuild the HashMap index (last write wins; tombstones remove keys).

### Close path

- `close` calls `sync_all`.
- Success marks the handle closed; later ops return `Closed`.
- Sync failure leaves the handle open so the caller can retry.
- Closing an already-closed handle succeeds.
- A faulted handle cannot be closed successfully; reopen a fresh handle after
  fixing the underlying file if needed.

## Concurrency model

`Database` wraps shared state in `std::sync::Mutex`. Concurrent calls from
multiple threads in one process are serialized and keep the index consistent
with successful writes.

Unsupported: multiple OS processes opening the same file for writes.

## Durability (honest limits)

| Policy | Behavior |
| --- | --- |
| `Buffered` | OS page cache; call `flush` for a coarser sync point |
| `Synchronous` | `sync_data` after each confirmed append |

Neither policy is absolute protection against lying firmware or media failure.

## Intentionally deferred

| Concern | Phase |
| --- | --- |
| Page manager / buffer pool | 2 |
| B-Tree secondary index | 2 |
| Compaction / GC of old records | 2 |
| WAL + transactions | 3 |
| Network server / Seahorse | 4 |

## Error philosophy

Recoverable incomplete tails are truncated. Mid-file corruption, bad magic,
bad checksums, unsupported versions, and failed rollbacks return typed errors.
Rollback failures put the live handle into `Faulted` instead of pretending the
index and file still match.