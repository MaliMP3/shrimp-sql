# PagedDatabase (Stage J)

API pública do motor **paginado** (`SHRPAGE`), separada do KV append-only v1
(`Database` / `SHRIMPSQ`).

## Superfície

- `PagedDatabase::create` / `open` / `open_or_create` (+ `*_with_config`)
- `put` / `get` / `exists` / `len` / `is_empty`
- `flush` / `validate` / `close` / `path`
- Config: `PagedDatabaseConfig { durability, pool_frames, btree }`
  - `btree` aplica-se só no **create**; no open vem do catalog

`compact` permanece em `storage::page::compact` (fora desta API).

## Compatibilidade v1

- Abrir um ficheiro `SHRIMPSQ` com `PagedDatabase` devolve `InvalidHeader`.
- A deteção usa `File::open` **read-only** e lê
  `PAGE_HEADER_LEN + len(SHRPAGE)` bytes: magic v1 em offset 0, magic paged no
  payload do Superblock (após o header de página de 16 bytes).
- Não há migração automática; em rejeição de v1 **nenhum** byte é escrito.

## Durabilidade

| Política | Comportamento |
| --- | --- |
| `Buffered` | OS page cache; use `flush` para sync mais grosso |
| `Synchronous` | sync após mutações confirmadas no PageManager / `flush_all` |

Nenhuma das duas torna um **split multi-página** atómico. Sem WAL: crash a
meio de `put` pode deixar órfã ou perder a chave em voo. `close` espelha o v1:
flush/sync com sucesso → marca fechado; falha → handle continua aberto.

## Close

Igual a `Database::close` (`&self`):

1. já fechado → `Ok(())`
2. `flush` / sync
3. sucesso → `closed = true`
4. erro → não marca fechado; devolve o erro (sem `mem::forget` / panic)

## Exemplos

Ver [`examples/paged_database_usage.rs`](../examples/paged_database_usage.rs).
