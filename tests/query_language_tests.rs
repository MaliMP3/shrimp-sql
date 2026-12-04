use shrimp_sql::Error;
use shrimp_sql::query::ast::{BinaryOp, Expression, FunctionArg, JoinType, SelectItem, Statement};
use shrimp_sql::query::{TokenKind, parse, tokenize};

fn as_select(stmt: Statement) -> shrimp_sql::query::SelectStatement {
    match stmt {
        Statement::Select(sel) => *sel,
        other => panic!("expected select, got {other:?}"),
    }
}

#[test]
fn lexer_recognizes_approved_keywords() {
    let words = [
        "BRINGME", "UNIQUE", "FROM", "GLUE", "WITH", "INNER", "LEFT", "RIGHT", "CROSS", "ON",
        "WHERE", "GROUP", "BY", "HAVING", "SORT", "ASC", "DESC", "OFFSET", "LIMIT", "AND", "OR",
        "NOT", "NULL", "TRUE", "FALSE", "AS", "ADD", "INTO", "FISH", "OUT", "HATCH", "SINK",
        "RESHAPE", "TABLE", "UPDATE", "SET", "VALUES",
    ];
    for word in words {
        let tokens = tokenize(word).unwrap();
        assert_eq!(tokens.len(), 2, "{word}");
        assert_eq!(&tokens[0].kind, &TokenKind::keyword(word).unwrap());
        assert!(matches!(tokens[1].kind, TokenKind::Eof));
    }
}

#[test]
fn lexer_is_case_insensitive_for_keywords() {
    let tokens = tokenize("bringme From SORT by").unwrap();
    assert!(matches!(tokens[0].kind, TokenKind::BringMe));
    assert!(matches!(tokens[1].kind, TokenKind::From));
    assert!(matches!(tokens[2].kind, TokenKind::Sort));
    assert!(matches!(tokens[3].kind, TokenKind::By));
}

#[test]
fn lexer_compound_keywords_are_separate_tokens() {
    let tokens = tokenize("GLUE WITH ADD INTO FISH OUT HATCH TABLE SORT BY").unwrap();
    let kinds: Vec<_> = tokens.iter().map(|t| t.kind.clone()).collect();
    assert!(kinds.contains(&TokenKind::Glue));
    assert!(kinds.contains(&TokenKind::With));
    assert!(kinds.contains(&TokenKind::Add));
    assert!(kinds.contains(&TokenKind::Into));
    assert!(kinds.contains(&TokenKind::Fish));
    assert!(kinds.contains(&TokenKind::Out));
    assert!(kinds.contains(&TokenKind::Hatch));
    assert!(kinds.contains(&TokenKind::Table));
    assert!(kinds.contains(&TokenKind::Sort));
    assert!(kinds.contains(&TokenKind::By));
}

#[test]
fn lexer_identifiers_and_qualified_names() {
    let tokens = tokenize(r#"camaroes."Nome Especial""#).unwrap();
    assert!(matches!(tokens[0].kind, TokenKind::Ident(ref s) if s == "camaroes"));
    assert!(matches!(tokens[1].kind, TokenKind::Dot));
    assert!(matches!(tokens[2].kind, TokenKind::QuotedIdent(ref s) if s == "Nome Especial"));
}

#[test]
fn lexer_strings_unicode_and_numbers() {
    let tokens = tokenize("'camarão pistola' 42 2.5").unwrap();
    assert!(matches!(tokens[0].kind, TokenKind::String(ref s) if s == "camarão pistola"));
    assert!(matches!(tokens[1].kind, TokenKind::Integer(42)));
    assert!(matches!(tokens[2].kind, TokenKind::Float(v) if (v - 2.5).abs() < f64::EPSILON));
}

#[test]
fn lexer_skips_line_and_block_comments() {
    let tokens = tokenize("BRINGME -- ignore\n /* block\n comment */ * FROM camaroes;").unwrap();
    assert!(matches!(tokens[0].kind, TokenKind::BringMe));
    assert!(matches!(tokens[1].kind, TokenKind::Star));
    assert!(matches!(tokens[2].kind, TokenKind::From));
}

#[test]
fn lexer_reports_position_on_unexpected_char() {
    let err = tokenize("BRINGME @").unwrap_err();
    match err {
        Error::Lex { line, column, .. } => {
            assert_eq!(line, 1);
            assert!(column >= 8);
        }
        other => panic!("expected Lex, got {other}"),
    }
}

#[test]
fn parse_simple_bringme_star() {
    let sel = as_select(parse("BRINGME * FROM camaroes;").unwrap());
    assert_eq!(sel.projection.len(), 1);
    assert!(matches!(sel.projection[0], SelectItem::Star { .. }));
    assert_eq!(sel.from.name.text, "camaroes");
    assert!(!sel.from.name.quoted);
}

#[test]
fn parse_bringme_with_filter() {
    let sel = as_select(
        parse("BRINGME nome, especie\nFROM camaroes\nWHERE tamanho > 5\nAND especie = 'pistola';")
            .unwrap(),
    );
    assert_eq!(sel.projection.len(), 2);
    assert!(sel.selection.is_some());
    match sel.selection.unwrap() {
        Expression::Binary {
            op: BinaryOp::And, ..
        } => {}
        other => panic!("expected AND, got {other:?}"),
    }
}

#[test]
fn parse_glue_with_on() {
    let sel = as_select(
        parse(
            "BRINGME\n    camaroes.nome,\n    habitats.tipo\nFROM camaroes\nGLUE WITH habitats\n    ON camaroes.habitat_id = habitats.id;",
        )
        .unwrap(),
    );
    assert_eq!(sel.joins.len(), 1);
    assert_eq!(sel.joins[0].join_type, JoinType::Inner);
    assert!(sel.joins[0].on.is_some());
}

#[test]
fn parse_sort_offset_limit() {
    let sel =
        as_select(parse("BRINGME * FROM camaroes SORT BY nome ASC OFFSET 20 LIMIT 10;").unwrap());
    assert_eq!(sel.order_by.len(), 1);
    assert!(sel.order_by[0].ascending);
    assert_eq!(sel.offset, Some(20));
    assert_eq!(sel.limit, Some(10));
}

#[test]
fn parse_group_having_count_star() {
    let sel = as_select(
        parse(
            "BRINGME especie, COUNT(*)\nFROM camaroes\nGROUP BY especie\nHAVING COUNT(*) > 10\nSORT BY especie ASC;",
        )
        .unwrap(),
    );
    assert_eq!(sel.group_by.len(), 1);
    assert!(sel.having.is_some());
    match &sel.projection[1] {
        SelectItem::Expression {
            expr: Expression::Function { name, args, .. },
            ..
        } => {
            assert_eq!(name.text.to_ascii_uppercase(), "COUNT");
            assert!(!name.quoted);
            assert!(matches!(args.as_slice(), [FunctionArg::Star]));
        }
        other => panic!("expected COUNT(*), got {other:?}"),
    }
}

#[test]
fn parse_cross_glue_without_on() {
    let sel = as_select(parse("BRINGME * FROM a CROSS GLUE WITH b;").unwrap());
    assert_eq!(sel.joins[0].join_type, JoinType::Cross);
    assert!(sel.joins[0].on.is_none());
}

#[test]
fn parse_rejects_missing_from() {
    let err = parse("BRINGME *;").unwrap_err();
    assert!(matches!(err, Error::Parse { .. }));
    assert!(err.to_string().contains("FROM"));
}

#[test]
fn parse_rejects_unbalanced_parens() {
    let err = parse("BRINGME (nome FROM camaroes;").unwrap_err();
    assert!(matches!(err, Error::Parse { .. }));
}

#[test]
fn parse_rejects_join_without_on() {
    let err = parse("BRINGME * FROM a GLUE WITH b;").unwrap_err();
    match err {
        Error::Parse { message, .. } => assert!(message.contains("requires ON"), "{message}"),
        other => panic!("expected Parse, got {other}"),
    }
}

#[test]
fn parse_rejects_cross_glue_with_on() {
    let err = parse("BRINGME * FROM a CROSS GLUE WITH b ON a.id = b.id;").unwrap_err();
    match err {
        Error::Parse { message, .. } => assert!(message.contains("must not have ON"), "{message}"),
        other => panic!("expected Parse, got {other}"),
    }
}

#[test]
fn parse_rejects_negative_limit() {
    let err = parse("BRINGME * FROM camaroes LIMIT -1;").unwrap_err();
    assert!(matches!(err, Error::Parse { .. }));
}

#[test]
fn parse_rejects_empty_input() {
    let err = parse("").unwrap_err();
    assert!(matches!(err, Error::Parse { .. }));
}

#[test]
fn operator_precedence_and_over_or() {
    let sel = as_select(parse("BRINGME * FROM t WHERE a OR b AND c;").unwrap());
    match sel.selection.unwrap() {
        Expression::Binary {
            op: BinaryOp::Or,
            right,
            ..
        } => match *right {
            Expression::Binary {
                op: BinaryOp::And, ..
            } => {}
            other => panic!("expected AND on right, got {other:?}"),
        },
        other => panic!("expected OR root, got {other:?}"),
    }
}

#[test]
fn literal_true_false_null() {
    let sel = as_select(
        parse("BRINGME * FROM t WHERE active = TRUE AND deleted = FALSE AND note = NULL;").unwrap(),
    );
    assert!(sel.selection.is_some());
}

#[test]
fn parse_error_includes_line_and_column() {
    let err = parse("BRINGME *\nFROM").unwrap_err();
    match err {
        Error::Parse { line, column, .. } => {
            assert!(line >= 1);
            assert!(column >= 1);
        }
        other => panic!("expected Parse, got {other}"),
    }
}

#[test]
fn parse_update_fish_out_sink() {
    match parse("UPDATE t SET a = 1, b = 'x' WHERE a > 0;").unwrap() {
        Statement::Update(u) => {
            assert_eq!(u.table, "t");
            assert_eq!(u.assignments.len(), 2);
            assert!(u.selection.is_some());
        }
        other => panic!("{other:?}"),
    }
    match parse("FISH OUT t WHERE id = 1;").unwrap() {
        Statement::Delete(d) => {
            assert_eq!(d.table, "t");
            assert!(d.selection.is_some());
        }
        other => panic!("{other:?}"),
    }
    match parse("SINK TABLE t;").unwrap() {
        Statement::DropTable(d) => assert_eq!(d.table, "t"),
        other => panic!("{other:?}"),
    }
}
