# ShrimpSQL Roadmap

## Phase 1 - Foundation (current)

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

- Page management
- Buffer pool
- B-Tree (or similar) on-disk index
- Compaction / garbage collection of superseded records
- Pluggable storage strategies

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
- Benchmarks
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