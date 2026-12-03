# Superfície de API pública (crate 2.0.0)

Re-exports estáveis em `shrimp_sql`:

| Item | Papel |
| --- | --- |
| `Database` | Façade KV append-only (formato `SHRIMPSQ`) |
| `DatabaseConfig` | Limites + durabilidade do v1 |
| `PagedDatabase` | Façade KV paginada (formato `SHRPAGE`) |
| `PagedDatabaseConfig` | Durabilidade, `pool_frames`, `BTreeConfig` (create) |
| `BTreeConfig` | Capacidade de slots da B+Tree |
| `Durability` | `Buffered` \| `Synchronous` |
| `Error` / `Result` | Erros tipados |

## Database (v1)

`open` / `open_with_config` · `set` · `get` · `exists` · `delete` · `scan` ·
`flush` · `path` · `len` · `is_empty` · `close`

CLI `shrimp-cli` usa apenas esta façade.

## PagedDatabase

`create` / `create_with_config` · `open` / `open_with_config` ·
`open_or_create` / `open_or_create_with_config` · `put` · `get` · `exists` ·
`len` · `is_empty` · `path` · `flush` · `validate` · `close`

Não expõe: `delete`, `scan`, `compact`.

## Módulos internos expostos

`config`, `engine`, `error`, `index` e `storage` (incluindo `storage::page`)
permanecem `pub` para testes, benches e evolução controlada. A superfície
**recomendada** a embedders é a tabela de re-exports acima. APIs de compactação
(`compact_btree_to`, `compact_btree_file`) e tipos de página são estáveis o
suficiente para uso avançado, mas não fazem parte do contrato mínimo do
`PagedDatabase`.

## Compatibilidade de formatos

- Ficheiros v1 abertos com `PagedDatabase` → `Error::InvalidHeader` (leitura
  only; zero bytes alterados).
- Ficheiros paged abertos com `Database` → falha de header v1.
- Sem migração automática nesta release (e não planeada no roadmap curto).
