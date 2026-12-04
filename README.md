# ShrimpSQL

Motor de banco de dados escrito do zero em Rust (edition 2024, `rust-version 1.85`).

Não é wrapper de SQLite, Postgres ou RocksDB. Há dois formatos on-disk
incompatíveis, um shell de consultas com sintaxe própria, e uma API Rust
embutível. `unsafe` é proibido.

**Versão:** `2.0.0` · [`CHANGELOG.md`](CHANGELOG.md) · [`LICENSE`](LICENSE) (MIT)

---

## Formatos e APIs

| API | Formato | Modelo | CLI |
| --- | --- | --- | --- |
| `Database` | `SHRIMPSQ` (v1) | log append-only + índice `HashMap` | comandos sem prefixo |
| `PagedDatabase` | `SHRPAGE` (v2) | páginas 4 KiB + BufferPool + B+Tree | `paged …` e `shell` / `gravar` |

Não há migração automática entre v1 e v2. Abrir um arquivo no API errado falha
sem alterar bytes.

---

## Build

```bash
git clone https://github.com/MaliMP3/shrimp-sql.git
cd shrimp-sql
cargo build
cargo test
cargo build --release   # opcional
```

Requisitos: [rustup](https://rustup.rs/), Rust ≥ 1.85. No Windows, Build Tools
com workload C++ se o linker faltar.

Verificação local alinhada à CI:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo doc --no-deps
```

---

## CLI (`shrimp-cli`)

```bash
cargo run -- <comando> …
# ou, após release:
./target/release/shrimp-cli <comando> …
```

### Boas-vindas

```bash
cargo run -- welcome
```

### Key-value v1 (`Database` / `SHRIMPSQ`)

```bash
mkdir -p data
cargo run -- init   ./data/shrimp.db
cargo run -- set    ./data/shrimp.db chave "valor"
cargo run -- get    ./data/shrimp.db chave
cargo run -- exists ./data/shrimp.db chave
cargo run -- delete ./data/shrimp.db chave
cargo run -- scan   ./data/shrimp.db
cargo run -- help
```

### Key-value v2 (`PagedDatabase` / `SHRPAGE`)

```bash
cargo run -- paged init     ./data/ocean.db
cargo run -- paged put      ./data/ocean.db chave "valor"
cargo run -- paged get      ./data/ocean.db chave
cargo run -- paged exists   ./data/ocean.db chave
cargo run -- paged validate ./data/ocean.db
cargo run -- paged compact  ./data/ocean.db
cargo run -- paged help
```

`paged put` grava pares opacos. **Não** cria tabelas relacionais.

### Shell de consultas

```bash
cargo run -- shell
cargo run -- shell ./data/demo.db
```

| Comando do shell | Função |
| --- | --- |
| `CONNECT <caminho>` | abre ou cria um `PagedDatabase` (troca de arquivo na sessão) |
| `TABLES` | lista tabelas do `PersistentCatalog` |
| `HELP` | ajuda |
| `CLEAR` | limpa o terminal (ANSI) |
| `EXIT` / `QUIT` | fecha o banco (se aberto) e sai |

`CONNECT` é meta-comando do shell. `GLUE WITH` (duas palavras) é JOIN na
linguagem.

Statements terminam em `;` e podem ser multilinha. Suportados no shell via
`run_sql`:

- `HATCH TABLE …` (criar tabela)
- `ADD INTO … VALUES …` (inserir literais)
- `UPDATE … SET …` (atualizar; `WHERE` opcional)
- `FISH OUT …` (apagar linhas; `WHERE` opcional)
- `SINK TABLE …` (dropar tabela e linhas)
- `BRINGME …` (consulta)

Ainda não: `RESHAPE TABLE`.

Playbook para colar à mão:
[`examples/shell_playbook.shrimp`](examples/shell_playbook.shrimp).

### Demo automática (`iniciar` / `gravar`)

Roda uma sequência tipada no terminal (countdown 5 s, digita SQL multilinha,
mostra o resultado 4 s, limpa a tela, no fim `welcome`). Serve para o usuário
ver o fluxo sem colar comandos à mão.

```bash
./iniciar
# equivalente:
cargo run -- gravar
cargo run -- iniciar
```

Usa `./data/demo_video.db` (apagado e recriado a cada execução). Tabelas de
exemplo: `oceano` e `aquario` (nomes, tamanho, água doce/salgada, pH). No fim
mostra também `UPDATE`, `FISH OUT` e `SINK TABLE`.

---

## Vocabulário ShrimpSQL ↔ SQL

| ShrimpSQL | SQL tradicional | Estado |
| --- | --- | --- |
| `BRINGME` | `SELECT` | executa |
| `UNIQUE` | `DISTINCT` | executa |
| `FROM` | `FROM` | executa |
| `GLUE WITH` | `JOIN` / `INNER JOIN` | executa (NestedLoopJoin) |
| `INNER GLUE WITH` | `INNER JOIN` | executa |
| `LEFT GLUE WITH` | `LEFT JOIN` | executa |
| `RIGHT GLUE WITH` | `RIGHT JOIN` | executa |
| `CROSS GLUE WITH` | `CROSS JOIN` | executa |
| `ON` | `ON` | executa (só `TRUE` casa) |
| `WHERE` | `WHERE` | executa |
| `GROUP BY` | `GROUP BY` | executa |
| `HAVING` | `HAVING` | executa |
| `SORT BY` | `ORDER BY` | executa |
| `ASC` / `DESC` | `ASC` / `DESC` | executa |
| `OFFSET` / `LIMIT` | `OFFSET` / `LIMIT` | executa |
| `AS` | `AS` | executa |
| `COUNT` | `COUNT` | executa (`COUNT(*)` e `COUNT(expr)`) |
| `HATCH TABLE` | `CREATE TABLE` | executa (`run_sql` / shell) |
| `ADD INTO` | `INSERT INTO` | executa (só literais em `VALUES`) |
| `VALUES` | `VALUES` | executa com `ADD INTO` |
| `UPDATE` / `SET` | `UPDATE` / `SET` | executa (`run_sql` / shell) |
| `FISH OUT` | `DELETE FROM` | executa (`run_sql` / shell) |
| `SINK TABLE` | `DROP TABLE` | executa (`run_sql` / shell) |
| `RESHAPE TABLE` | `ALTER TABLE` | keyword, não implementado |
| `AND` / `OR` / `NOT` | iguais | executa |
| `NULL` / `TRUE` / `FALSE` | iguais | executa |
| `INTEGER` / `FLOAT` / `STRING` / `BOOLEAN` | tipos de coluna | em `HATCH TABLE` |

Tipos de coluna aceitam sinônimos: `INT`; `REAL` / `DOUBLE`; `TEXT` / `VARCHAR`;
`BOOL`.

Regras rápidas:

- Statements terminam com `;`
- Keywords case-insensitive; identificadores unquoted → lowercase
- `CROSS GLUE WITH` não aceita `ON`; os outros JOINs exigem `ON`
- Comentários na linguagem: `--` e `/* … */`

Especificação completa:
[`docs/QUERY_LANGUAGE_SPEC.md`](docs/QUERY_LANGUAGE_SPEC.md).

### Exemplos

```sql
HATCH TABLE oceano (
  id INTEGER NOT NULL,
  nome STRING NOT NULL,
  tamanho_cm FLOAT NULL,
  tipo_agua STRING NOT NULL
);

ADD INTO oceano (id, nome, tamanho_cm, tipo_agua) VALUES
  (1, 'camarao-sete-barbas', 18.0, 'salgada'),
  (2, 'camarao-pistola', 5.5, 'salgada');

BRINGME nome, tamanho_cm
FROM oceano
WHERE tipo_agua = 'salgada'
SORT BY tamanho_cm DESC
LIMIT 10;

BRINGME aquario.nome, oceano.tipo_agua
FROM aquario
GLUE WITH oceano
  ON aquario.oceano_id = oceano.id;

UPDATE oceano SET tamanho_cm = 6.0 WHERE nome = 'camarao-pistola';
FISH OUT aquario WHERE nome = 'camarao-tigre';
SINK TABLE rascunho;
```

---

## Pipeline de query

```
texto → tokenize → parse → analyze → plan → lower → execute → ExecuteOutput
```

API de alto nível:

```rust
use shrimp_sql::query::{run_bringme, run_sql, RunOutput};
use shrimp_sql::relational::load_catalog;

let mut cat = load_catalog(&db)?;
let out = run_sql(
    "BRINGME nome FROM oceano WHERE id = 1;",
    &db,
    &mut cat,
)?;
```

- `run_bringme`: só `BRINGME`
- `run_sql`: `BRINGME`, `HATCH TABLE`, `ADD INTO`, `UPDATE`, `FISH OUT`, `SINK TABLE`
- `ExecuteOutput`: `columns` (nome + tipo), `schema` (bindings), `tuples`

Operadores físicos: SeqScan, Filter, Project, Sort, Distinct, HashAggregate,
NestedLoopJoin, Offset, Limit. Execução materializada em memória. Sem hash
join, sem streaming, sem reordenação de joins.

---

## Camada relacional

Módulo `shrimp_sql::relational` sobre `PagedDatabase`, keyspace reservado
`\0SHRREL\x01`:

| Peça | Função |
| --- | --- |
| `PersistentCatalog` | schemas; implementa `query::Catalog` |
| `create_table` / `HATCH TABLE` | DDL |
| `drop_table` / `SINK TABLE` | DDL (remove schema + linhas) |
| `RelationStore` | `insert_row` / `get_row` / `update_row` / `delete_row` |
| `TableScan` / SeqScan | leitura por `scan_prefix` |

Linhas e schemas precisam caber em `BTreeConfig::max_val_len`. O shell cria
bancos novos com `max_val_len = 512`.

---

## API Rust (resumo)

### v1

```rust
use shrimp_sql::{Database, DatabaseConfig, Durability};

let db = Database::open("./data/shrimp.db")?;
db.set(b"k", b"v")?;
assert_eq!(db.get(b"k")?, Some(b"v".to_vec()));
db.flush()?;
db.close()?;
```

| Durabilidade | Comportamento |
| --- | --- |
| `Buffered` (default) | page cache do OS; `flush` quando quiser sync |
| `Synchronous` | `sync_data` após cada mutação confirmada |

### v2

```rust
use shrimp_sql::PagedDatabase;

let db = PagedDatabase::create("./data/paged.db")?;
db.put(b"k", b"v")?;
db.scan_prefix(b"k")?;
db.compact()?;
db.close()?;
```

Exemplos: `cargo run --example database_usage`, `paged_database_usage`,
`basic_usage`.

---

## Layout do código

```
src/
  engine/      Database + PagedDatabase
  storage/     v1 file/recovery + page (B+Tree, BufferPool, compact)
  index/       HashMap chave → offset (só v1)
  relational/  catálogo + linhas
  query/       lexer → parser → analyze → plan → lower → execute → run_sql
  shell/       REPL (só APIs públicas)
  config/ error/
docs/          arquitetura, spec da linguagem, ADRs
examples/      usos + shell_playbook.shrimp
iniciar        atalho para cargo run -- gravar
```

Documentação técnica adicional:

| Doc | Conteúdo |
| --- | --- |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | visão do sistema (v1 + v2 + query) |
| [`docs/QUERY_LANGUAGE_SPEC.md`](docs/QUERY_LANGUAGE_SPEC.md) | especificação da linguagem |
| [`docs/decisions/`](docs/decisions/) | ADRs de desenho |

---

## Limitações conhecidas

- Sem WAL / transações / escrita multi-processo
- `PagedDatabase::delete` remove a chave na B+Tree (sem merge/rebalance de nós);
  `scan_prefix` existe; não há `scan` full-table estilo v1 na facade KV
- Compactação do log append-only v1 ainda não existe (o arquivo v1 cresce)
- Sem `RESHAPE TABLE` (ALTER)
- Só NestedLoopJoin; self-join com o mesmo `TableId` é rejeitado
- Só agregação `COUNT`; execução materializada
- Sem rede / replicação

---

## Stack

Rust stable · edition 2024 · `thiserror` · `crc32fast` · `image` /
`terminal_size` (banner) · `tempfile` / `criterion` (dev)
