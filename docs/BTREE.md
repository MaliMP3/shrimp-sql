# B+Tree index (Phase 2, Stage F)

Índice persistente sobre páginas `RawData`, usando só as APIs públicas de
`BufferPool` e `PageManager`. Não substitui o KV append-only v1.

## Layout

- **Catalog** (`SHRBTR\0\0`): root, height, `max_key_len` / `max_val_len`,
  `entry_count`. Em arquivos criados por `BTree::create_file`, fica na página 1.
- **Nós** (`BTND`): leaf (chaves + valores) ou internal (separadores + filhos).
  Slots de tamanho fixo derivados da config; capacidade mínima 2 por nó.

## API (resumo)

`create` / `open` (catalog page explícito), `create_file` / `open_file`,
`get`, `insert` (insert ou update), `flush`, `validate`.

## Garantias e limites de crash

| Situação | Comportamento |
| --- | --- |
| `insert` retornou `Ok` e `flush_all` concluiu sob a durabilidade do manager | Árvore deve reabrir e `validate` |
| Crash no meio de um split (várias páginas dirty) | Sem WAL: órfã possível; chave em voo pode faltar; `validate` pode falhar |
| Falha **in-process** após irmão, antes do link do pai | Nó original **não** é truncado; chaves antigas continuam acessíveis |
| Corrupção de magic/ordem/filhos | `open`/`validate`/`get` falham com `CorruptBTree` |
| Transações / rollback / delete | Não implementados |

Ordem in-process num split: irmão novo → link no pai/raiz → truncar nó
original → catalog → `flush_all`. Eviction do BufferPool ainda pode tornar
páginas dirty duráveis fora dessa ordem.

## Concorrência

Um `Mutex` serializa operações lógicas da árvore; o pool tem o próprio mutex.
Inserções concorrentes de threads distintas são suportadas via `Arc<BTree>`,
não escrita multi-processo no mesmo arquivo.

## Compaction

Páginas Free e RawData órfãs podem ser removidas com reescrita densa
(`compact_btree_to` / `compact_btree_file`). Ver [`COMPACTION.md`](COMPACTION.md).
