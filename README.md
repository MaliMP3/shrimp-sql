# ShrimpSQL

Um database engine escrito do zero em Rust.

Não é um wrapper em cima do SQLite. Não é um cliente de Postgres. É o nosso próprio motor de armazenamento: arquivo binário no disco, índice em memória, recuperação depois que o processo morre.

Faz parte de um ecossistema maior:

| Peça | O que é | Onde mora |
| --- | --- | --- |
| **ShrimpSQL** | o engine | este repo |
| **Seahorse** | a linguagem de consulta | outro repo |
| **Shrimp Studio** | a UI web de administração | outro repo |

Aqui só entra o core. Seahorse e Studio ficam fora.

---

## O que existe hoje

Estamos na **fase 1** (já com hardening): um key-value persistente, append-only.

Você abre um arquivo `.db`, grava bytes, fecha o processo, abre de novo e os dados continuam lá. Updates não reescrevem o registro antigo: um novo registro vai para o fim do arquivo e o índice aponta para a versão mais recente. Delete grava um tombstone.

O formato é binário (little-endian), com header versionado e CRC-32 em cada record. JSON não entra no caminho quente. O header valida magic, versão, flags e bytes reservados.

```
shrimp.db
┌────────────────────┐
│ header (32 bytes)  │  magic SHRIMPSQ + versão
├────────────────────┤
│ record             │  put / delete
├────────────────────┤
│ record             │
├────────────────────┤
│ …                  │
└────────────────────┘
```

No open, o engine:

- valida o header e a versão do formato
- percorre os records sequencialmente
- confere tamanho (com aritmética checked) e checksum antes de confiar no dado
- reconstrói um `HashMap` com a posição do último valor vivo de cada chave
- se a cauda do arquivo estiver pela metade (prefixo válido, corpo incompleto), trunca só essa cauda e sincroniza
- se achar corrupção (checksum ruim, opcode inválido, tamanhos acima do limite com prefixo completo), falha de forma explícita

Na escrita, o índice só muda depois do append (e do `sync_data`, se a política for `Synchronous`). Se a gravação falhar, o arquivo faz `truncate` para o tamanho anterior. Em `Synchronous`, esse truncate também é seguido de `sync_data` antes de o rollback ser considerado ok. Se o truncate ou o sync obrigatório do rollback falhar, o handle entra em `Faulted` e recusa novas operações.

Isso é fundação. Ainda não é ACID completo, não tem SQL, não tem WAL estruturado, não tem B-Tree e não tem escrita multi-processo.

---

## Como o código se organiza

```
src/
  engine/     API pública (Database)
  storage/    backend, arquivo, codec binário, recovery
  index/      HashMap chave → posição no disco
  config/     durabilidade, limites e validate()
  error/      erros tipados com thiserror
```

A ideia é manter o storage desacoplado do índice. Amanhã o HashMap vira B-Tree sem reescrever o formato do arquivo do zero.

Detalhes em [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) e [`docs/STORAGE_FORMAT.md`](docs/STORAGE_FORMAT.md).

---

## Build e teste

Precisa de Rust stable (edition 2024).

```bash
cargo build --release
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
```

CI está configurada para executar essa suíte em Ubuntu, Windows e macOS (ver `.github/workflows/ci.yml`).

O binário de diagnóstico se chama `shrimp-cli`.

---

## API

Tudo trabalha com bytes. Sem amarrar o motor a string ou JSON.

```rust
use shrimp_sql::Database;

fn main() -> shrimp_sql::Result<()> {
    let db = Database::open("./data/shrimp.db")?;

    db.set(b"user:1", b"Carlos")?;
    let value = db.get(b"user:1")?;          // Some(b"Carlos")
    assert!(db.exists(b"user:1")?);

    db.delete(b"user:1")?;
    db.flush()?;
    db.close()?;
    Ok(())
}
```

### Durabilidade

Duas políticas, sem romance:

| Política | Comportamento |
| --- | --- |
| `Buffered` (default) | deixa o page cache do OS trabalhar; use `flush` quando quiser um sync mais grosso |
| `Synchronous` | chama `sync_data` depois de cada append confirmado |

Nenhuma das duas é blindagem absoluta contra disco mentiroso ou falha física. São intenções claras, não milagres.

```rust
use shrimp_sql::{Database, DatabaseConfig, Durability};

let cfg = DatabaseConfig::with_durability(Durability::Synchronous);
let db = Database::open_with_config("./data/shrimp.db", cfg)?;
```

### Close e Faulted

- `close()` faz `sync_all`. Se o sync falhar, o handle continua aberto para retry.
- Se um write falhar e o rollback não puder ser confirmado (truncate falhou, ou o sync pós-truncate falhou em `Synchronous`), o handle fica `Faulted`. Descarte e reabra o arquivo (o open roda recovery de novo).
- Em `Buffered`, o rollback confirma o truncate na visão do processo, sem forçar sync da restauração (mesma honestidade das escritas buffered).

---

## CLI rápida

Útil para testar o engine sem subir o Studio.

A CLI trata chave/valor como texto UTF-8. Bytes inválidos na impressão aparecem com replacement character. Para payload binário exato, use a API Rust.

```bash
cargo run --bin shrimp-cli -- init   ./data/shrimp.db
cargo run --bin shrimp-cli -- set    ./data/shrimp.db user:1 Carlos
cargo run --bin shrimp-cli -- set    ./data/shrimp.db user:2 Ana
cargo run --bin shrimp-cli -- set    ./data/shrimp.db user:3 Miguel
cargo run --bin shrimp-cli -- get    ./data/shrimp.db user:1
cargo run --bin shrimp-cli -- scan   ./data/shrimp.db
cargo run --bin shrimp-cli -- delete ./data/shrimp.db user:1
```

Argumentos extras são rejeitados. Tem exemplo de persistência em [`examples/basic_usage.rs`](examples/basic_usage.rs):

```bash
cargo run --example basic_usage
```

---

## O que ainda não fazemos

- compactação (o arquivo cresce a cada update/delete)
- índice em disco / B-Tree
- buffer pool e páginas
- WAL e transações
- vários processos escrevendo no mesmo arquivo
- SQL, rede, replicação

Open hoje é O(n) no histórico do log. Chaves e valores vazios são permitidos; o teto default é 16 MiB por lado (`0` = só vazio). Prefixos com tamanhos acima do máximo configurado são tratados como corrupção, mesmo na cauda (limitação do formato v1; ver storage docs).

O mapa das próximas fases está em [`docs/ROADMAP.md`](docs/ROADMAP.md). A decisão do append-only + HashMap está em [`docs/decisions/ADR-001-storage-design.md`](docs/decisions/ADR-001-storage-design.md).

---

## Stack

Rust stable · edition 2024 · `thiserror` · `crc32fast` · `tempfile` (só nos testes)

Nada de RocksDB, SQLite, Postgres ou ORM por baixo. `unsafe` continua proibido.

---

## License

MIT. Ver [`LICENSE`](LICENSE).
