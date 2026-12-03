# ShrimpSQL Architecture

ShrimpSQL is a single-process key-value storage engine written in Rust. It does
not implement SQL, Seahorse, networking, or ACID transactions.

Two **independent** on-disk formats and public façades coexist in crate `2.0.0`:

| Façade | Magic | Layout | Index |
| --- | --- | --- | --- |
| [`Database`](../src/engine/database.rs) | `SHRIMPSQ` | append-only log | in-memory `HashMap` |
| [`PagedDatabase`](../src/engine/paged.rs) | `SHRPAGE\0` | fixed 4 KiB pages | persistent B+Tree |

There is no automatic migration between them. Opening a v1 file with
`PagedDatabase` fails without writing any bytes.

## Module map

```
src/
├── lib.rs              Public crate surface (re-exports)
├── main.rs             shrimp-cli (v1 only)
├── config/             Durability (+ DatabaseConfig)
├── error/              Typed thiserror errors
├── engine/
│   ├── database.rs     v1 Database API
│   └── paged.rs        PagedDatabase API (Stage J)
├── index/              HashMap key → RecordPosition (v1)
└── storage/
    ├── backend.rs      OsBackend + MemBackend (tests)
    ├── file.rs         DatabaseFile (v1 append path)
    ├── record.rs       OpType, Record, RecordPosition
    ├── codec.rs        v1 header + record encode/decode
    ├── recovery.rs     v1 open-time scan / tail truncate
    └── page/           Phase 2 substrate (see below)
        ├── format, header, id, types, superblock
        ├── io, manager, buffer
        ├── btree/, compact
        └── hardening (tests)
```

## v1 data flow (`Database`)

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
  - under `Buffered`, truncate success is enough for the in-process view.
- If truncate or a required rollback sync fails, mark the handle **faulted**
  and refuse further ops.

### Read path (`get` / `scan`)

- Resolve the key in `MemoryIndex`.
- Seek to the stored offset and decode the record (checksum verified again).

### Open path

- Validate `DatabaseConfig`.
- `open_or_create` uses `create_new`, falling back on `AlreadyExists`.
- Validate magic, version, header length, flags, and reserved bytes.
- Sequentially decode records with checked size math.
- Truncate an incomplete trailing record if present, then sync.
- Rebuild the HashMap index (last write wins; tombstones remove keys).

### Close path

- `close` calls `sync_all`.
- Success marks the handle closed; later ops return `Closed`.
- Sync failure leaves the handle open so the caller can retry.
- A faulted handle cannot be closed successfully; reopen after recovery.

## v2 data flow (`PagedDatabase`)

```
Caller
  │
  ▼
PagedDatabase (Mutex<Inner>)
  │
  └─► BTree
        ├─► BufferPool (Clock)
        └─► PageManager
              └─► OsPagedFile (random-access pages)
```

- `put` / `get` / `exists` / `len` go through the B+Tree.
- `flush` / `close` flush dirty frames and sync the file.
- `validate` runs structural checks (tree + free-list overlap).
- Compaction (`compact_btree_*`) exists under `storage::page` but is **not**
  part of the `PagedDatabase` public façade in 2.0.0.
- `Synchronous` syncs after confirmed page mutations; it does **not** make a
  multi-page split atomic. There is no WAL.

Details: [`PAGED_DATABASE.md`](PAGED_DATABASE.md), [`BTREE.md`](BTREE.md),
[`COMPACTION.md`](COMPACTION.md).

## Concurrency model

Both façades serialize work with `std::sync::Mutex` (plus the B+Tree's own
lock). Concurrent threads in one process are supported.

Unsupported: multiple OS processes writing the same file.

## Durability (honest limits)

| Policy | Behavior |
| --- | --- |
| `Buffered` | OS page cache; call `flush` for a coarser sync point |
| `Synchronous` | `sync_data` after each confirmed mutation path |

Neither policy is absolute protection against lying firmware or media failure.
Paged splits remain non-atomic across pages without a WAL.

## Intentionally deferred

| Concern | Phase |
| --- | --- |
| Delete / scan on `PagedDatabase`; public compact | 2 (remaining) |
| Compaction / GC of append-only v1 log | 2 (remaining) |
| Auto-migrate v1 → paged | not planned |
| WAL + transactions | 3 |
| Network server / Seahorse | 4 |

## Error philosophy

Recoverable incomplete tails (v1) are truncated. Mid-file corruption, bad magic,
bad checksums, unsupported versions, and failed rollbacks return typed errors.
Rollback failures put the live v1 handle into `Faulted` instead of pretending
the index and file still match.
