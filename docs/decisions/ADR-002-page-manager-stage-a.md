# ADR-002: Paged format substrate (Stage A)

- Status: Accepted
- Date: 2026-12-03

## Context

Phase 2 needs a fixed-size page frame before Superblock I/O, free list, or
PageManager exist. The append-only v1 KV backend must stay untouched.

## Decision

Introduce `storage::page` with:

- Magic `SHRPAGE\0`, format version 2, page size fixed at 4096 for v2.0
- `PageId(u32)`, `PageType` { Superblock=1, Free=2, RawData=3 }
- 16-byte page header and CRC32 over the full frame excluding the checksum
  field (hashed as four zero bytes)

Do **not** implement Superblock persistence, PageManager, random-access I/O, or
free list in Stage A.

## Consequences

- Phase 1 tests and on-disk v1 files remain unchanged.
- Later stages build on these primitives without revisiting the CRC rule.
- Dual Superblock was deferred (single Superblock on page 0 in v2.0).

## Stage B follow-up

Superblock payload lives in page 0 after the common header. `Superblock::create_file`
writes a single sealed page and `sync_all`s; `load_from_file` validates CRC, magic,
version, page_size=4096, flags/reserved zeros. No PageManager yet.

## Stage C follow-up

`storage::page::io::PagedIo` provides exact `read_at` / `write_at`, `set_len`, and
sync on a random-access file (`OsPagedFile`). It does not share types with the v1
`IoBackend` append path.

## Stage D follow-up

`PageManager` owns Superblock updates, LIFO free list (unlink Superblock-first on
allocate), RawData payloads, conservative RawData orphan reconcile, mandatory
free-list validation on open, and Faulted on uncertain durable failures.

## Stage E follow-up

`BufferPool` sits on top of `PageManager` (no duplicated CRC/free-list logic).
Frames cache RawData payloads only. Eviction is **Clock** (second-chance): cheap
under a single mutex, approximates LRU without a recency linked list, and skips
pinned frames. Dirty victims flush via `PageManager::write_payload` before
reuse. I/O failures that fault the manager also fault the pool; failed flushes
keep `dirty=true` so a retry can rewrite.

## Stage F follow-up

Persistent **B+Tree** (values in leaves only) uses only existing BufferPool /
PageManager APIs. Catalog page (`SHRBTR`) stores root, height, slot config;
file helpers place it at page 1 on a fresh file (Superblock unchanged).

**Crash consistency:** no WAL. Multi-page splits are not atomic. Write order is
sibling → updated nodes → catalog on root change, then `flush_all`. A crash
mid-split may orphan a page or drop an in-flight key; `validate` detects many
structural faults but does not repair. Not ACID.

## Stage G follow-up

Paged compaction is **rewrite-to-new-file** (optional `rename`), not in-place.
Live set = B+Tree-reachable RawData; free-list pages omitted; unreachable
RawData orphans dropped. PageIds remapped (catalog forced to page 1); destination
free list empty. Crash during rewrite leaves the source file intact; only the
final `rename` swaps the directory entry. See `docs/COMPACTION.md`.

`PageManager` gained read-only helpers `free_list_pages`, `free_list_head`, and
`page_type` (no change to allocate/free crash order).

## Stage H follow-up

Hardening: B+Tree split order is sibling → parent link → truncate (so in-process
failure after sibling does not drop existing keys); in-memory catalog rolls back
on failed `insert`; `entry_count`/`pin_count`/`height` use checked adds;
`flush_all` re-dirties frames if final sync fails; compaction holds the tree
mutex; `validate` checks free-list ∩ reachable. Stress/property/I/O-fault tests
added. Crash without WAL remains non-atomic.

## Stage I follow-up

Criterion bench `paged_storage` plus `examples/bench_oneshot.rs`. Results and
methodology in `docs/BENCHMARKS.md`. No on-disk format changes.

## Stage J follow-up

`PagedDatabase` / `PagedDatabaseConfig` expose create/open/`put`/`get`/`exists`
on the paged stack. Separate from v1 `Database`. `open`/`open_or_create` reject
`SHRIMPSQ` via read-only magic peek (no migration, no byte changes). Durability
docs state Synchronous does not atomicize multi-page splits. See
`docs/PAGED_DATABASE.md`.

## Stage K follow-up

Release preparation for crate `2.0.0`: public API / docs audit, complete usage
examples, changelog and release notes, CI doc step, platform notes. No WAL,
SQL, Seahorse, auto-migration, or new engine features.

## References

- Final architecture review (Revision 2 + orphan/free-list decisions)
- `docs/ROADMAP.md` Phase 2
- `docs/BTREE.md`
- `docs/COMPACTION.md`