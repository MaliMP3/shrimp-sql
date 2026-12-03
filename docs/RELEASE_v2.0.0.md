# Release notes — ShrimpSQL 2.0.0

## Objetivo

Empacotar a Phase 1 (API v1) e a Phase 2 até Stage J (`PagedDatabase`) numa
crate `2.0.0`, com documentação e exemplos honestos sobre limites. Esta etapa
(Stage K) **não** adiciona WAL, SQL, Seahorse nem migração automática.

## O que entra

- `Database` (formato `SHRIMPSQ`): set/get/delete/exists/scan/flush/close.
- `PagedDatabase` (formato `SHRPAGE`): create/open/open_or_create, put/get,
  exists, len, flush, validate, close.
- Substrate: PageManager, BufferPool, B+Tree, compactação interna.
- CI multi-OS; exemplos `database_usage` e `paged_database_usage`.

## O que não entra

- WAL / transactions / checkpoints
- Delete ou scan na façade paged
- Compactação pública em `PagedDatabase`
- Compactação do log v1
- Migração v1 → paged
- Servidor de rede / Seahorse / Studio

## Checklist de publicação (manual)

Não executado automaticamente nesta etapa:

1. Confirmar `cargo fmt`, `clippy -D warnings`, `cargo test`, `cargo build --release`.
2. Correr exemplos `database_usage` e `paged_database_usage`.
3. Rever `CHANGELOG.md` e este ficheiro.
4. Tag `v2.0.0` e publish (crates.io / GitHub release) quando o maintainer decidir.

## Matriz de testes (local)

| Comando | Papel |
| --- | --- |
| `cargo test` | unit + integration (`database_*`, `paged_*`, recovery, persistence, corruption) + doctest |
| `cargo clippy --all-targets --all-features -- -D warnings` | lint |
| `cargo doc --no-deps` | docs rustdoc |
| `cargo build --release` | binário + lib |

Cobertura: não há pipeline llvm-cov/tarpaulin; a confiança vem da suíte acima e
dos testes de hardening/fault injection no módulo page.

## Breaking vs 0.1.0

- Novo major: novos tipos públicos e segundo formato.
- Utilizadores só de `Database` / ficheiros `SHRIMPSQ` devem continuar a
  funcionar sem alterações de código ou de ficheiro.
- Quem importava caminhos internos de `storage::page` pode ver APIs novas;
  a façade recomendada está em `docs/API.md`.
