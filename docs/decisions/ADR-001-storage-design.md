# ADR-001: Append-only log with HashMap index

- Status: Accepted (still in force after Phase 1 hardening)
- Date: 2026-12-02
- Updated: 2026-12-02 (hardening clarifications)
- Deciders: ShrimpSQL core engineering

## Context

ShrimpSQL needs a durable, from-scratch storage foundation before pages,
B-Trees, WAL, or a query language exist. The first milestone must:

- persist key/value bytes to a real file
- survive process restart
- recover from torn writes at the end of the file
- remain simple enough to test thoroughly

## Decision

Use an append-only binary log plus an in-memory `HashMap` index:

- Every `set` or `delete` appends a new record; old bytes are never overwritten.
- Deletes are recorded as tombstones (`op = Delete`).
- On open, the engine scans the file, validates checksums, and rebuilds the
  HashMap so each key points at its latest live record.
- Incomplete records at EOF are truncated; mid-file corruption fails open.

Hardening did not replace this model. It tightened rollback, header validation,
recovery classification, and fault handling around the same design.

## Recovery classification (v1)

- Incomplete tail: well-formed prefix within configured maxima, but not enough
  trailing bytes for the declared body + CRC.
- Corruption: bad opcode, delete invariant break, lengths above maxima, size
  overflow, or checksum mismatch when all bytes are present.

Limitation: a torn write that leaves a full prefix with absurd lengths above
the configured max is reported as corruption. A later format version could add
stronger framing if we need a safer distinction.

## Consequences

### Positive

- Simple crash model: torn writes only affect the tail.
- Easy to reason about and to fuzz with partial files.
- Clear separation between physical layout and logical index.
- Natural path toward compaction and secondary indexes later.

### Negative

- File grows forever until compaction exists (Phase 2).
- Open cost is O(n) in number of historical records.
- HashMap is memory-resident and unordered; large key spaces need a disk
  index later.
- No multi-process writers.

## Alternatives considered

| Alternative | Why not now |
| --- | --- |
| Update-in-place records | Harder torn-write recovery; more complex free-space management |
| JSON / text log | Violates binary storage requirement; slower and ambiguous |
| Embed SQLite / RocksDB | Conflicts with building our own storage |
| B-Tree from day one | Correct long-term, but delays a working durable MVP |

## References

- `docs/STORAGE_FORMAT.md`
- `docs/ARCHITECTURE.md`
- `docs/ROADMAP.md`