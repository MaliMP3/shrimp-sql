# Compatibilidade de plataforma

O formato on-disk é little-endian e independente de arquitetura. O mesmo motor
deve abrir o mesmo ficheiro em Linux, macOS e Windows.

## O que o CI cobre

`.github/workflows/ci.yml` corre em `ubuntu-latest`, `windows-latest` e
`macos-latest`:

- `cargo fmt --check`
- `cargo clippy --all-targets --all-features -- -D warnings`
- `cargo test`
- `cargo doc --no-deps`
- `cargo build --release`

Não há `cfg(windows)` / `cfg(unix)` no código de produção: usa-se a API
portável de `std::fs` / `std::io` (`File`, `OpenOptions`, `sync_data`,
`sync_all`, `rename`).

## Cuidados conhecidos

| Tema | Nota |
| --- | --- |
| `rename` na compactação | O handle da árvore fonte é `drop`ado **antes** do `rename` (necessário no Windows, onde ficheiros abertos podem bloquear substituição). |
| Temp files | Compactação escreve `.{name}.compact-tmp` no mesmo diretório do destino. |
| Paths | Todas as APIs públicas aceitam `AsRef<Path>`; exemplos usam `tempfile`. |
| Sync semantics | `sync_data` / `sync_all` dependem do OS e do filesystem; a política `Synchronous` é uma intenção, não prova de mídia. |
| CLI UTF-8 | `shrimp-cli` trata chave/valor como texto; payloads binários devem usar a API Rust. |

## Fora do CI

- Criterion benches (`cargo bench`) e `bench_oneshot` (manuais; ver
  `docs/BENCHMARKS.md`).
- Relatórios de cobertura LLVM/tarpaulin (não integrados; a suíte é unit +
  integration + doc-tests).
