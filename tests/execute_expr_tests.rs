//! Etapa 5a: Tuple / TupleSchema / expression evaluator.

use shrimp_sql::Error;
use shrimp_sql::query::Span;
use shrimp_sql::query::ast::{BinaryOp, Literal, UnaryOp};
use shrimp_sql::query::execute::{ColumnBinding, Tuple, TupleSchema, eval};
use shrimp_sql::query::semantic::{AnalyzedExpr, ColumnId, DataType, ResolvedColumnRef, TableId};
use shrimp_sql::relational::Value;

fn span() -> Span {
    Span {
        line: 1,
        column: 1,
        offset: 0,
    }
}

fn lit(value: Literal, data_type: DataType) -> AnalyzedExpr {
    AnalyzedExpr::Literal {
        value,
        data_type,
        span: span(),
    }
}

fn col(table: u32, column: u32, data_type: DataType, nullable: bool) -> AnalyzedExpr {
    AnalyzedExpr::Column {
        column: ResolvedColumnRef {
            table_id: TableId(table),
            column_id: ColumnId(column),
            data_type,
            nullable,
            table_name: "t".into(),
            column_name: format!("c{column}"),
        },
        span: span(),
    }
}

fn unary(op: UnaryOp, expr: AnalyzedExpr, data_type: DataType) -> AnalyzedExpr {
    AnalyzedExpr::Unary {
        op,
        expr: Box::new(expr),
        data_type,
        span: span(),
    }
}

fn binary(
    left: AnalyzedExpr,
    op: BinaryOp,
    right: AnalyzedExpr,
    data_type: DataType,
) -> AnalyzedExpr {
    AnalyzedExpr::Binary {
        left: Box::new(left),
        op,
        right: Box::new(right),
        data_type,
        span: span(),
    }
}

fn schema_and_tuple(bindings: Vec<(u32, u32, usize)>, values: Vec<Value>) -> (TupleSchema, Tuple) {
    let bindings = bindings
        .into_iter()
        .map(|(t, c, slot)| ColumnBinding {
            table_id: TableId(t),
            column_id: ColumnId(c),
            slot,
        })
        .collect();
    let schema = TupleSchema::new(bindings, values.len()).unwrap();
    (schema, Tuple::new(values))
}

#[test]
fn evaluates_literals_of_all_types() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    assert_eq!(
        eval(&lit(Literal::Null, DataType::Null), &tuple, &empty).unwrap(),
        Value::Null
    );
    assert_eq!(
        eval(
            &lit(Literal::Boolean(true), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        eval(
            &lit(Literal::Integer(42), DataType::Integer),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Integer(42)
    );
    assert_eq!(
        eval(&lit(Literal::Float(1.5), DataType::Float), &tuple, &empty).unwrap(),
        Value::Float(1.5)
    );
    assert_eq!(
        eval(
            &lit(Literal::String("x".into()), DataType::String),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::String("x".into())
    );
}

#[test]
fn resolves_columns_by_binding_not_column_id_as_slot() {
    // ColumnId 7 lives in slot 0; ColumnId 0 lives in slot 1 (must not assume id==slot).
    let (schema, tuple) = schema_and_tuple(
        vec![(1, 7, 0), (1, 0, 1)],
        vec![Value::String("nome".into()), Value::Integer(99)],
    );

    assert_eq!(
        eval(&col(1, 7, DataType::String, false), &tuple, &schema).unwrap(),
        Value::String("nome".into())
    );
    assert_eq!(
        eval(&col(1, 0, DataType::Integer, false), &tuple, &schema).unwrap(),
        Value::Integer(99)
    );
}

#[test]
fn missing_binding_is_execute_error() {
    let (schema, tuple) = schema_and_tuple(vec![(1, 0, 0)], vec![Value::Integer(1)]);
    let err = eval(&col(1, 1, DataType::Integer, true), &tuple, &schema).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
    assert!(err.to_string().contains("binding") || err.to_string().contains("column"));
}

#[test]
fn arithmetic_integer_and_float_promotion() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    let add = binary(
        lit(Literal::Integer(2), DataType::Integer),
        BinaryOp::Add,
        lit(Literal::Integer(3), DataType::Integer),
        DataType::Integer,
    );
    assert_eq!(eval(&add, &tuple, &empty).unwrap(), Value::Integer(5));

    let mixed = binary(
        lit(Literal::Integer(2), DataType::Integer),
        BinaryOp::Mul,
        lit(Literal::Float(1.5), DataType::Float),
        DataType::Float,
    );
    assert_eq!(eval(&mixed, &tuple, &empty).unwrap(), Value::Float(3.0));

    let null_arith = binary(
        lit(Literal::Integer(2), DataType::Integer),
        BinaryOp::Sub,
        lit(Literal::Null, DataType::Null),
        DataType::Integer,
    );
    assert_eq!(eval(&null_arith, &tuple, &empty).unwrap(), Value::Null);
}

#[test]
fn comparisons() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    let eq = binary(
        lit(Literal::Integer(2), DataType::Integer),
        BinaryOp::Eq,
        lit(Literal::Integer(2), DataType::Integer),
        DataType::Boolean,
    );
    assert_eq!(eval(&eq, &tuple, &empty).unwrap(), Value::Boolean(true));

    let lt = binary(
        lit(Literal::String("a".into()), DataType::String),
        BinaryOp::Lt,
        lit(Literal::String("b".into()), DataType::String),
        DataType::Boolean,
    );
    assert_eq!(eval(&lt, &tuple, &empty).unwrap(), Value::Boolean(true));

    let null_cmp = binary(
        lit(Literal::Integer(1), DataType::Integer),
        BinaryOp::Eq,
        lit(Literal::Null, DataType::Null),
        DataType::Boolean,
    );
    assert_eq!(eval(&null_cmp, &tuple, &empty).unwrap(), Value::Null);
}

#[test]
fn and_or_not_three_valued_logic() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    let t = lit(Literal::Boolean(true), DataType::Boolean);
    let f = lit(Literal::Boolean(false), DataType::Boolean);
    let n = lit(Literal::Null, DataType::Null);

    // AND
    assert_eq!(
        eval(
            &binary(t.clone(), BinaryOp::And, f.clone(), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Boolean(false)
    );
    assert_eq!(
        eval(
            &binary(t.clone(), BinaryOp::And, n.clone(), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Null
    );
    assert_eq!(
        eval(
            &binary(f.clone(), BinaryOp::And, n.clone(), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Boolean(false)
    );

    // OR
    assert_eq!(
        eval(
            &binary(f.clone(), BinaryOp::Or, t.clone(), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        eval(
            &binary(f.clone(), BinaryOp::Or, n.clone(), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Null
    );
    assert_eq!(
        eval(
            &binary(t.clone(), BinaryOp::Or, n.clone(), DataType::Boolean),
            &tuple,
            &empty
        )
        .unwrap(),
        Value::Boolean(true)
    );

    // NOT
    assert_eq!(
        eval(&unary(UnaryOp::Not, t, DataType::Boolean), &tuple, &empty).unwrap(),
        Value::Boolean(false)
    );
    assert_eq!(
        eval(&unary(UnaryOp::Not, f, DataType::Boolean), &tuple, &empty).unwrap(),
        Value::Boolean(true)
    );
    assert_eq!(
        eval(&unary(UnaryOp::Not, n, DataType::Boolean), &tuple, &empty).unwrap(),
        Value::Null
    );
}

#[test]
fn division_by_zero_errors() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    let div = binary(
        lit(Literal::Integer(1), DataType::Integer),
        BinaryOp::Div,
        lit(Literal::Integer(0), DataType::Integer),
        DataType::Integer,
    );
    let err = eval(&div, &tuple, &empty).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(err.to_string().contains("division by zero"));

    let fdiv = binary(
        lit(Literal::Float(1.0), DataType::Float),
        BinaryOp::Div,
        lit(Literal::Float(0.0), DataType::Float),
        DataType::Float,
    );
    let err = eval(&fdiv, &tuple, &empty).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(err.to_string().contains("division by zero"));
}

#[test]
fn integer_overflow_errors() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    let add = binary(
        lit(Literal::Integer(i64::MAX), DataType::Integer),
        BinaryOp::Add,
        lit(Literal::Integer(1), DataType::Integer),
        DataType::Integer,
    );
    let err = eval(&add, &tuple, &empty).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(err.to_string().contains("overflow"));

    let neg = unary(
        UnaryOp::Minus,
        lit(Literal::Integer(i64::MIN), DataType::Integer),
        DataType::Integer,
    );
    let err = eval(&neg, &tuple, &empty).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
    assert!(err.to_string().contains("overflow"));
}

#[test]
fn float_nan_equality_uses_ieee() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);
    let nan = lit(Literal::Float(f64::NAN), DataType::Float);

    // IEEE: NaN == NaN is false; evaluator returns Boolean(false), not NULL.
    let eq = binary(nan.clone(), BinaryOp::Eq, nan.clone(), DataType::Boolean);
    assert_eq!(eval(&eq, &tuple, &empty).unwrap(), Value::Boolean(false));

    let neq = binary(nan.clone(), BinaryOp::Neq, nan, DataType::Boolean);
    assert_eq!(eval(&neq, &tuple, &empty).unwrap(), Value::Boolean(true));
}

#[test]
fn incompatible_runtime_types_error() {
    let empty = TupleSchema::new(vec![], 0).unwrap();
    let tuple = Tuple::new(vec![]);

    // Bypass semantic analysis: string + integer at runtime.
    let bad = binary(
        lit(Literal::String("a".into()), DataType::String),
        BinaryOp::Add,
        lit(Literal::Integer(1), DataType::Integer),
        DataType::Integer,
    );
    let err = eval(&bad, &tuple, &empty).unwrap_err();
    assert!(matches!(err, Error::Execute { .. }), "{err}");
    assert!(
        err.to_string().contains("incompatible") || err.to_string().contains("numeric"),
        "{err}"
    );
}

#[test]
fn tuple_schema_rejects_out_of_range_slot() {
    let err = TupleSchema::new(
        vec![ColumnBinding {
            table_id: TableId(0),
            column_id: ColumnId(0),
            slot: 3,
        }],
        2,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
}

#[test]
fn duplicate_binding_keys_rejected() {
    let err = TupleSchema::new(
        vec![
            ColumnBinding {
                table_id: TableId(0),
                column_id: ColumnId(1),
                slot: 0,
            },
            ColumnBinding {
                table_id: TableId(0),
                column_id: ColumnId(1),
                slot: 1,
            },
        ],
        2,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Execute { .. }));
}
