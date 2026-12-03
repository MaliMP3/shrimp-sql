# Changelog

Formato baseado em [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Versionamento semântico para a crate Rust.

## [2.0.0] - 2026-12-03

Release de preparação da Phase 2 (Stages A–J) em paralelo com a API v1 estável.
Sem WAL, sem SQL, sem Seahorse, sem migração automática v1 → paged.

### Added

- Formato paginado `SHRPAGE` (páginas 4 KiB, Superblock, CRC de frame).
- `PageManager`, `BufferPool` (Clock), B+Tree persistente, compactação por
  reescrita + `rename`.
- API pública `PagedDatabase` / `PagedDatabaseConfig` (`put` / `get` / …).
- Documentação: `docs/BTREE.md`, `COMPACTION.md`, `PAGED_DATABASE.md`,
  `BENCHMARKS.md`, `API.md`, `PLATFORM.md`, `RELEASE_v2.0.0.md`.
- Exemplos `database_usage` e `paged_database_usage`.
- Benches Criterion `paged_storage` e exemplo `bench_oneshot`.
- Matriz CI Linux / Windows / macOS (fmt, clippy, test, doc, release).

### Changed

- Versão da crate: `0.1.0` → `2.0.0` (major: nova superfície pública e segundo
  formato on-disk).
- README / ARCHITECTURE / ROADMAP alinhados ao que está implementado.
- `rust-version = "1.85"` (edition 2024).

### Compatibility

- Formato e assinaturas da API v1 (`Database`, `SHRIMPSQ`) **não** mudam.
- Abrir um ficheiro v1 com `PagedDatabase` falha com `InvalidHeader` e **não**
  altera bytes.
- `compact` permanece fora da façade `PagedDatabase`.

### Limitations (unchanged intent)

- Sem atomicidade multi-página / WAL.
- Sem `delete` / `scan` em `PagedDatabase`.
- Sem compactação do log append-only v1.
- Sem escrita multi-processo no mesmo ficheiro.

## [0.1.0] - 2025

Foundation Phase 1: append-only KV, recovery de cauda incompleta, CLI,
hardening básico e documentação inicial.
