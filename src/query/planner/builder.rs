use crate::error::Result;
use crate::query::ast::Literal;
use crate::query::planner::error::plan_err;
use crate::query::planner::logical_plan::{AggregateOutput, LogicalField, LogicalPlan};
use crate::query::semantic::{
    AnalyzedExpr, AnalyzedFunctionArg, AnalyzedJoin, AnalyzedOrderBy, AnalyzedSelect,
    AnalyzedSelectItem, AnalyzedStatement, AnalyzedTableRef, Catalog, is_aggregate_name,
};

pub fn plan(statement: &AnalyzedStatement, catalog: &dyn Catalog) -> Result<LogicalPlan> {
    match statement {
        AnalyzedStatement::Select(sel) => plan_select(sel, catalog),
    }
}

pub fn plan_select(sel: &AnalyzedSelect, catalog: &dyn Catalog) -> Result<LogicalPlan> {
    let mut input = build_scan(&sel.from, catalog)?;
    for join in &sel.joins {
        input = build_join(input, join, catalog)?;
    }

    if let Some(pred) = &sel.selection {
        let schema = input.schema().to_vec();
        input = LogicalPlan::Filter {
            input: Box::new(input),
            predicate: pred.clone(),
            schema,
        };
    }

    let needs_aggregate = !sel.group_by.is_empty()
        || sel.projection.iter().any(|p| p.expr.contains_aggregate())
        || sel.having.as_ref().is_some_and(|h| h.contains_aggregate())
        || sel.order_by.iter().any(|o| o.expr.contains_aggregate());

    if needs_aggregate {
        input = build_aggregate(input, sel)?;
        if let Some(pred) = &sel.having {
            let schema = input.schema().to_vec();
            input = LogicalPlan::Filter {
                input: Box::new(input),
                predicate: pred.clone(),
                schema,
            };
        }
    } else if sel.having.is_some() {
        return Err(plan_err(
            "HAVING without aggregation is not representable (should have failed semantic analysis)",
        ));
    }

    let sort_covered = sel
        .order_by
        .iter()
        .all(|o| projection_covers(&sel.projection, &o.expr));

    if sort_covered {
        input = project(input, &sel.projection);
        if sel.distinct {
            input = distinct(input);
        }
        if !sel.order_by.is_empty() {
            input = sort(input, &sel.order_by);
        }
    } else {
        if !sel.order_by.is_empty() {
            input = sort(input, &sel.order_by);
        }
        input = project(input, &sel.projection);
        if sel.distinct {
            input = distinct(input);
        }
    }

    if let Some(count) = sel.offset {
        if count < 0 {
            return Err(plan_err(format!(
                "OFFSET must be non-negative, got {count}"
            )));
        }
        let schema = input.schema().to_vec();
        input = LogicalPlan::Offset {
            input: Box::new(input),
            count,
            schema,
        };
    }

    if let Some(count) = sel.limit {
        if count < 0 {
            return Err(plan_err(format!("LIMIT must be non-negative, got {count}")));
        }
        let schema = input.schema().to_vec();
        input = LogicalPlan::Limit {
            input: Box::new(input),
            count,
            schema,
        };
    }

    Ok(input)
}

fn build_scan(table: &AnalyzedTableRef, catalog: &dyn Catalog) -> Result<LogicalPlan> {
    let info = catalog.table(table.table_id).ok_or_else(|| {
        plan_err(format!(
            "analyzed table id {} is missing from catalog",
            table.table_id.0
        ))
    })?;
    let qualifier = table
        .alias
        .as_ref()
        .map(|a| a.text.as_str())
        .unwrap_or(info.name.as_str());
    let schema = info
        .columns
        .iter()
        .map(|c| LogicalField {
            name: format!("{qualifier}.{}", c.name),
            data_type: c.data_type,
        })
        .collect();
    Ok(LogicalPlan::Scan {
        table_id: table.table_id,
        table_name: info.name.clone(),
        alias: table.alias.clone(),
        schema,
    })
}

fn build_join(
    left: LogicalPlan,
    join: &AnalyzedJoin,
    catalog: &dyn Catalog,
) -> Result<LogicalPlan> {
    let right = build_scan(&join.table, catalog)?;
    match (join.join_type, &join.on) {
        (crate::query::ast::JoinType::Cross, Some(_)) => {
            return Err(plan_err("CROSS JOIN must not have ON in logical plan"));
        }
        (crate::query::ast::JoinType::Cross, None) => {}
        (_, None) => {
            return Err(plan_err("non-CROSS JOIN requires ON in logical plan"));
        }
        (_, Some(_)) => {}
    }
    let mut schema = left.schema().to_vec();
    schema.extend(right.schema().iter().cloned());
    Ok(LogicalPlan::Join {
        join_type: join.join_type,
        left: Box::new(left),
        right: Box::new(right),
        on: join.on.clone(),
        schema,
    })
}

fn build_aggregate(input: LogicalPlan, sel: &AnalyzedSelect) -> Result<LogicalPlan> {
    let mut aggregates = Vec::new();
    for item in &sel.projection {
        collect_aggregates(&item.expr, &item.output_name, &mut aggregates);
    }
    if let Some(having) = &sel.having {
        collect_aggregates(having, "having_agg", &mut aggregates);
    }
    for ob in &sel.order_by {
        collect_aggregates(&ob.expr, "order_agg", &mut aggregates);
    }

    if aggregates.is_empty() && sel.group_by.is_empty() {
        return Err(plan_err(
            "aggregate plan requested but no GROUP BY or aggregate functions found",
        ));
    }

    let mut schema = Vec::new();
    for (i, g) in sel.group_by.iter().enumerate() {
        schema.push(LogicalField {
            name: group_key_name(g, i),
            data_type: g.data_type(),
        });
    }
    for agg in &aggregates {
        schema.push(LogicalField {
            name: agg.output_name.clone(),
            data_type: agg.expr.data_type(),
        });
    }

    Ok(LogicalPlan::Aggregate {
        input: Box::new(input),
        group_by: sel.group_by.clone(),
        aggregates,
        schema,
    })
}

fn group_key_name(expr: &AnalyzedExpr, index: usize) -> String {
    match expr {
        AnalyzedExpr::Column { column, .. } => column.column_name.clone(),
        _ => format!("group_{index}"),
    }
}

fn collect_aggregates(expr: &AnalyzedExpr, fallback_name: &str, out: &mut Vec<AggregateOutput>) {
    match expr {
        AnalyzedExpr::Function { name, args, .. } if is_aggregate_name(name) => {
            if !out.iter().any(|a| exprs_match(&a.expr, expr)) {
                let output_name = if fallback_name == "having_agg" || fallback_name == "order_agg" {
                    format!("{name}_{}", out.len())
                } else {
                    fallback_name.to_string()
                };
                let _ = args;
                out.push(AggregateOutput {
                    expr: expr.clone(),
                    output_name,
                });
            }
        }
        AnalyzedExpr::Unary { expr, .. } => collect_aggregates(expr, fallback_name, out),
        AnalyzedExpr::Binary { left, right, .. } => {
            collect_aggregates(left, fallback_name, out);
            collect_aggregates(right, fallback_name, out);
        }
        AnalyzedExpr::Function { args, .. } => {
            for arg in args {
                if let AnalyzedFunctionArg::Expression(e) = arg {
                    collect_aggregates(e, fallback_name, out);
                }
            }
        }
        AnalyzedExpr::Literal { .. } | AnalyzedExpr::Column { .. } => {}
    }
}

fn project(input: LogicalPlan, items: &[AnalyzedSelectItem]) -> LogicalPlan {
    let schema = items
        .iter()
        .map(|item| LogicalField {
            name: item.output_name.clone(),
            data_type: item.expr.data_type(),
        })
        .collect();
    LogicalPlan::Project {
        input: Box::new(input),
        items: items.to_vec(),
        schema,
    }
}

fn distinct(input: LogicalPlan) -> LogicalPlan {
    let schema = input.schema().to_vec();
    LogicalPlan::Distinct {
        input: Box::new(input),
        schema,
    }
}

fn sort(input: LogicalPlan, keys: &[AnalyzedOrderBy]) -> LogicalPlan {
    let schema = input.schema().to_vec();
    LogicalPlan::Sort {
        input: Box::new(input),
        keys: keys.to_vec(),
        schema,
    }
}

fn projection_covers(projection: &[AnalyzedSelectItem], expr: &AnalyzedExpr) -> bool {
    projection.iter().any(|item| exprs_match(&item.expr, expr))
}

fn exprs_match(a: &AnalyzedExpr, b: &AnalyzedExpr) -> bool {
    match (a, b) {
        (AnalyzedExpr::Column { column: ca, .. }, AnalyzedExpr::Column { column: cb, .. }) => {
            ca.table_id == cb.table_id && ca.column_id == cb.column_id
        }
        (AnalyzedExpr::Literal { value: va, .. }, AnalyzedExpr::Literal { value: vb, .. }) => {
            literals_eq(va, vb)
        }
        (
            AnalyzedExpr::Unary {
                op: oa, expr: ea, ..
            },
            AnalyzedExpr::Unary {
                op: ob, expr: eb, ..
            },
        ) => oa == ob && exprs_match(ea, eb),
        (
            AnalyzedExpr::Binary {
                left: la,
                op: oa,
                right: ra,
                ..
            },
            AnalyzedExpr::Binary {
                left: lb,
                op: ob,
                right: rb,
                ..
            },
        ) => oa == ob && exprs_match(la, lb) && exprs_match(ra, rb),
        (
            AnalyzedExpr::Function {
                name: na, args: aa, ..
            },
            AnalyzedExpr::Function {
                name: nb, args: ab, ..
            },
        ) => {
            na == nb
                && aa.len() == ab.len()
                && aa.iter().zip(ab.iter()).all(|(x, y)| match (x, y) {
                    (AnalyzedFunctionArg::Star, AnalyzedFunctionArg::Star) => true,
                    (AnalyzedFunctionArg::Expression(ex), AnalyzedFunctionArg::Expression(ey)) => {
                        exprs_match(ex, ey)
                    }
                    _ => false,
                })
        }
        _ => false,
    }
}

fn literals_eq(a: &Literal, b: &Literal) -> bool {
    match (a, b) {
        (Literal::Null, Literal::Null) => true,
        (Literal::Boolean(x), Literal::Boolean(y)) => x == y,
        (Literal::Integer(x), Literal::Integer(y)) => x == y,
        (Literal::Float(x), Literal::Float(y)) => x == y,
        (Literal::String(x), Literal::String(y)) => x == y,
        _ => false,
    }
}
