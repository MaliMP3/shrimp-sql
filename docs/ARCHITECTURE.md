# Arquitetura do ShrimpSQL

Motor de armazenamento single-process em Rust: key-value (v1 append-only + v2
páginas + B+Tree), keyspace relacional em cima de `PagedDatabase`, pipeline de
query e shell. Sem Seahorse, sem rede, sem escrita multi-processo. Sem WAL.

Dois formatos on-disk independentes (crate `2.0.0`):

| Facade | Magic | Layout | Índice |
| --- | --- | --- | --- |
| [`Database`](../src/engine/database.rs) | `SHRIMPSQ` | log append-only | `HashMap` em memória |
| [`PagedDatabase`](../src/engine/paged.rs) | `SHRPAGE\0` | páginas fixas 4 KiB | B+Tree persistente |

Não há migração automática. Abrir um arquivo v1 com `PagedDatabase` falha sem
escrever bytes.

## Mapa de módulos

```
src/
├── lib.rs              Superfície pública do crate
├── main.rs             shrimp-cli (v1, paged, shell, gravar)
├── config/ error/
├── engine/             Database + PagedDatabase
├── index/              HashMap chave → offset (só v1)
├── query/              tokenize → parse → analyze → plan → lower → execute → run_sql
├── relational/         PersistentCatalog, RelationStore, TableScan
├── shell/              REPL interativo (só APIs públicas)
└── storage/            v1 file/recovery + page (B+Tree, BufferPool, compact)
```

Caminho de query: `tokenize` → `parse` → `analyze` → `plan` → `lower` → `execute`.

- `run_bringme`: só `BRINGME`
- `run_sql`: também `HATCH TABLE`, `ADD INTO` (literais), `UPDATE`, `FISH OUT`,
  `SINK TABLE`

Catálogos: `MemoryCatalog` ou `PersistentCatalog` (keyspace `\0SHRREL\x01`).

Operadores físicos (materializados): SeqScan, Filter, Project, Sort, Distinct,
HashAggregate, NestedLoopJoin, Offset, Limit. JOIN `ON` só casa com `TRUE`.

O `shell` abre/cria `PagedDatabase`, carrega o catálogo, roda statements via
`run_sql` e imprime tabelas. Meta `CONNECT` abre/troca arquivo; `GLUE WITH`
é JOIN na linguagem. CLI `gravar` / `./iniciar` dispara a demo tipada.

## Fluxo v1 (`Database`)

```
Caller
  │
  ▼
Database (Mutex<Inner>)
  │
  ├─► MemoryIndex          (só chaves vivas)
  │
  └─► DatabaseFile
        │
        ▼
      arquivo *.db append-only
      [HEADER][RECORD]…[RECORD]
```

### Escrita (`set` / `delete`)

- Valida tamanhos contra `DatabaseConfig`.
- Codifica um record binário (`Put` ou `Delete`).
- Guarda o length atual do arquivo.
- Faz append do record.
- Se `Durability::Synchronous`, chama `sync_data`.
- Só depois disso atualiza o índice em memória.
- Em falha de append/sync, faz rollback:
  - sempre `truncate` para o length anterior;
  - em `Synchronous`, também `sync_data` da imagem truncada;
  - em `Buffered`, truncate bem-sucedido basta para a visão in-process.
- Se truncate (ou sync obrigatório no rollback) falhar, o handle vai para
  **Faulted** e recusa novas ops.

### Leitura (`get` / `scan`)

- Resolve a chave no `MemoryIndex`.
- Seek no offset guardado e decodifica o record (checksum de novo).

### Open

- Valida `DatabaseConfig`.
- `open_or_create` usa `create_new`, com fallback em `AlreadyExists`.
- Valida magic, versão, header length, flags e bytes reservados.
- Decodifica records em sequência com size math checked.
- Truncate de record incompleto no final, se existir, depois sync.
- Reconstrói o HashMap (última escrita vence; tombstones removem chaves).

### Close

- `close` chama `sync_all`.
- Sucesso marca o handle fechado; ops depois retornam `Closed`.
- Falha de sync deixa o handle aberto para retry.
- Handle Faulted não fecha com sucesso; reabra após recovery.

## Fluxo v2 (`PagedDatabase`)

```
Caller
  │
  ▼
PagedDatabase (Mutex<Inner>)
  │
  └─► BTree
        ├─► BufferPool (Clock)
        └─► PageManager
              └─► OsPagedFile (páginas random-access)
```

- `put` / `get` / `exists` / `len` passam pela B+Tree.
- `flush` / `close` flusham frames dirty e syncam o arquivo.
- `validate` checa estrutura (árvore + overlap com free-list).
- `compact()` na facade reusa `compact_btree_to` (temp + drop handle +
  `rename` + reopen). Helpers low-level ficam em `storage::page`.
- Compactação é rewrite para arquivo novo (não in-place). Conjunto vivo =
  RawData alcançável pela B+Tree; órfãos e free-list ficam de fora.
- `Synchronous` synca após mutações de página confirmadas; **não** torna
  split multi-página atômico. Não há WAL.

## Concorrência

As duas facades serializam com `std::sync::Mutex` (mais o lock interno da
B+Tree). Threads concorrentes no mesmo processo ok.

Não suportado: vários processos OS escrevendo o mesmo arquivo.

## Durabilidade (limites honestos)

| Política | Comportamento |
| --- | --- |
| `Buffered` | page cache do OS; chame `flush` para sync mais grosso |
| `Synchronous` | `sync_data` após cada caminho de mutação confirmado |

Nenhuma política protege de firmware mentiroso ou falha de mídia. Splits
paged continuam não-atômicos entre páginas sem WAL.

## Adiado de propósito

| Assunto | Fase |
| --- | --- |
| `delete` em `PagedDatabase` | 2 (restante) |
| Compactação / GC do log append-only v1 | 2 (restante) |
| `UPDATE` / `FISH OUT` / `SINK` / `RESHAPE` | 2 (restante) |
| Auto-migração v1 → paged | não planejado |
| WAL + transações | 3 |
| Servidor de rede / Seahorse | 4 |

## Filosofia de erro

Tails incompletos recuperáveis (v1) são truncados. Corrupção no meio do
arquivo, magic ruim, checksum ruim, versão não suportada e rollback falho
retornam erros tipados. Falha de rollback coloca o handle v1 vivo em
`Faulted` em vez de fingir que índice e arquivo ainda batem.
