# Benchmarks (Stage I)

Medições do stack paginado (PageManager, BufferPool, B+Tree, compaction).
Não misturar com a suíte unitária: benches ficam em `benches/`, oneshot auxiliar
em `examples/bench_oneshot.rs`.

## Como reproduzir

```bash
cargo bench --bench paged_storage -- --noplot
cargo run --release --example bench_oneshot
```

Relatórios HTML do Criterion (se gnuplot/plotters): `target/criterion/`.

## Hardware e ambiente (esta corrida)

| Item | Valor |
| --- | --- |
| Máquina | Apple Mac mini, Apple M1, 8 CPUs, 16 GiB RAM |
| OS | macOS 26.5.2 (25F84), arm64 |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25) |
| Perfil | `cargo bench` / `--release` |
| Durabilidade nos benches | `Durability::Buffered` (sem `fsync` por mutação) |
| Page size | 4096 B; payload 4080 B |
| BTreeConfig nos benches | `max_key_len=16`, `max_val_len=16` |
| Buffer pool | 64 frames (exceto miss/evict com 4 frames) |
| Data | ficheiros temporários em disco (`tempfile`), não `MemPagedFile` |

## Metodologia

- **Criterion** (`benches/paged_storage.rs`): tempos reportados como intervalo
  `[low median high]` da slope/estimate do Criterion (amostras 15–50 conforme o grupo).
- **Oneshot** (`examples/bench_oneshot.rs`): mediana de N corridas wall-clock para
  fechar métricas que o Criterion completo tornava demasiado longo (compactação
  repetida, comparação pool vs manager, `get` @ 5k).
- Conclusões abaixo citam só estes números. Não há comparação com outros engines.

## Resultados medidos

### PageManager (Criterion)

| Bench | Tempo (median / estimate) |
| --- | --- |
| `allocate_free_pair` | **10.28 µs** [10.07 – 10.64] |
| `write_read_payload` | **4.65 µs** [4.62 – 4.70] |
| `allocate_64_then_free_all` | **707 µs** [703 – 712] (~90 Kelem/s) |

### BufferPool (Criterion)

| Bench | Tempo |
| --- | --- |
| `cache_hit_read` (fetch+read+unpin, página quente) | **115 ns** [115 – 116] |
| `cache_miss_evict_read` (pool 4 frames, working set 16) | **1.85 µs** [1.83 – 1.87] |
| `flush_all_dirty_16` (re-dirty 16 + flush_all) | **3.43 ms** [3.36 – 3.51] |

Hit ≈ **16×** mais barato que miss+evict nesta configuração (115 ns vs 1.85 µs).

### B+Tree

**Build oneshot** (Criterion `eprintln`, wall-clock de um populate+flush):

| n | elapsed |
| --- | --- |
| 100 | **393 ms** |
| 1_000 | **3.90 s** |
| 5_000 | **19.6 s** |

**Insert de uma chave** em árvore já com tamanho `n` (Criterion):

| n | tempo / insert |
| --- | --- |
| 100 | **4.04 ms** [3.98 – 4.11] |
| 1_000 | **3.64 ms** [3.34 – 4.00] |
| 5_000 | **3.98 ms** [3.83 – 4.17] |

Cada `insert` faz `flush_all` no caminho quente; o custo é dominado por I/O/flush,
não pela altura da árvore neste intervalo.

**Get** chave existente (Criterion @ 100/1000; oneshot mediana @ 5000):

| n | tempo / get |
| --- | --- |
| 100 | **15.1 µs** [14.4 – 16.2] |
| 1_000 | **10.5 µs** [10.2 – 10.9] |
| 5_000 | **~20.3 µs** (mediana oneshot, 2000 amostras) |

### Compaction (oneshot)

Setup: 1000 chaves + 32 páginas Free reais + 1 órfã RawData.

| Métrica | Valor |
| --- | --- |
| `pages_before` → `pages_after` | **52 → 20** |
| `live` / `free` / `orphans_dropped` | **19 / 31 / 1** |
| `bytes_before` → `bytes_after` | **212992 → 81920** (~2.6× menor) |
| tempo `compact_to` (mediana 5 runs) | **229 ms** |

### BufferPool vs PageManager (oneshot, mediana)

Ciclo: write+read em N páginas.

| Cenário | Tempo |
| --- | --- |
| Manager direto, 128 páginas | **1.56 ms** |
| Pool cap 64, 128 páginas (miss/evict) | **1.39 ms** |
| Pool cap 64, 32 páginas (quente) | **0.015 ms** (~15 µs) |

Working set que cabe no pool (~32/64) é **~100×** mais rápido que varrer 128
páginas com eviction. Com 128 > 64, pool e manager direto ficam na mesma ordem
de grandeza (aqui o pool até ligeiramente mais rápido nestas amostras).

## Gargalos observados (com base nas medições)

1. **`insert` + `flush_all`**: ~4 ms/insert independente de n∈[100,5000]; o flush
   por operação é o custo dominante face a `get` (~10–20 µs).
2. **Build sequencial**: ~3.9 ms/chave efetiva no build de 1000 (3.9 s / 1000),
   alinhado com o insert+flush.
3. **Cache miss / eviction**: ~16× hit; dirty eviction + CRC/write no manager.
4. **Compaction**: ~230 ms para reescrever ~20 páginas vivas a partir de 52;
   ganho de espaço claro (212 KiB → 80 KiB) quando há Free/órfãs.

## Oportunidades de otimização (não implementadas nesta etapa)

- Adiar / agregar `flush_all` em inserts (batch), com API explícita de durabilidade.
- Evitar cópia extra de payload no caminho hit do pool.
- Pin de páginas do caminho de split para reduzir eviction a meio de mutação.
- Compaction: I/O sequencial / buffer maior na reescrita do destino.
- Não mudar o formato on-disk sem ADR: nenhum dos gargalos acima exige isso.

## Limitações desta análise

- `Buffered` apenas; `Synchronous` seria bem mais lento (fsync).
- Uma máquina, uma corrida; variação térmica/OS cache importa.
- Oneshot não substitui Criterion para regressão contínua; use ambos.
- Sem WAL/SQL/transações medidos (não existem nesta fase).
