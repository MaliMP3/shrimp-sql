# ShrimpSQL Roadmap

## Phase 1 - Foundation (done)

- [x] Physical database file with versioned binary header
- [x] Append-only Put / Delete records with CRC-32
- [x] CRUD key-value API (`set`, `get`, `delete`, `exists`, `scan`, `flush`)
- [x] In-memory HashMap index rebuilt on open
- [x] Persistence across process restart
- [x] Incomplete-tail recovery via truncation
- [x] Explicit errors for corrupt / incompatible files
- [x] Single-process concurrency via `Mutex`
- [x] Development CLI (`shrimp-cli`)
- [x] Automated tests and technical documentation
- [x] Hardening: rollback + faulted state, header flags/reserved checks,
      checked size math, config validation, deterministic I/O fault tests, CI
      matrix (Linux / Windows / macOS)

## Phase 2 - Storage Engine

- [x] Stage A: page constants, `PageId`, `PageType`, header codec, CRC32
- [x] Stage B: Superblock encode/decode + create/load page-0 file
- [x] Stage C: random-access `PagedIo` (`OsPagedFile`) independent of v1
- [x] Stage D: `PageManager` (allocate/free/read/write, free list, open recovery)
- [x] Stage E: `BufferPool` (Clock eviction, pin/unpin, dirty flush)
- [x] Stage F: persistent B+Tree (`get`/`insert`/split/validate; no WAL)
- [x] Stage G: paged compaction (rewrite + rename; drop free/orphans)
- [x] Stage H: hardening / stress / fault-injection / property tests
- [x] Stage I: Criterion benches + oneshot perf notes (`docs/BENCHMARKS.md`)
- [x] Stage J: `PagedDatabase` API over B+Tree (parallel to v1 `Database`)
- [x] Stage K: release prep for crate `2.0.0` (audit, examples, docs, changelog;
      no new engine features)
- [ ] Compaction of append-only v1 log / superseded records
- [ ] Delete / scan on paged API; optional public compact
- [ ] Pluggable storage strategies / KV-on-pages (not replacing v1 silently)

## Phase 3 - Reliability

- Structured write-ahead log (WAL)
- Checkpoints
- Multi-operation recovery
- Transactions
- Clearer durability and isolation guarantees (still not "ACID complete"
  until explicitly designed and tested)

## Phase 4 - Server

- Stable Rust API for embedders
- Connection handling
- Wire protocol
- Integration points for the Seahorse query language

## Phase 5 - Advanced Database

- Query / scan optimizations
- Advanced concurrency control
- Metrics and observability
- Broader benchmark suites
- Optional replication prototypes

## Phase 6 - Distributed System

- Multi-instance deployment
- Replication protocols
- Consistency models
- Distributed recovery

## Out of scope for this repository

- Seahorse language implementation
- Shrimp Studio UI
- Embedding PostgreSQL, SQLite, RocksDB, or similar as the storage engine
