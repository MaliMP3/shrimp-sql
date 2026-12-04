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
- API pública `PagedDatabase` / `PagedDatabaseConfig` (`put` / `get` / `compact` / …).
- `CompactReport` re-exportado no crate root.
- CLI `shrimp-cli paged …` para `PagedDatabase` (v1 continua nos comandos sem prefixo).
- Módulo `query`: lexer/parser/AST da linguagem ShrimpSQL (`BRINGME`, …);
  ver `docs/QUERY_LANGUAGE_SPEC.md` (sem executor nesta etapa).
- Análise semântica (`query::semantic`): `Catalog` / `MemoryCatalog`,
  resolução de nomes com `TableId`/`ColumnId`, tipos, `COUNT`, `GROUP BY`;
  erros `Error::Semantic`. Catálogo lógico separado do catalog B+Tree.
- Logical planner (`query::planner`): `LogicalPlan` (Scan/Join/Filter/
  Aggregate/Project/Distinct/Sort/Offset/Limit), D-sort condicional,
  `Error::Plan`. Sem physical planner/executor.
- `BTree::scan_prefix` / `PagedDatabase::scan_prefix` (Etapa 4a): leitura
  ordenada por prefixo via folhas + `right_sibling`. Sem delete.
- Módulo `relational` (Etapa 4b): `Value`, `ColumnType`, schemas, `Row`,
  encode/decode versionado com null bitmap; `Error::Relational`.
- `PersistentCatalog` (Etapa 4c): schemas no keyspace `\0SHRREL\x01` via
  put/get/scan_prefix; implementa `query::Catalog`; IDs estáveis.
- `RelationStore` (Etapa 4d): `insert_row` / `get_row`, `RowId` monotónico
  por tabela (contador avançado antes do put da linha; sem atomicidade).
- `TableScan` (Etapa 4e): `scan_table` via `scan_prefix` (materializa em
  memória); ordem por `RowId`. Sem delete/executor.
- Integração query pipeline (Etapa 4f): `PersistentCatalog` como `Catalog`
  em `analyze`/`plan` após reopen; testes de aliases, `*`, tipos, joins;
  `MemoryCatalog` sem regressão. Sem executor.
- Execute primitives (Etapa 5a): `Tuple` / `TupleSchema` / `ColumnBinding`,
  `eval` de `AnalyzedExpr` com lógica tri-valorada, `Error::Execute`.
  Sem physical planner/operators.
- Physical planner (Etapa 5b): `PhysicalPlan` + `lower(LogicalPlan)`
  (SeqScan, NestedLoopJoin, HashAggregate, …). Sem execução nem storage.
- Executor básico (Etapa 5c): `ExecutionContext` + `execute` para SeqScan,
  Filter, Project, Offset, Limit sobre `RelationStore` (materializado).
- Sort / Distinct (Etapa 5d): sort estável (NULLS LAST ASC / NULLS FIRST DESC;
  floats via `total_cmp`); Distinct com `ValueKey` (`+0`/`-0` e NaNs iguais).
- HashAggregate (Etapa 5e): `COUNT(*)` / `COUNT(expr)`, GROUP BY multi-chave,
  HAVING via Filter; `ValueKey` nas chaves; agregados no `TupleSchema`.
- NestedLoopJoin (Etapa 5f): INNER / CROSS / LEFT / RIGHT; ON só `TRUE`;
  NULL-pad em outer joins; schema/bindings combinados; self-join rejeitado.
- `run_bringme` (Etapa 5g): API pública end-to-end
  parse→analyze→plan→lower→execute; `ExecuteOutput.columns` com nomes/tipos.
- Shell interativo (Etapa 6a): `shrimp-cli shell [path]` / `cargo run -- shell`;
  `CONNECT` / `HELP` / `CLEAR` / `EXIT`; `BRINGME` multilinha via `run_bringme`.
- `HATCH TABLE` / `ADD INTO` (literais) em `run_sql` + shell; playbook
  `examples/shell_playbook.shrimp`.
- `UPDATE` / `FISH OUT` / `SINK TABLE` em `run_sql` + shell: delete na B+Tree /
  `PagedDatabase`, `RelationStore::update_row` / `delete_row`,
  `PersistentCatalog::drop_table`.
- Documentação: `docs/ARCHITECTURE.md`, `docs/QUERY_LANGUAGE_SPEC.md`,
  `docs/decisions/`.
- Exemplos `database_usage` e `paged_database_usage`.
- Benches Criterion `paged_storage` e exemplo `bench_oneshot`.
- Matriz CI Linux / Windows / macOS (fmt, clippy, test, doc, release).

### Changed

- Versão da crate: `0.1.0` → `2.0.0` (major: nova superfície pública e segundo
  formato on-disk).
- README / ARCHITECTURE alinhados ao que está implementado.
- `rust-version = "1.85"` (edition 2024).

### Compatibility

- Formato e assinaturas da API v1 (`Database`, `SHRIMPSQ`) **não** mudam.
- Abrir um arquivo v1 com `PagedDatabase` falha com `InvalidHeader` e **não**
  altera bytes.
### Limitations (unchanged intent)

- Sem atomicidade multi-página / WAL (`compact` é rewrite+rename, não transação).
- Delete na B+Tree remove a entrada da folha; sem merge/rebalance de nós.
- Sem compactação do log append-only v1.
- Sem escrita multi-processo no mesmo arquivo.

## [0.1.0] - 2025

Foundation Phase 1: append-only KV, recovery de cauda incompleta, CLI,
hardening básico e documentação inicial.
