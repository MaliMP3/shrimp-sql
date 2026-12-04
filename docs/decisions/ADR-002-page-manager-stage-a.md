# ADR-002: Substrato do formato paginado (Stage A+)

- Status: Accepted
- Date: 2026-12-03

## Contexto

A Phase 2 precisa de um page frame de tamanho fixo antes de Superblock I/O,
free list ou PageManager. O backend KV append-only v1 precisa continuar
intocado.

## Decisão

Introduzir `storage::page` com:

- Magic `SHRPAGE\0`, format version 2, page size fixo em 4096 para v2.0
- `PageId(u32)`, `PageType` { Superblock=1, Free=2, RawData=3 }
- Header de página de 16 bytes e CRC32 sobre o frame inteiro excluindo o
  campo de checksum (hasheado como quatro bytes zero)

**Não** implementar Superblock persistente, PageManager, I/O random-access
ou free list no Stage A.

## Consequências

- Testes da Phase 1 e arquivos on-disk v1 permanecem inalterados.
- Stages seguintes constroem em cima dessas primitivas sem revisitar a regra
  de CRC.
- Dual Superblock ficou adiado (um único Superblock na página 0 em v2.0).

## Follow-ups (Stages B–K)

Resumo do que foi construído em cima desta decisão:

| Stage | Entrega |
| --- | --- |
| B | Superblock na página 0; `create_file` / `load_from_file` |
| C | `PagedIo` / `OsPagedFile` (`read_at` / `write_at`, sync) |
| D | `PageManager` (free list LIFO, RawData, Faulted em falha dura) |
| E | `BufferPool` (eviction Clock; só payloads RawData) |
| F | B+Tree persistente (valores só em folhas); sem WAL; splits multi-página não atômicos |
| G | Compactação rewrite-to-new-file (temp + `rename`); free-list vazia no destino |
| H | Hardening de ordem de split, rollback de catalog, validate free-list ∩ reachable |
| I | Benches Criterion (`paged_storage`) + `examples/bench_oneshot.rs` |
| J | Facade `PagedDatabase` / `PagedDatabaseConfig`; rejeita `SHRIMPSQ` no open |
| K | Preparação de release `2.0.0` (docs, exemplos, CI) |

Crash consistency continua sem WAL: write order sibling → nós atualizados →
catalog em mudança de root, depois `flush_all`. Crash no meio de split pode
orfanar página ou perder chave in-flight; `validate` detecta muitos faults
estruturais, mas não repara. Não é ACID.

`Synchronous` synca após mutações de página confirmadas; **não** atomiciza
splits multi-página. Sem migração automática v1 → paged.

## Referências

- `README.md`
- `docs/ARCHITECTURE.md`
