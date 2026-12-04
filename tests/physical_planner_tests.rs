//! Etapa 5b: LogicalPlan → PhysicalPlan lowering (no execution).

use shrimp_sql::Error;
use shrimp_sql::query::ast::{BinaryOp, Ident, JoinType, Literal};
use shrimp_sql::query::planner::{AggregateOutput, LogicalField, LogicalPlan};
use shrimp_sql::query::semantic::{
    AnalyzedExpr, AnalyzedOrderBy, AnalyzedSelectItem, ColumnId, DataType, ResolvedColumnRef,
    TableId,
};
use shrimp_sql::query::{PhysicalPlan, Span, analyze, demo_catalog, lower, parse, plan};

fn span() -> Span {
    Span {
        line: 1,
        column: 1,
        offset: 0,
    }
}

fn field(name: &str, ty: DataType) -> LogicalField {
    LogicalField {
        name: name.into(),
        data_type: ty,
    }
}

fn lit_int(n: i64) -> AnalyzedExpr {
    AnalyzedExpr::Literal {
        value: Literal::Integer(n),
        data_type: DataType::Integer,
        span: span(),
    }
}

fn col_ref(table: u32, column: u32, name: &str, ty: DataType) -> AnalyzedExpr {
    AnalyzedExpr::Column {
        column: ResolvedColumnRef {
            table_id: TableId(table),
            column_id: ColumnId(column),
            data_type: ty,
            nullable: true,
            table_name: "t".into(),
            column_name: name.into(),
        },
        span: span(),
    }
}

fn scan_habitats() -> LogicalPlan {
    LogicalPlan::Scan {
        table_id: TableId(1),
        table_name: "habitats".into(),
        alias: None,
        schema: vec![
            field("habitats.id", DataType::Integer),
            field("habitats.tipo", DataType::String),
        ],
    }
}

fn lower_sql(sql: &str) -> PhysicalPlan {
    let catalog = demo_catalog();
    let logical = plan(&analyze(&parse(sql).unwrap(), &catalog).unwrap(), &catalog).unwrap();
    lower(&logical).unwrap()
}

#[test]
fn lowers_scan_to_seqscan() {
    let p = lower(&scan_habitats()).unwrap();
    assert_eq!(p.root_op(), "SeqScan");
    assert_eq!(p.shape(), "SeqScan");
    match p {
        PhysicalPlan::SeqScan {
            table_id,
            table_name,
            schema,
            ..
        } => {
            assert_eq!(table_id.0, 1);
            assert_eq!(table_name, "habitats");
            assert_eq!(schema.len(), 2);
            assert_eq!(schema[0].name, "habitats.id");
            assert_eq!(schema[0].data_type, DataType::Integer);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn lowers_each_operator() {
    let scan = scan_habitats();
    let schema = scan.schema().to_vec();

    let filter = LogicalPlan::Filter {
        input: Box::new(scan.clone()),
        predicate: AnalyzedExpr::Binary {
            left: Box::new(col_ref(1, 0, "id", DataType::Integer)),
            op: BinaryOp::Gt,
            right: Box::new(lit_int(0)),
            data_type: DataType::Boolean,
            span: span(),
        },
        schema: schema.clone(),
    };
    assert_eq!(lower(&filter).unwrap().root_op(), "Filter");

    let project = LogicalPlan::Project {
        input: Box::new(scan.clone()),
        items: vec![AnalyzedSelectItem {
            expr: col_ref(1, 1, "tipo", DataType::String),
            output_name: "tipo".into(),
            alias: None,
        }],
        schema: vec![field("tipo", DataType::String)],
    };
    assert_eq!(lower(&project).unwrap().root_op(), "Project");

    let sort = LogicalPlan::Sort {
        input: Box::new(scan.clone()),
        keys: vec![AnalyzedOrderBy {
            expr: col_ref(1, 0, "id", DataType::Integer),
            ascending: true,
        }],
        schema: schema.clone(),
    };
    assert_eq!(lower(&sort).unwrap().root_op(), "Sort");

    let distinct = LogicalPlan::Distinct {
        input: Box::new(scan.clone()),
        schema: schema.clone(),
    };
    assert_eq!(lower(&distinct).unwrap().root_op(), "Distinct");

    let offset = LogicalPlan::Offset {
        input: Box::new(scan.clone()),
        count: 5,
        schema: schema.clone(),
    };
    assert_eq!(lower(&offset).unwrap().root_op(), "Offset");

    let limit = LogicalPlan::Limit {
        input: Box::new(scan.clone()),
        count: 10,
        schema: schema.clone(),
    };
    assert_eq!(lower(&limit).unwrap().root_op(), "Limit");

    let agg = LogicalPlan::Aggregate {
        input: Box::new(scan),
        group_by: vec![col_ref(1, 1, "tipo", DataType::String)],
        aggregates: vec![AggregateOutput {
            expr: AnalyzedExpr::Function {
                name: "count".into(),
                args: vec![shrimp_sql::query::AnalyzedFunctionArg::Star],
                data_type: DataType::Integer,
                span: span(),
            },
            output_name: "count".into(),
        }],
        schema: vec![
            field("tipo", DataType::String),
            field("count", DataType::Integer),
        ],
    };
    assert_eq!(lower(&agg).unwrap().root_op(), "HashAggregate");
}

#[test]
fn lowers_join_to_nested_loop() {
    let left = LogicalPlan::Scan {
        table_id: TableId(0),
        table_name: "camaroes".into(),
        alias: None,
        schema: vec![field("camaroes.habitat_id", DataType::Integer)],
    };
    let right = scan_habitats();
    let on = AnalyzedExpr::Binary {
        left: Box::new(col_ref(0, 0, "habitat_id", DataType::Integer)),
        op: BinaryOp::Eq,
        right: Box::new(col_ref(1, 0, "id", DataType::Integer)),
        data_type: DataType::Boolean,
        span: span(),
    };
    let mut schema = left.schema().to_vec();
    schema.extend(right.schema().iter().cloned());
    let join = LogicalPlan::Join {
        join_type: JoinType::Inner,
        left: Box::new(left),
        right: Box::new(right),
        on: Some(on.clone()),
        schema,
    };
    let p = lower(&join).unwrap();
    assert!(p.shape().contains("NestedLoopJoin"), "{}", p.shape());
    match p {
        PhysicalPlan::NestedLoopJoin {
            join_type,
            on: got_on,
            left,
            right,
            ..
        } => {
            assert_eq!(join_type, JoinType::Inner);
            assert_eq!(got_on.as_ref(), Some(&on));
            assert_eq!(left.root_op(), "SeqScan");
            assert_eq!(right.root_op(), "SeqScan");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn preserves_operator_order_from_sql_pipeline() {
    let p = lower_sql(
        "BRINGME nome, tamanho FROM camaroes WHERE tamanho > 5 SORT BY tamanho DESC LIMIT 10;",
    );
    assert_eq!(p.shape(), "SeqScan/Filter/Project/Sort/Limit");

    let p = lower_sql("BRINGME nome FROM camaroes SORT BY tamanho DESC LIMIT 10;");
    assert_eq!(p.shape(), "SeqScan/Sort/Project/Limit");

    let p = lower_sql("BRINGME UNIQUE especie FROM camaroes SORT BY especie ASC;");
    assert_eq!(p.shape(), "SeqScan/Project/Distinct/Sort");
}

#[test]
fn preserves_expressions_projections_and_predicates() {
    let catalog = demo_catalog();
    let sql = "BRINGME nome AS n FROM camaroes WHERE tamanho > 5;";
    let logical = plan(&analyze(&parse(sql).unwrap(), &catalog).unwrap(), &catalog).unwrap();
    let physical = lower(&logical).unwrap();

    match (&logical, &physical) {
        (
            LogicalPlan::Project {
                items: l_items,
                input: l_in,
                ..
            },
            PhysicalPlan::Project {
                items: p_items,
                input: p_in,
                ..
            },
        ) => {
            assert_eq!(l_items, p_items);
            assert_eq!(p_items[0].output_name, "n");
            match (l_in.as_ref(), p_in.as_ref()) {
                (
                    LogicalPlan::Filter { predicate: lp, .. },
                    PhysicalPlan::Filter { predicate: pp, .. },
                ) => assert_eq!(lp, pp),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn multi_table_join_chain_preserves_left_deep_order() {
    let p = lower_sql(
        "BRINGME camaroes.nome, habitats.tipo
FROM camaroes
GLUE WITH habitats
  ON camaroes.habitat_id = habitats.id;",
    );
    assert_eq!(p.shape(), "SeqScan/NestedLoopJoin/Project");
    match p {
        PhysicalPlan::Project { input, schema, .. } => {
            assert_eq!(schema.len(), 2);
            match *input {
                PhysicalPlan::NestedLoopJoin {
                    join_type,
                    left,
                    right,
                    on,
                    ..
                } => {
                    assert_eq!(join_type, JoinType::Inner);
                    assert!(on.is_some());
                    assert_eq!(left.root_op(), "SeqScan");
                    assert_eq!(right.root_op(), "SeqScan");
                    match left.as_ref() {
                        PhysicalPlan::SeqScan { table_name, .. } => {
                            assert_eq!(table_name, "camaroes");
                        }
                        other => panic!("{other:?}"),
                    }
                    match right.as_ref() {
                        PhysicalPlan::SeqScan { table_name, .. } => {
                            assert_eq!(table_name, "habitats");
                        }
                        other => panic!("{other:?}"),
                    }
                }
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn aggregate_and_having_lower() {
    let p = lower_sql(
        "BRINGME especie, COUNT(*)
FROM camaroes
GROUP BY especie
HAVING COUNT(*) > 10
SORT BY especie ASC;",
    );
    assert_eq!(
        p.shape(),
        "SeqScan/HashAggregate/Filter/Project/Sort",
        "{}",
        p.shape()
    );
}

#[test]
fn rejects_cross_join_with_on() {
    let left = scan_habitats();
    let right = scan_habitats();
    let schema = {
        let mut s = left.schema().to_vec();
        s.extend(right.schema().iter().cloned());
        s
    };
    let bad = LogicalPlan::Join {
        join_type: JoinType::Cross,
        left: Box::new(left),
        right: Box::new(right),
        on: Some(lit_int(1)),
        schema,
    };
    let err = lower(&bad).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("CROSS"));
}

#[test]
fn rejects_inner_join_without_on() {
    let left = scan_habitats();
    let right = scan_habitats();
    let schema = {
        let mut s = left.schema().to_vec();
        s.extend(right.schema().iter().cloned());
        s
    };
    let bad = LogicalPlan::Join {
        join_type: JoinType::Inner,
        left: Box::new(left),
        right: Box::new(right),
        on: None,
        schema,
    };
    let err = lower(&bad).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("ON"));
}

#[test]
fn rejects_negative_limit_and_empty_sort() {
    let scan = scan_habitats();
    let schema = scan.schema().to_vec();
    let bad_limit = LogicalPlan::Limit {
        input: Box::new(scan.clone()),
        count: -1,
        schema: schema.clone(),
    };
    let err = lower(&bad_limit).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("LIMIT"));

    let bad_sort = LogicalPlan::Sort {
        input: Box::new(scan),
        keys: vec![],
        schema,
    };
    let err = lower(&bad_sort).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("Sort"));
}

#[test]
fn rejects_filter_schema_mismatch() {
    let scan = scan_habitats();
    let bad = LogicalPlan::Filter {
        input: Box::new(scan),
        predicate: lit_int(1),
        schema: vec![field("wrong", DataType::String)],
    };
    let err = lower(&bad).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("Filter"));
}

#[test]
fn rejects_project_items_schema_mismatch() {
    let scan = scan_habitats();
    let bad = LogicalPlan::Project {
        input: Box::new(scan),
        items: vec![AnalyzedSelectItem {
            expr: lit_int(1),
            output_name: "x".into(),
            alias: Some(Ident::unquoted("x")),
        }],
        schema: vec![
            field("x", DataType::Integer),
            field("extra", DataType::Integer),
        ],
    };
    let err = lower(&bad).unwrap_err();
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("Project"));
}

#[test]
fn schema_names_preserved_through_lower() {
    let p = lower_sql("BRINGME id, tipo FROM habitats;");
    let names: Vec<_> = p.schema().iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["id", "tipo"]);
}
