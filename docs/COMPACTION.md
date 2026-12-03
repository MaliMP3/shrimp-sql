# Compaction do armazenamento paginado (Stage G)

## Por que não compactar in-place

O header de cada página embute o `PageId`. A B+Tree guarda ponteiros no
catalog, em filhos internos e em `right_sibling` das folhas. A free list é uma
cadeia LIFO. Sem WAL, mover páginas e truncar o arquivo no mesmo ficheiro não
é atômico: um crash a meio deixa ponteiros a apontar para sítios errados ou
corta páginas vivas.

## Mecanismo adotado

1. `validate` da B+Tree e da free list (via `PageManager`).
2. Classificar páginas: alcançáveis a partir do catalog, free list, órfãs.
3. Reescrever um ficheiro **novo** só com páginas vivas, densas (`page_count`
   mínimo), catalog fixo na página 1, free list vazia.
4. Remapear todos os `PageId` no catalog e nos nós.
5. `flush` / `sync` do destino (`Durability::Synchronous` na escrita).
6. `validate` do ficheiro compactado.
7. Opcional: `rename` por cima do original (`compact_btree_file`).

## Garantias

| Evento | Resultado |
| --- | --- |
| Crash durante a reescrita do temp | Ficheiro **fonte** intacto |
| `rename` concluído | Nova imagem densa visível; validar no open |
| Órfãs RawData (unreachable) | **Descartadas** de propósito |
| Páginas Free | Omitidas; free list no destino fica vazia |

## Limitações

- Não há atomicidade do progresso parcial dentro do temp.
- Não há compactação do log append-only v1.
- Não há delete/merge na B+Tree; free pages vêm de `allocate`/`free` manuais
  ou de trabalho futuro.
- Multi-processo no mesmo path continua fora de escopo.
- `BTree::compact_to` segura o mutex da árvore durante toda a reescrita (sem
  corrida com `insert`/`get` no mesmo processo).
- Em Windows, o ficheiro fonte tem de estar fechado antes do `rename`;
  `compact_btree_file` faz `drop` do handle antes de substituir o path.

APIs: `compact_btree_to`, `compact_btree_file`, `BTree::compact_to`.
Não fazem parte de `PagedDatabase` na release 2.0.0.
