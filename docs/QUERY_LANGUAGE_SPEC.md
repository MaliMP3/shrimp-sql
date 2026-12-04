# Especificação da linguagem ShrimpSQL

Linguagem de consultas do motor **ShrimpSQL**. Não é Seahorse (outro
repositório) e não é a UI do futuro Shrimp Studio: o Studio será só cliente
que manda texto para o motor.

Estado atual: lexer/parser/AST, análise semântica, logical + physical planner,
executor materializado (`run_bringme` / `run_sql`), e shell interativo.
`HATCH TABLE`, `ADD INTO` (literais), `UPDATE`, `FISH OUT` e `SINK TABLE`
executam via `run_sql`. `RESHAPE` ainda não. Catálogo: `PersistentCatalog` ou
`MemoryCatalog`.

## Objetivos

- Sintaxe própria, estilo "balanced": keywords criativas nos verbos principais,
  palavras tradicionais nas cláusulas auxiliares.
- Keywords case-insensitive; identificadores com as regras de resolução abaixo.
- Terminador `;`.
- Comentários `--` (linha) e `/* … */` (bloco).
- Strings com aspas simples (`'…'`); identificadores especiais com aspas
  duplas (`"…"`).

## Vocabulário oficial

| SQL tradicional | ShrimpSQL |
| --- | --- |
| SELECT | BRINGME |
| JOIN | GLUE WITH |
| INNER JOIN | INNER GLUE WITH |
| LEFT JOIN | LEFT GLUE WITH |
| RIGHT JOIN | RIGHT GLUE WITH |
| CROSS JOIN | CROSS GLUE WITH |
| INSERT INTO | ADD INTO |
| DELETE FROM | FISH OUT |
| ORDER BY | SORT BY |
| LIMIT / OFFSET | LIMIT / OFFSET |
| DISTINCT | UNIQUE |
| CREATE TABLE | HATCH TABLE |
| DROP TABLE | SINK TABLE |
| ALTER TABLE | RESHAPE TABLE |

Tradicionais mantidas: `FROM`, `WHERE`, `ON`, `AS`, `VALUES`, `UPDATE`, `SET`,
`GROUP BY`, `HAVING`, `ASC`, `DESC`, `AND`, `OR`, `NOT`, `NULL`, `TRUE`, `FALSE`.

Palavras compostas (`GLUE WITH`, `ADD INTO`, …) são **dois tokens** no lexer;
o parser reconhece a sequência.

## Regras lexicais

- Identificador sem aspas: `[A-Za-z_][A-Za-z0-9_]*` → token `Ident`.
- Identificador com aspas: `"…"` (escape `""`) → token `QuotedIdent`.
- String: `'…'` (escape `''`); conteúdo preservado por inteiro.
- Inteiro / float decimal.
- Operadores: `+ - * / % = <> != < <= > >=`.
- Pontuação: `( ) , . ;`.
- Cada token carrega `Span { line, column, offset }` (linha/coluna 1-based).

### Resolução de identificadores (D5)

| Forma | Lexer | AST | Chave semântica |
| --- | --- | --- | --- |
| Sem aspas | `Ident` | `Ident { text, quoted: false }` | `text` em ASCII lowercase |
| Aspas duplas | `QuotedIdent` | `Ident { text, quoted: true }` | `text` exato (case-sensitive) |
| Keyword | token de keyword | (não é `Ident`) | case-insensitive |
| String `'…'` | `String` | `Literal::String` | conteúdo intacto |

A AST **preserva a grafia original**. A normalização só acontece na análise
semântica (`resolution_key`).

## Gramática BRINGME

```
query =
  BRINGME [UNIQUE] select_list
  FROM table_reference
  { join_clause }
  [WHERE expression]
  [GROUP BY expression {"," expression}]
  [HAVING expression]
  [SORT BY order_item {"," order_item}]
  [OFFSET integer]
  [LIMIT integer]
  ";"

join_clause =
  [INNER | LEFT | RIGHT | CROSS] GLUE WITH table_reference
  [ON expression]

order_item = expression [ASC | DESC]
```

## Gramática DML / DDL (via `run_sql`)

```
update =
  UPDATE table_name
  SET column "=" expression {"," column "=" expression}
  [WHERE expression]
  ";"

delete =
  FISH OUT table_name
  [WHERE expression]
  ";"

drop_table =
  SINK TABLE table_name
  ";"
```

`UPDATE SET` avalia expressões no escopo da tabela (sem agregados).
`ADD INTO … VALUES` continua só com literais.

Regras de JOIN (parser):

- `CROSS GLUE WITH` **não** aceita `ON`.
- Os demais (`GLUE WITH` / `INNER` / `LEFT` / `RIGHT`) **exigem** `ON`.

`COUNT(*)` e outras chamadas `nome(…)` são expressões; `*` isolado na
projeção é `SelectItem::Star`. `tabela.*` é coluna com nome `*`.

## Precedência de operadores (maior → menor)

1. Parênteses
2. `* / %`
3. `+ -` (unário e binário)
4. Comparações `= <> != < <= > >=`
5. `NOT`
6. `AND`
7. `OR`

## AST (resumo)

- `Ident { text, quoted }`
- `Statement::{Select, Insert, Update, Delete, CreateTable, …}`
- `SelectStatement` com projection, from, joins, where, group_by, having,
  order_by, offset, limit
- `Expression::{Literal, Column, Unary, Binary, Function, Star}`
- `JoinClause`, `OrderByClause`, `TableReference`, `ColumnReference`

`HATCH TABLE`, `ADD INTO … VALUES` (literais), `UPDATE … SET`, `FISH OUT` e
`SINK TABLE` parseiam e executam via `run_sql` (não passam por `analyze()` /
planner).

## Análise semântica (etapa 2)

Módulo: `shrimp_sql::query::semantic` (também reexportado em `query`).

O analisador valida significado contra um **catálogo lógico** (`Catalog`),
independente do catálogo interno da B+Tree (`storage::page::btree::Catalog`).
Implementações: `MemoryCatalog` (fixtures) e `relational::PersistentCatalog`
(schemas no keyspace `\0SHRREL\x01` de um `PagedDatabase`). Analyze/plan não
leem payloads de linhas.

### Abstrações

- `Catalog` / `MemoryCatalog` / `demo_catalog()` (fixture `camaroes`, `habitats`)
- `relational::PersistentCatalog` / `load_catalog`
- `TableId`, `ColumnId`, `TableInfo`, `ColumnInfo`
- `DataType::{Null, Boolean, Integer, Float, String}`
- `AnalyzedSelect` / `AnalyzedExpr` / `ResolvedColumnRef` (com ids lógicos)

### O que valida hoje

- Existência de tabelas e colunas
- Qualificação `tabela.coluna` e aliases
- Colunas ambíguas
- Expansão de `*` e `tabela.*`
- Compatibilidade de tipos em aritmética, comparações, `AND`/`OR`/`NOT`
- `WHERE` / `ON` / `HAVING` boolean-like; sem agregados em `WHERE`/`ON`
- `COUNT(*)` / `COUNT(expr)` (única função agregada conhecida)
- Regras básicas de `GROUP BY` / `HAVING` / projeção com agregados

### API Rust

```rust
use shrimp_sql::query::{analyze, demo_catalog, parse, tokenize};

let tokens = tokenize("BRINGME * FROM camaroes;")?;
let stmt = parse("BRINGME * FROM camaroes;")?;
let analyzed = analyze(&stmt, &demo_catalog())?;
```

Com schema persistido (após `create_table` + reopen):

```rust
use shrimp_sql::query::{analyze, parse, plan};
use shrimp_sql::relational::load_catalog;

let cat = load_catalog(&db)?;
let analyzed = analyze(&parse(sql)?, &cat)?;
let logical = plan(&analyzed, &cat)?;
```

Erros: `Error::Lex` / `Error::Parse` / `Error::Semantic` (linha/coluna).

## Logical planner (etapa 3)

Módulo: `shrimp_sql::query::planner`.

Consome `AnalyzedStatement` (+ `Catalog` só para schema de `Scan`) e produz
`LogicalPlan` (árvore tipada). Não toca em storage / SHRPAGE / B-Tree.

Operadores: `Scan`, `Join`, `Filter`, `Aggregate`, `Project`, `Distinct`,
`Sort`, `Offset`, `Limit`. Cada nó carrega schema lógico de saída.

Ordem canônica (folha → raiz): Scan → Joins (left-deep, ordem textual) →
Filter(WHERE) → Aggregate → Filter(HAVING) → Project / Sort (ver D-sort) →
Distinct → Offset → Limit.

### D-sort

- Se todas as exprs de `SORT BY` coincidem com exprs da projeção:
  `… → Project → [Distinct] → Sort → …`
- Caso contrário: `… → Sort → Project → [Distinct] → …` (Sort avalia
  `AnalyzedExpr` no schema pré-projeção; **sem** colunas ocultas inventadas).

`Aggregate` é separado de `Project`. `COUNT` sem `GROUP BY` → agregação global
(`group_by` vazio). Joins preservam INNER/LEFT/RIGHT/CROSS sem reordenação.

```rust
use shrimp_sql::query::{analyze, demo_catalog, parse, plan};

let analyzed = analyze(&parse(sql)?, &demo_catalog())?;
let logical = plan(&analyzed, &demo_catalog())?;
```

Erros de planejamento: `Error::Plan` (não duplicam falhas semânticas).

## Execute primitives (etapa 5a)

Módulo: `shrimp_sql::query::execute`.

Infraestrutura de runtime em memória:

- `Tuple` / `TupleSchema` / `ColumnBinding`: tuplas intermediárias distintas de
  `relational::Row`; colunas resolvem só via `(TableId, ColumnId) → slot`.
- `eval(expr, tuple, schema) -> Value`: avalia `AnalyzedExpr` com
  `relational::Value`.

Semântica do avaliador:

- NULL: lógica tri-valorada em `AND` / `OR` / `NOT` e comparações (`NULL`
  comparado a qualquer valor → `NULL` / unknown).
- Divisão ou resto por zero conhecido → `Error::Execute`.
- Aritmética inteira com checked ops; overflow → `Error::Execute`.
- Igualdade de `Float` segue IEEE-754 (`NaN == NaN` é falso, não unknown).
- Funções agregadas rejeitadas neste estágio (precisam de contexto de operador).

## Physical planner (etapa 5b)

Módulo: `shrimp_sql::query::physical`.

`lower(&LogicalPlan) -> PhysicalPlan` escolhe estratégias sem reordenar o
plano lógico e sem consultar storage:

| Logical | Physical |
| --- | --- |
| Scan | SeqScan |
| Join | NestedLoopJoin |
| Aggregate | HashAggregate |
| Filter / Project / Sort / Distinct / Offset / Limit | mesmos nomes |

Expressões analisadas, schemas e D-sort são preservados. Inconsistências
estruturais (JOIN inválido, LIMIT negativo, schema mismatch) → `Error::Plan`.

```rust
use shrimp_sql::query::{analyze, demo_catalog, lower, parse, plan};

let logical = plan(&analyze(&parse(sql)?, &demo_catalog())?, &demo_catalog())?;
let physical = lower(&logical)?;
```

## Executor (etapas 5c–5f)

`execute(plan, &ExecutionContext { db, catalog })` materializa:

- `SeqScan` → `RelationStore::scan_table` → `Tuple` (bindings por ColumnId)
- `Filter` → só `TRUE` passa (`FALSE` / `NULL` descartados); HAVING é Filter
  após HashAggregate
- `Project` → avalia itens; propaga bindings de agregados quando projeta `COUNT`
- `Sort` → estável; **NULLS LAST** em ASC, **NULLS FIRST** em DESC; floats com
  `f64::total_cmp` (`-0.0 < +0.0`; NaNs depois dos finitos)
- `Distinct` → primeira ocorrência; igualdade via `ValueKey` (não `Value` cru):
  `+0.0` ≡ `-0.0`; todos os NaN são iguais entre si
- `HashAggregate` → `COUNT(*)` / `COUNT(expr)` (ignora NULL); GROUP BY com
  `ValueKey`; sem GROUP BY → uma linha (COUNT 0 se vazio); com GROUP BY →
  zero linhas se vazio
- `NestedLoopJoin` → INNER / CROSS / LEFT / RIGHT na ordem do plano; ON só
  casa com `TRUE` (`FALSE` / `NULL` não); LEFT/RIGHT preenchem o lado interno
  sem match com NULL; schema combinado desloca slots da direita; colisão de
  `(TableId, ColumnId)` (self-join) → `Error::Execute`
- `Offset` / `Limit`

```rust
use shrimp_sql::query::{ExecutionContext, analyze, execute, lower, parse, plan};
use shrimp_sql::relational::load_catalog;

let cat = load_catalog(&db)?;
let physical = lower(&plan(&analyze(&parse(sql)?, &cat)?, &cat)?)?;
let out = execute(&physical, &ExecutionContext::new(&db, &cat))?;
```

## API de alto nível (etapa 5g)

`run_bringme(sql, db, catalog)` roda a pipeline completa:

`SQL → tokenize → parse → analyze → logical plan → physical plan → execute`

e retorna [`ExecuteOutput`] com:

- `columns`: nomes e tipos do schema físico raiz (ordem = slots das tuplas)
- `schema`: bindings de execução (`TupleSchema`)
- `tuples`: linhas materializadas

`catalog` deve ser o [`PersistentCatalog`] carregado de `db` (ex.:
`load_catalog`). Só `BRINGME` nessa API. Erros não são reembrulhados: cada
fase retorna a própria variante (`Error::Lex`, `Parse`, `Semantic`, `Plan`,
`Execute`, …).

`run_sql` aceita também `HATCH TABLE`, `ADD INTO` (literais em `VALUES`),
`UPDATE … SET`, `FISH OUT` e `SINK TABLE`.

```rust
use shrimp_sql::query::run_bringme;
use shrimp_sql::relational::load_catalog;

let cat = load_catalog(&db)?;
let out = run_bringme("BRINGME nome FROM emps WHERE id = 1;", &db, &cat)?;
```

Coberto por essa API de consulta: projeção, `WHERE`, joins
(`GLUE WITH` INNER/LEFT/RIGHT/CROSS), `GROUP BY` / `HAVING` / `COUNT`,
`UNIQUE`, `SORT BY`, `OFFSET` / `LIMIT`. Sem streaming nem otimização de joins.

## Limitações desta versão

- Só NestedLoopJoin (sem hash/index join nem reordenação); só `COUNT` como
  agregação; self-join com o mesmo `TableId` não é suportado.
- Execução materializada em memória (herda `scan_prefix` / TableScan).
- Sort vs Distinct/GROUP BY: políticas de Float diferentes (ordem total vs
  igualdade canônica); documentado acima.
- `HATCH TABLE`, `ADD INTO` (literais), `UPDATE`, `FISH OUT` e `SINK TABLE` via
  `run_sql` / shell; sem `RESHAPE TABLE` ainda.
- `PersistentCatalog` normaliza nomes para lowercase (unquoted); não registra
  identificadores quoted case-sensitive.
- Sem `IS NULL` / `BETWEEN` / subqueries.
- Sem funções além de `COUNT`.
- Sem otimizações (pushdown, reorder de joins, etc.).
- Literais na AST ainda não carregam `Span` próprio (spans vêm das expressões
  compostas).

## Exemplos válidos (sintaxe + semântica com `demo_catalog`)

```sql
BRINGME * FROM camaroes;

BRINGME nome, especie
FROM camaroes
WHERE tamanho > 5
AND especie = 'pistola';

BRINGME camaroes.nome, habitats.tipo
FROM camaroes
GLUE WITH habitats
  ON camaroes.habitat_id = habitats.id;

BRINGME * FROM camaroes
SORT BY nome ASC
OFFSET 20
LIMIT 10;

BRINGME especie, COUNT(*)
FROM camaroes
GROUP BY especie
HAVING COUNT(*) > 10
SORT BY especie ASC;
```

## Decisões de desenho

- Linguagem no crate do motor (`query`), não no CLI Studio nem em Seahorse.
- Catálogo semântico ≠ `storage::page::btree::Catalog`.
- Saída analisada usa `TableId` / `ColumnId`; o logical planner consome esses ids.
- Sem dependências novas de parsing.
- O crate atual **não** ativa `#![deny(missing_docs)]`; a especificação vive
  neste documento.
