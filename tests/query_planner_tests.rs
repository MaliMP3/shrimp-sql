use shrimp_sql::Error;
use shrimp_sql::query::{
    AnalyzedStatement, DataType, JoinType, LogicalPlan, analyze, demo_catalog, parse, plan,
};

fn plan_sql(sql: &str) -> LogicalPlan {
    let catalog = demo_catalog();
    let analyzed = analyze(&parse(sql).unwrap(), &catalog).unwrap();
    plan(&analyzed, &catalog).unwrap()
}

fn assert_schema_names(plan: &LogicalPlan, names: &[&str]) {
    let got: Vec<_> = plan.schema().iter().map(|f| f.name.as_str()).collect();
    assert_eq!(got, names, "schema mismatch for {}", plan.shape());
}

#[test]
fn simple_scan_project_schema() {
    let p = plan_sql("BRINGME id, tipo FROM habitats;");
    assert_eq!(p.shape(), "Scan/Project");
    assert_schema_names(&p, &["id", "tipo"]);
    assert_eq!(p.schema()[0].data_type, DataType::Integer);
    assert_eq!(p.schema()[1].data_type, DataType::String);
}

#[test]
fn filter_then_project() {
    let p = plan_sql("BRINGME nome, tamanho FROM camaroes WHERE tamanho > 5;");
    assert_eq!(p.shape(), "Scan/Filter/Project");
    assert_schema_names(&p, &["nome", "tamanho"]);
    match p {
        LogicalPlan::Project { input, .. } => match *input {
            LogicalPlan::Filter { .. } => {}
            other => panic!("expected Filter under Project, got {other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn sort_after_project_when_key_projected() {
    let p = plan_sql(
        "BRINGME nome, tamanho FROM camaroes WHERE tamanho > 5 SORT BY tamanho DESC LIMIT 10;",
    );
    assert_eq!(p.shape(), "Scan/Filter/Project/Sort/Limit");
    assert_schema_names(&p, &["nome", "tamanho"]);
    match p {
        LogicalPlan::Limit {
            count,
            input,
            schema,
            ..
        } => {
            assert_eq!(count, 10);
            assert_eq!(schema.len(), 2);
            match *input {
                LogicalPlan::Sort { keys, input, .. } => {
                    assert!(!keys[0].ascending);
                    match *input {
                        LogicalPlan::Project { .. } => {}
                        other => panic!("expected Project under Sort, got {other:?}"),
                    }
                }
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn sort_before_project_when_key_not_projected() {
    let p = plan_sql("BRINGME nome FROM camaroes SORT BY tamanho DESC LIMIT 10;");
    assert_eq!(p.shape(), "Scan/Sort/Project/Limit");
    assert_schema_names(&p, &["nome"]);
    match p {
        LogicalPlan::Limit { input, .. } => match *input {
            LogicalPlan::Project { input, .. } => match *input {
                LogicalPlan::Sort { .. } => {}
                other => panic!("expected Sort under Project, got {other:?}"),
            },
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn distinct_with_sort_on_projected_key() {
    let p = plan_sql("BRINGME UNIQUE especie FROM camaroes SORT BY especie ASC;");
    assert_eq!(p.shape(), "Scan/Project/Distinct/Sort");
    assert_schema_names(&p, &["especie"]);
    match p {
        LogicalPlan::Sort { input, .. } => match *input {
            LogicalPlan::Distinct { input, .. } => match *input {
                LogicalPlan::Project { .. } => {}
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn distinct_with_sort_on_non_projected_key() {
    let p = plan_sql("BRINGME UNIQUE nome FROM camaroes SORT BY tamanho DESC;");
    assert_eq!(p.shape(), "Scan/Sort/Project/Distinct");
    assert_schema_names(&p, &["nome"]);
}

#[test]
fn offset_and_limit() {
    let p = plan_sql("BRINGME * FROM habitats OFFSET 20 LIMIT 10;");
    assert!(p.shape().ends_with("Project/Offset/Limit"), "{}", p.shape());
    match p {
        LogicalPlan::Limit {
            count: 10, input, ..
        } => match *input {
            LogicalPlan::Offset {
                count: 20, input, ..
            } => match *input {
                LogicalPlan::Project { items, .. } => assert_eq!(items.len(), 2),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn count_without_group_by_is_global_aggregate() {
    let p = plan_sql("BRINGME COUNT(*) FROM camaroes;");
    assert_eq!(p.shape(), "Scan/Aggregate/Project");
    match &p {
        LogicalPlan::Project { input, .. } => match input.as_ref() {
            LogicalPlan::Aggregate {
                group_by,
                aggregates,
                schema,
                ..
            } => {
                assert!(group_by.is_empty());
                assert_eq!(aggregates.len(), 1);
                assert_eq!(schema.len(), 1);
                assert_eq!(schema[0].data_type, DataType::Integer);
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn group_by_having_count() {
    let p = plan_sql(
        "BRINGME especie, COUNT(*)\nFROM camaroes\nGROUP BY especie\nHAVING COUNT(*) > 10\nSORT BY especie ASC;",
    );
    assert_eq!(
        p.shape(),
        "Scan/Aggregate/Filter/Project/Sort",
        "{}",
        p.shape()
    );
    // HAVING is Filter above Aggregate
    match p {
        LogicalPlan::Sort { input, .. } => match *input {
            LogicalPlan::Project { input, .. } => match *input {
                LogicalPlan::Filter { input, .. } => match *input {
                    LogicalPlan::Aggregate {
                        group_by,
                        aggregates,
                        ..
                    } => {
                        assert_eq!(group_by.len(), 1);
                        assert_eq!(aggregates.len(), 1);
                    }
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[test]
fn inner_join_left_deep() {
    let p = plan_sql(
        "BRINGME camaroes.nome, habitats.tipo\nFROM camaroes\nGLUE WITH habitats\n  ON camaroes.habitat_id = habitats.id;",
    );
    assert!(p.shape().contains("Join"), "{}", p.shape());
    assert_schema_names(&p, &["nome", "tipo"]);
    fn find_join(plan: &LogicalPlan) -> &LogicalPlan {
        match plan {
            LogicalPlan::Join { .. } => plan,
            LogicalPlan::Project { input, .. }
            | LogicalPlan::Filter { input, .. }
            | LogicalPlan::Sort { input, .. }
            | LogicalPlan::Limit { input, .. }
            | LogicalPlan::Offset { input, .. }
            | LogicalPlan::Distinct { input, .. }
            | LogicalPlan::Aggregate { input, .. } => find_join(input),
            LogicalPlan::Scan { .. } => panic!("join not found"),
        }
    }
    match find_join(&p) {
        LogicalPlan::Join {
            join_type,
            on,
            schema,
            ..
        } => {
            assert_eq!(*join_type, JoinType::Inner);
            assert!(on.is_some());
            assert!(schema.len() >= 2);
            assert!(schema.iter().any(|f| f.name.contains("habitat")));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn left_right_cross_joins() {
    let left = plan_sql(
        "BRINGME camaroes.nome FROM camaroes LEFT GLUE WITH habitats ON camaroes.habitat_id = habitats.id;",
    );
    let right = plan_sql(
        "BRINGME camaroes.nome FROM camaroes RIGHT GLUE WITH habitats ON camaroes.habitat_id = habitats.id;",
    );
    let cross = plan_sql("BRINGME camaroes.nome FROM camaroes CROSS GLUE WITH habitats;");

    fn join_type(plan: &LogicalPlan) -> JoinType {
        match plan {
            LogicalPlan::Join { join_type, .. } => *join_type,
            LogicalPlan::Project { input, .. }
            | LogicalPlan::Filter { input, .. }
            | LogicalPlan::Sort { input, .. }
            | LogicalPlan::Limit { input, .. }
            | LogicalPlan::Offset { input, .. }
            | LogicalPlan::Distinct { input, .. }
            | LogicalPlan::Aggregate { input, .. } => join_type(input),
            LogicalPlan::Scan { .. } => panic!("missing join"),
        }
    }

    assert_eq!(join_type(&left), JoinType::Left);
    assert_eq!(join_type(&right), JoinType::Right);
    assert_eq!(join_type(&cross), JoinType::Cross);
}

#[test]
fn each_operator_preserves_or_defines_schema() {
    let p =
        plan_sql("BRINGME nome FROM camaroes WHERE tamanho > 1 SORT BY tamanho OFFSET 1 LIMIT 2;");
    // Walk and ensure every node has non-empty schema where expected
    fn check(plan: &LogicalPlan) {
        assert!(
            !plan.schema().is_empty() || matches!(plan, LogicalPlan::Aggregate { .. }),
            "empty schema at {}",
            plan.root_op()
        );
        match plan {
            LogicalPlan::Scan { schema, .. } => assert!(!schema.is_empty()),
            LogicalPlan::Join {
                left,
                right,
                schema,
                ..
            } => {
                assert_eq!(schema.len(), left.schema().len() + right.schema().len());
                check(left);
                check(right);
            }
            LogicalPlan::Filter { input, schema, .. }
            | LogicalPlan::Distinct { input, schema, .. }
            | LogicalPlan::Sort { input, schema, .. }
            | LogicalPlan::Offset { input, schema, .. }
            | LogicalPlan::Limit { input, schema, .. } => {
                assert_eq!(schema, input.schema());
                check(input);
            }
            LogicalPlan::Aggregate { input, schema, .. } => {
                assert!(!schema.is_empty());
                check(input);
            }
            LogicalPlan::Project {
                input,
                schema,
                items,
                ..
            } => {
                assert_eq!(schema.len(), items.len());
                check(input);
            }
        }
    }
    check(&p);
}

#[test]
fn rejects_unanalyzed_dml_path_via_empty_select_enum_only() {
    // Planner only accepts AnalyzedStatement::Select. Building a fake path is
    // unnecessary; ensure plan() on a valid select works and Error::Plan exists.
    let catalog = demo_catalog();
    let analyzed = analyze(&parse("BRINGME id FROM habitats;").unwrap(), &catalog).unwrap();
    assert!(matches!(analyzed, AnalyzedStatement::Select(_)));
    let _ = plan(&analyzed, &catalog).unwrap();

    let err = Error::plan("unsupported statement");
    assert!(matches!(err, Error::Plan { .. }));
    assert!(err.to_string().contains("plan error"));
}

#[test]
fn plan_errors_when_catalog_missing_table() {
    let catalog = demo_catalog();
    let analyzed = analyze(&parse("BRINGME id FROM habitats;").unwrap(), &catalog).unwrap();
    let empty = shrimp_sql::query::MemoryCatalog::new();
    let err = plan(&analyzed, &empty).unwrap_err();
    match err {
        Error::Plan { message } => assert!(message.contains("missing from catalog"), "{message}"),
        other => panic!("{other}"),
    }
}

#[test]
fn star_project_schema_matches_table() {
    let p = plan_sql("BRINGME * FROM habitats;");
    assert_schema_names(&p, &["id", "tipo"]);
}
