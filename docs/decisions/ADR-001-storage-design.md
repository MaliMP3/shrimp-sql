# ADR-001: Log append-only com índice HashMap

- Status: Accepted (ainda em vigor após hardening da Phase 1)
- Date: 2026-12-02
- Updated: 2026-12-02 (clarificações de hardening)
- Deciders: engenharia core do ShrimpSQL

## Contexto

O ShrimpSQL precisa de uma base de storage durável, escrita do zero, antes de
páginas, B-Trees, WAL ou linguagem de query. O primeiro marco precisa:

- persistir bytes key/value num arquivo real
- sobreviver a restart do processo
- recuperar de torn writes no final do arquivo
- permanecer simples o bastante para testar a fundo

## Decisão

Usar um log binário append-only + índice `HashMap` em memória:

- Todo `set` ou `delete` appenda um record novo; bytes antigos nunca são
  sobrescritos.
- Deletes viram tombstones (`op = Delete`).
- No open, o motor varre o arquivo, valida checksums e reconstrói o HashMap
  para cada chave apontar para o record vivo mais recente.
- Records incompletos no EOF são truncados; corrupção no meio do arquivo
  faz o open falhar.

O hardening não trocou esse modelo. Apertou rollback, validação de header,
classificação de recovery e handling de fault em cima do mesmo desenho.

## Classificação de recovery (v1)

- Tail incompleto: prefixo bem formado dentro dos máximos configurados, mas
  sem bytes suficientes no final para body + CRC declarados.
- Corrupção: opcode ruim, quebra de invariante de delete, lengths acima do
  máximo, overflow de size, ou checksum mismatch quando todos os bytes estão
  presentes.

Limitação: um torn write que deixa um prefixo completo com lengths absurdas
acima do max configurado é reportado como corrupção. Uma versão futura do
formato pode acrescentar framing mais forte se precisarmos de distinção mais
segura.

## Consequências

### Positivas

- Modelo de crash simples: torn write só afeta o tail.
- Fácil de raciocinar e de fuzzar com arquivos parciais.
- Separação clara entre layout físico e índice lógico.
- Caminho natural para compactação e índices secundários depois.

### Negativas

- Arquivo cresce para sempre até existir compactação (Phase 2 restante).
- Custo de open é O(n) no número de records históricos.
- HashMap vive em memória e é unordered; keyspaces grandes pedem índice em
  disco depois.
- Sem writers multi-processo.

## Alternativas consideradas

| Alternativa | Por que não agora |
| --- | --- |
| Records update-in-place | Recovery de torn write mais difícil; free-space mais complexo |
| Log JSON / texto | Viola requisito de storage binário; mais lento e ambíguo |
| Embutir SQLite / RocksDB | Conflita com construir o próprio storage |
| B-Tree desde o dia 1 | Correto a longo prazo, mas atrasa um MVP durável |

## Referências

- `docs/ARCHITECTURE.md`
- `README.md`
