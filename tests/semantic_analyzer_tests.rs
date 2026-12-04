use shrimp_sql::Error;
use shrimp_sql::query::semantic::{
    AnalyzedExpr, AnalyzedFunctionArg, Catalog, DataType, MemoryCatalog, ResolvedColumnRef,
    analyze, analyze_select, demo_catalog,
};
use shrimp_sql::query::{Ident, parse};

fn analyze_sql(sql: &str) -> shrimp_sql::query::AnalyzedSelect {
    let stmt = parse(sql).unwrap();
    match analyze(&stmt, &demo_catalog()).unwrap() {
        shrimp_sql::query::AnalyzedStatement::Select(s) => *s,
        // only select exists today
    }
}

fn analyze_err(sql: &str) -> Error {
    let stmt = parse(sql).unwrap();
    analyze(&stmt, &demo_catalog()).unwrap_err()
}

#[test]
fn resolves_simple_select_columns() {
    let sel = analyze_sql("BRINGME nome, especie FROM camaroes;");
    assert_eq!(sel.projection.len(), 2);
    match &sel.projection[0].expr {
        AnalyzedExpr::Column { column, .. } => {
            assert_eq!(column.column_name, "nome");
            assert_eq!(column.data_type, DataType::String);
        }
        other => panic!("expected column, got {other:?}"),
    }
    assert_eq!(sel.from.table_id.0, 0);
}

#[test]
fn unquoted_identifiers_fold_case() {
    let sel = analyze_sql("BRINGME Nome FROM Camaroes;");
    match &sel.projection[0].expr {
        AnalyzedExpr::Column { column, .. } => {
            assert_eq!(column.table_name, "camaroes");
            assert_eq!(column.column_name, "nome");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn quoted_identifiers_are_case_sensitive() {
    let err = analyze_err(r#"BRINGME "Nome" FROM camaroes;"#);
    match err {
        Error::Semantic { message, .. } => assert!(message.contains("unknown column"), "{message}"),
        other => panic!("expected Semantic, got {other}"),
    }

    let mut catalog = MemoryCatalog::new();
    catalog.add_table("camaroes", [("Nome", DataType::String, false)]);
    // Register exact quoted name as table for quoted lookup.
    catalog.add_table("Camaroes", [("id", DataType::Integer, false)]);

    let stmt = parse(r#"BRINGME id FROM "Camaroes";"#).unwrap();
    let analyzed = analyze(&stmt, &catalog).unwrap();
    match analyzed {
        shrimp_sql::query::AnalyzedStatement::Select(sel) => {
            assert_eq!(sel.from.name.text, "Camaroes");
            assert!(sel.from.name.quoted);
        }
    }
}

#[test]
fn expands_star() {
    let sel = analyze_sql("BRINGME * FROM habitats;");
    assert_eq!(sel.projection.len(), 2);
    assert_eq!(sel.projection[0].output_name, "id");
    assert_eq!(sel.projection[1].output_name, "tipo");
}

#[test]
fn expands_qualified_star() {
    let sel = analyze_sql(
        "BRINGME habitats.* FROM camaroes GLUE WITH habitats ON camaroes.habitat_id = habitats.id;",
    );
    assert_eq!(sel.projection.len(), 2);
    assert!(sel.projection.iter().all(|p| {
        matches!(
            &p.expr,
            AnalyzedExpr::Column {
                column: ResolvedColumnRef {
                    table_name: t,
                    ..
                },
                ..
            } if t == "habitats"
        )
    }));
}

#[test]
fn join_resolves_qualified_columns() {
    let sel = analyze_sql(
        "BRINGME camaroes.nome, habitats.tipo\nFROM camaroes\nGLUE WITH habitats\n  ON camaroes.habitat_id = habitats.id;",
    );
    assert_eq!(sel.joins.len(), 1);
    assert!(sel.joins[0].on.is_some());
    assert_eq!(sel.projection[0].output_name, "nome");
    assert_eq!(sel.projection[1].output_name, "tipo");
}

#[test]
fn detects_ambiguous_column() {
    let mut catalog = MemoryCatalog::new();
    catalog.add_table("a", [("id", DataType::Integer, false)]);
    catalog.add_table("b", [("id", DataType::Integer, false)]);
    let stmt = parse("BRINGME id FROM a GLUE WITH b ON a.id = b.id;").unwrap();
    let err = analyze(&stmt, &catalog).unwrap_err();
    match err {
        Error::Semantic { message, .. } => assert!(message.contains("ambiguous"), "{message}"),
        other => panic!("{other}"),
    }
}

#[test]
fn rejects_unknown_table_and_column() {
    match analyze_err("BRINGME * FROM nonexistent;") {
        Error::Semantic { message, .. } => assert!(message.contains("unknown table"), "{message}"),
        other => panic!("{other}"),
    }
    match analyze_err("BRINGME missing FROM camaroes;") {
        Error::Semantic { message, .. } => assert!(message.contains("unknown column"), "{message}"),
        other => panic!("{other}"),
    }
}

#[test]
fn rejects_duplicate_alias() {
    let err = analyze_err("BRINGME * FROM camaroes c GLUE WITH habitats c ON c.id = c.id;");
    match err {
        Error::Semantic { message, .. } => assert!(message.contains("duplicate"), "{message}"),
        other => panic!("{other}"),
    }
}

#[test]
fn where_requires_boolean_and_no_aggregates() {
    match analyze_err("BRINGME * FROM camaroes WHERE nome;") {
        Error::Semantic { message, .. } => {
            assert!(message.contains("boolean"), "{message}");
        }
        other => panic!("{other}"),
    }
    match analyze_err("BRINGME * FROM camaroes WHERE COUNT(*) > 0;") {
        Error::Semantic { message, .. } => {
            assert!(message.contains("aggregate"), "{message}");
        }
        other => panic!("{other}"),
    }
}

#[test]
fn rejects_incompatible_arithmetic() {
    match analyze_err("BRINGME nome + 1 FROM camaroes;") {
        Error::Semantic { message, .. } => {
            assert!(
                message.contains("numeric") || message.contains("arithmetic"),
                "{message}"
            );
        }
        other => panic!("{other}"),
    }
}

#[test]
fn count_star_and_group_by() {
    let sel = analyze_sql(
        "BRINGME especie, COUNT(*)\nFROM camaroes\nGROUP BY especie\nHAVING COUNT(*) > 10;",
    );
    assert_eq!(sel.group_by.len(), 1);
    match &sel.projection[1].expr {
        AnalyzedExpr::Function {
            name,
            args,
            data_type,
            ..
        } => {
            assert_eq!(name, "count");
            assert!(matches!(args.as_slice(), [AnalyzedFunctionArg::Star]));
            assert_eq!(*data_type, DataType::Integer);
        }
        other => panic!("{other:?}"),
    }
    assert!(sel.having.is_some());
}

#[test]
fn rejects_ungrouped_column_with_aggregate() {
    match analyze_err("BRINGME nome, COUNT(*) FROM camaroes;") {
        Error::Semantic { message, .. } => {
            assert!(
                message.contains("GROUP BY") || message.contains("aggregate"),
                "{message}"
            );
        }
        other => panic!("{other}"),
    }
}

#[test]
fn rejects_unknown_function() {
    match analyze_err("BRINGME UPPER(nome) FROM camaroes;") {
        Error::Semantic { message, .. } => {
            assert!(message.contains("unknown function"), "{message}")
        }
        other => panic!("{other}"),
    }
}

#[test]
fn alias_qualifies_columns() {
    let sel = analyze_sql("BRINGME c.nome FROM camaroes AS c;");
    match &sel.projection[0].expr {
        AnalyzedExpr::Column { column, .. } => {
            assert_eq!(column.column_name, "nome");
            assert_eq!(column.table_id, sel.from.table_id);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn parse_preserves_quoted_flag_for_semantic() {
    let stmt = parse(r#"BRINGME "especie" FROM camaroes;"#).unwrap();
    let sel = match stmt {
        shrimp_sql::query::Statement::Select(s) => *s,
        other => panic!("{other:?}"),
    };
    match &sel.projection[0] {
        shrimp_sql::query::SelectItem::Expression { expr, .. } => match expr {
            shrimp_sql::query::Expression::Column(c) => {
                assert_eq!(c.name, Ident::quoted("especie"));
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    // Quoted "especie" must match catalog key "especie" exactly (fixture uses lowercase).
    let analyzed = analyze_select(&sel, &demo_catalog()).unwrap();
    assert_eq!(analyzed.projection.len(), 1);
}

#[test]
fn analyze_select_exposes_table_and_column_ids() {
    let catalog = demo_catalog();
    let camaroes = catalog.resolve_table("camaroes").unwrap();
    let nome = catalog.resolve_column(camaroes, "nome").unwrap();
    let sel = analyze_sql("BRINGME nome FROM camaroes;");
    match &sel.projection[0].expr {
        AnalyzedExpr::Column { column, .. } => {
            assert_eq!(column.table_id, camaroes);
            assert_eq!(column.column_id, nome);
        }
        other => panic!("{other:?}"),
    }
}
