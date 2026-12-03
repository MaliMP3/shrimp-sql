# ShrimpSQL

Um database engine escrito do zero em Rust.

Não é um wrapper em cima do SQLite. Não é um cliente de Postgres. É o nosso próprio motor de armazenamento: ficheiro binário no disco, índice, recuperação depois que o processo morre.

Este repositório é o core do engine (armazenamento + índice + CLI). Uma UI de administração será desenvolvida em breve.

**Release atual:** `2.0.0` (Phase 1 estável + Phase 2 até Stage J). Ver [`CHANGELOG.md`](CHANGELOG.md) e [`docs/RELEASE_v2.0.0.md`](docs/RELEASE_v2.0.0.md).

---

## Como rodar (Windows, macOS, Linux)

Funciona igual nos três: terminal + Rust + este repositório. Não precisa de Docker, Postgres nem SQLite.

### 1. Instalar o Rust

Abra um terminal:

- **Windows:** PowerShell ou Terminal (Winget/cmd também serve)
- **macOS:** Terminal (App Store / Spotlight)
- **Linux:** o terminal da sua distro

Instale com [rustup](https://rustup.rs/):

```bash
# Windows (PowerShell)
irm https://win.rustup.rs | iex

# macOS / Linux
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Feche e abra o terminal de novo, depois confira:

```bash
rustc --version
cargo --version
```

Precisa de Rust recente (edition 2024; mínimo `1.85`). Se já tiver Rust antigo: `rustup update`.

No Windows, se o build reclamar de linker, instale as "Build Tools for Visual Studio" com o workload de C++.

### 2. Clonar e entrar na pasta

```bash
git clone https://github.com/MaliMP3/shrimp-sql.git
cd shrimp-sql
```

### 3. Compilar e testar

```bash
cargo build
cargo test
```

Build otimizado (opcional):

```bash
cargo build --release
```

### 4. Usar a CLI (`shrimp-cli`)

É um key-value (chave → valor), não SQL com tabelas. A CLI fala UTF-8.

Tela de boas-vindas (mascote em pixel art no terminal):

```bash
cargo run --bin shrimp-cli -- welcome
```

Crie a pasta de dados e o ficheiro:

```bash
mkdir data
cargo run --bin shrimp-cli -- init ./data/shrimp.db
```

Inserir camarões (chave no “espaço” `camaroes:`):

```bash
cargo run --bin shrimp-cli -- set ./data/shrimp.db camaroes:sete-barbas "camarão sete-barbas"
cargo run --bin shrimp-cli -- set ./data/shrimp.db camaroes:pistola "camarão pistola"
cargo run --bin shrimp-cli -- set ./data/shrimp.db camaroes:carabineiro "camarão carabineiro"
```

Ler um camarão:

```bash
cargo run --bin shrimp-cli -- get ./data/shrimp.db camaroes:sete-barbas
```

Listar todos:

```bash
cargo run --bin shrimp-cli -- scan ./data/shrimp.db
```

Editar (mesmo `set` na mesma chave):

```bash
cargo run --bin shrimp-cli -- set ./data/shrimp.db camaroes:pistola "camarão pistola (fresco)"
cargo run --bin shrimp-cli -- get ./data/shrimp.db camaroes:pistola
```

Ver se existe / apagar:

```bash
cargo run --bin shrimp-cli -- exists ./data/shrimp.db camaroes:carabineiro
cargo run --bin shrimp-cli -- delete ./data/shrimp.db camaroes:carabineiro
cargo run --bin shrimp-cli -- scan ./data/shrimp.db
```

Ajuda:

```bash
cargo run --bin shrimp-cli -- help
```

Se já compilou em release, o binário fica em `target/release/shrimp-cli` (no Windows: `target\release\shrimp-cli.exe`). Exemplo:

```bash
./target/release/shrimp-cli scan ./data/shrimp.db
```

### 5. Exemplos em Rust (opcional)

```bash
cargo run --example basic_usage
cargo run --example database_usage
cargo run --example paged_database_usage
```

---

## O que existe hoje

Duas APIs públicas, com formatos **incompatíveis** e **sem migração automática**:

| API | Formato | Modelo |
| --- | --- | --- |
| `Database` | `SHRIMPSQ` (v1) | log append-only + `HashMap` em memória |
| `PagedDatabase` | `SHRPAGE` (paged) | páginas 4 KiB + BufferPool + B+Tree |

### Database (v1)

Você abre um ficheiro `.db`, grava bytes, fecha o processo, abre de novo e os dados continuam lá. Updates não reescrevem o registro antigo: um novo registro vai para o fim do arquivo e o índice aponta para a versão mais recente. Delete grava um tombstone.

O formato é binário (little-endian), com header versionado e CRC-32 em cada record. JSON não entra no caminho quente.

```
shrimp.db
┌────────────────────┐
│ header (32 bytes)  │  magic SHRIMPSQ + versão
├────────────────────┤
│ record             │  put / delete
├────────────────────┤
│ …                  │
└────────────────────┘
```

No open, o engine valida o header, percorre os records, confere tamanho (aritmética checked) e checksum, reconstrói o `HashMap`, e se a cauda estiver incompleta trunca só essa cauda e sincroniza. Corrupção no meio do ficheiro falha de forma explícita.

Na escrita, o índice só muda depois do append (e do `sync_data`, se a política for `Synchronous`). Se a gravação falhar, o arquivo faz `truncate` para o tamanho anterior. Em `Synchronous`, esse truncate também é seguido de `sync_data`. Se o truncate ou o sync obrigatório do rollback falhar, o handle entra em `Faulted`.

### PagedDatabase (Phase 2)

`put` / `get` sobre B+Tree persistente. Abrir um `.db` v1 com `PagedDatabase` falha sem migrar nem alterar bytes. Sem WAL/transações: splits multi-página **não** são atómicos. Compactação existe em `storage::page` mas **não** na API pública de `PagedDatabase` nesta release. Detalhes: [`docs/PAGED_DATABASE.md`](docs/PAGED_DATABASE.md), [`docs/BTREE.md`](docs/BTREE.md), [`docs/COMPACTION.md`](docs/COMPACTION.md).

Ainda não é ACID completo, não tem SQL, não tem WAL estruturado e não tem escrita multi-processo.

---

## Como o código se organiza

```
src/
  engine/     Database (v1) + PagedDatabase (paged)
  storage/    backend v1, recovery, page (PageManager, BufferPool, B+Tree, compact)
  index/      HashMap chave → posição no disco (só v1)
  config/     durabilidade, limites e validate()
  error/      erros tipados com thiserror
```

Crash: B+Tree e compactação **não** são atômicas no meio da operação (sem WAL). A compactação deixa o ficheiro fonte intacto até ao `rename`. Falhas in-process em splits tentam não tornar chaves antigas inalcançáveis.

Detalhes gerais em [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), [`docs/STORAGE_FORMAT.md`](docs/STORAGE_FORMAT.md) e [`docs/API.md`](docs/API.md).

---

## Build e teste

Precisa de Rust stable com suporte a edition 2024 (`rust-version = "1.85"` no `Cargo.toml`).

```bash
cargo build --release
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo doc --no-deps
cargo bench --bench paged_storage -- --noplot   # Criterion (Stage I)
cargo run --release --example bench_oneshot     # medições oneshot auxiliares
cargo run --example database_usage
cargo run --example paged_database_usage
```

Números e metodologia: [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

CI executa fmt, clippy, test, doc e release build em Ubuntu, Windows e macOS (`.github/workflows/ci.yml`). Notas de plataforma: [`docs/PLATFORM.md`](docs/PLATFORM.md).

O binário de diagnóstico se chama `shrimp-cli` (API v1).

---

## API

Tudo trabalha com bytes. Sem amarrar o motor a string ou JSON.

### Database (v1)

```rust
use shrimp_sql::Database;

fn main() -> shrimp_sql::Result<()> {
    let db = Database::open("./data/shrimp.db")?;

    db.set(b"user:1", b"Carlos")?;
    let value = db.get(b"user:1")?;          
    assert!(db.exists(b"user:1")?);

    db.delete(b"user:1")?;
    db.flush()?;
    db.close()?;
    Ok(())
}
```

### Durabilidade

| Política | Comportamento |
| --- | --- |
| `Buffered` (default) | deixa o page cache do OS trabalhar; use `flush` quando quiser um sync mais grosso |
| `Synchronous` | chama `sync_data` depois de cada mutação confirmada |

Nenhuma das duas é blindagem absoluta contra disco mentiroso ou falha física. Em `PagedDatabase`, `Synchronous` **não** torna um split multi-página atómico.

```rust
use shrimp_sql::{Database, DatabaseConfig, Durability};

let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
let db = Database::open_with_config("./data/shrimp.db", cfg)?;
```

### Close e Faulted (v1)

- `close()` faz `sync_all`. Se o sync falhar, o handle continua aberto para retry.
- Se um write falhar e o rollback não puder ser confirmado, o handle fica `Faulted`. Descarte e reabra o arquivo.
- Em `Buffered`, o rollback confirma o truncate na visão do processo, sem forçar sync da restauração.

### PagedDatabase

```rust
use shrimp_sql::{PagedDatabase, PagedDatabaseConfig, Durability};

let db = PagedDatabase::create("./data/paged.db")?;
db.put(b"user:1", b"Ana")?;
assert_eq!(db.get(b"user:1")?, Some(b"Ana".to_vec()));
db.flush()?;
db.close()?;
```

`open_or_create` recusa ficheiros v1. Compactação continua fora desta API. Exemplos: [`examples/database_usage.rs`](examples/database_usage.rs), [`examples/paged_database_usage.rs`](examples/paged_database_usage.rs).

---

## O que ainda não fazemos

- compactação do log append-only v1 (o ficheiro v1 ainda cresce com update/delete)
- `delete` / `scan` na API `PagedDatabase`; compactação pública nessa façade
- WAL e transações
- vários processos escrevendo no mesmo arquivo
- SQL, rede, replicação
- migração automática v1 → paged

Open v1 é O(n) no histórico do log. Chaves e valores vazios são permitidos; o teto default é 16 MiB por lado (`0` = só vazio). Prefixos com tamanhos acima do máximo configurado são tratados como corrupção, mesmo na cauda (limitação do formato v1; ver storage docs).

O mapa das próximas fases está em [`docs/ROADMAP.md`](docs/ROADMAP.md). Decisões: [`docs/decisions/ADR-001-storage-design.md`](docs/decisions/ADR-001-storage-design.md), [`docs/decisions/ADR-002-page-manager-stage-a.md`](docs/decisions/ADR-002-page-manager-stage-a.md).

---

## Stack

Rust stable · edition 2024 · `thiserror` · `crc32fast` · `tempfile` / `criterion` (dev)

Nada de RocksDB, SQLite, Postgres ou ORM por baixo. `unsafe` continua proibido.

---

## License

MIT. Ver [`LICENSE`](LICENSE).
