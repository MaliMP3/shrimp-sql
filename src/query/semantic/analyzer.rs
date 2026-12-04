use crate::error::{Error, Result};
use crate::query::ast::{
    BinaryOp, ColumnReference, Expression, FunctionArg, Ident, JoinType, Literal, SelectItem,
    SelectStatement, Statement, TableReference, UnaryOp,
};
use crate::query::lexer::token::Span;
use crate::query::semantic::analyzed::{
    AnalyzedExpr, AnalyzedFunctionArg, AnalyzedJoin, AnalyzedOrderBy, AnalyzedSelect,
    AnalyzedSelectItem, AnalyzedStatement, AnalyzedTableRef, ResolvedColumnRef, is_aggregate_name,
};
use crate::query::semantic::catalog::Catalog;
use crate::query::semantic::error::sem;
use crate::query::semantic::scope::{Scope, resolution_key};
use crate::query::semantic::types::DataType;

pub fn analyze(statement: &Statement, catalog: &dyn Catalog) -> Result<AnalyzedStatement> {
    match statement {
        Statement::Select(sel) => Ok(AnalyzedStatement::Select(Box::new(analyze_select(
            sel, catalog,
        )?))),
        Statement::Insert(s) => Err(Error::semantic(
            "ADD INTO is executed via run_sql / shell, not analyze()",
            s.span.line,
            s.span.column,
        )),
        Statement::CreateTable(s) => Err(Error::semantic(
            "HATCH TABLE is executed via run_sql / shell, not analyze()",
            s.span.line,
            s.span.column,
        )),
        Statement::Update(s) => Err(Error::semantic(
            "UPDATE is executed via run_sql / shell, not analyze()",
            s.span.line,
            s.span.column,
        )),
        Statement::Delete(s) => Err(Error::semantic(
            "FISH OUT is executed via run_sql / shell, not analyze()",
            s.span.line,
            s.span.column,
        )),
        Statement::DropTable(s) => Err(Error::semantic(
            "SINK TABLE is executed via run_sql / shell, not analyze()",
            s.span.line,
            s.span.column,
        )),
    }
}

pub fn analyze_select(sel: &SelectStatement, catalog: &dyn Catalog) -> Result<AnalyzedSelect> {
    let mut scope = Scope::new();

    let from = bind_table(&sel.from, catalog, &mut scope)?;
    let mut joins = Vec::with_capacity(sel.joins.len());
    for join in &sel.joins {
        let table = bind_table(&join.table, catalog, &mut scope)?;
        let on = match (&join.on, join.join_type) {
            (Some(expr), _) => {
                let analyzed = analyze_expr(expr, catalog, &scope)?;
                expect_boolean_like(&analyzed, "JOIN ON")?;
                if analyzed.contains_aggregate() {
                    return Err(sem(
                        "aggregate functions are not allowed in JOIN ON",
                        analyzed.span(),
                    ));
                }
                Some(analyzed)
            }
            (None, JoinType::Cross) => None,
            (None, _) => {
                return Err(sem("JOIN requires ON", join.span));
            }
        };
        joins.push(AnalyzedJoin {
            join_type: join.join_type,
            table,
            on,
            span: join.span,
        });
    }

    let selection = match &sel.selection {
        Some(expr) => {
            let analyzed = analyze_expr(expr, catalog, &scope)?;
            expect_boolean_like(&analyzed, "WHERE")?;
            if analyzed.contains_aggregate() {
                return Err(sem(
                    "aggregate functions are not allowed in WHERE",
                    analyzed.span(),
                ));
            }
            Some(analyzed)
        }
        None => None,
    };

    let group_by = sel
        .group_by
        .iter()
        .map(|e| analyze_expr(e, catalog, &scope))
        .collect::<Result<Vec<_>>>()?;
    for g in &group_by {
        if g.contains_aggregate() {
            return Err(sem(
                "aggregate functions are not allowed in GROUP BY",
                g.span(),
            ));
        }
    }

    let projection = expand_projection(&sel.projection, catalog, &scope)?;

    let having = match &sel.having {
        Some(expr) => {
            let analyzed = analyze_expr(expr, catalog, &scope)?;
            expect_boolean_like(&analyzed, "HAVING")?;
            Some(analyzed)
        }
        None => None,
    };

    let order_by = sel
        .order_by
        .iter()
        .map(|o| {
            Ok(AnalyzedOrderBy {
                expr: analyze_expr(&o.expr, catalog, &scope)?,
                ascending: o.ascending,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    check_aggregation(&projection, &group_by, &having, &order_by)?;

    Ok(AnalyzedSelect {
        distinct: sel.distinct,
        projection,
        from,
        joins,
        selection,
        group_by,
        having,
        order_by,
        offset: sel.offset,
        limit: sel.limit,
        span: sel.span,
    })
}

fn bind_table(
    table_ref: &TableReference,
    catalog: &dyn Catalog,
    scope: &mut Scope,
) -> Result<AnalyzedTableRef> {
    let key = resolution_key(&table_ref.name);
    let table_id = catalog
        .resolve_table(&key)
        .ok_or_else(|| sem(format!("unknown table '{key}'"), table_ref.span))?;
    let info = catalog.table(table_id).ok_or_else(|| {
        sem(
            format!("internal: missing table info for '{key}'"),
            table_ref.span,
        )
    })?;
    scope.push_source(
        table_id,
        info.name.clone(),
        table_ref.alias.as_ref(),
        table_ref.span,
    )?;
    Ok(AnalyzedTableRef {
        table_id,
        name: table_ref.name.clone(),
        alias: table_ref.alias.clone(),
        span: table_ref.span,
    })
}

fn expand_projection(
    items: &[SelectItem],
    catalog: &dyn Catalog,
    scope: &Scope,
) -> Result<Vec<AnalyzedSelectItem>> {
    let mut out = Vec::new();
    for item in items {
        match item {
            SelectItem::Star { span } => {
                if scope.sources().is_empty() {
                    return Err(sem("no tables in FROM for '*'", *span));
                }
                for source in scope.sources() {
                    let cols = catalog.columns(source.table_id).ok_or_else(|| {
                        sem(
                            format!("internal: missing columns for '{}'", source.table_name),
                            *span,
                        )
                    })?;
                    for col in cols {
                        out.push(AnalyzedSelectItem {
                            expr: AnalyzedExpr::Column {
                                column: ResolvedColumnRef {
                                    table_id: source.table_id,
                                    column_id: col.id,
                                    data_type: col.data_type,
                                    nullable: col.nullable,
                                    table_name: source.table_name.clone(),
                                    column_name: col.name.clone(),
                                },
                                span: *span,
                            },
                            output_name: col.name.clone(),
                            alias: None,
                        });
                    }
                }
            }
            SelectItem::Expression { expr, alias } => {
                if let Expression::Column(ColumnReference {
                    table: Some(table_ident),
                    name,
                    span,
                }) = expr
                {
                    if !name.quoted && name.text == "*" {
                        let qual = resolution_key(table_ident);
                        let source = scope
                            .sources()
                            .iter()
                            .find(|s| s.qualifier_key == qual)
                            .ok_or_else(|| {
                                sem(format!("unknown table or alias '{qual}'"), *span)
                            })?;
                        let cols = catalog.columns(source.table_id).ok_or_else(|| {
                            sem(
                                format!("internal: missing columns for '{}'", source.table_name),
                                *span,
                            )
                        })?;
                        for col in cols {
                            out.push(AnalyzedSelectItem {
                                expr: AnalyzedExpr::Column {
                                    column: ResolvedColumnRef {
                                        table_id: source.table_id,
                                        column_id: col.id,
                                        data_type: col.data_type,
                                        nullable: col.nullable,
                                        table_name: source.table_name.clone(),
                                        column_name: col.name.clone(),
                                    },
                                    span: *span,
                                },
                                output_name: col.name.clone(),
                                alias: None,
                            });
                        }
                        continue;
                    }
                }

                let analyzed = analyze_expr(expr, catalog, scope)?;
                let output_name = match alias {
                    Some(a) => a.text.clone(),
                    None => default_output_name(expr, &analyzed),
                };
                out.push(AnalyzedSelectItem {
                    expr: analyzed,
                    output_name,
                    alias: alias.clone(),
                });
            }
        }
    }
    Ok(out)
}

fn default_output_name(raw: &Expression, analyzed: &AnalyzedExpr) -> String {
    match (raw, analyzed) {
        (Expression::Column(c), _) => c.name.text.clone(),
        (Expression::Function { name, .. }, _) => name.text.clone(),
        (_, AnalyzedExpr::Column { column, .. }) => column.column_name.clone(),
        _ => "?column?".into(),
    }
}

pub(crate) fn analyze_expr(
    expr: &Expression,
    catalog: &dyn Catalog,
    scope: &Scope,
) -> Result<AnalyzedExpr> {
    match expr {
        Expression::Literal(lit) => {
            let span = Span {
                line: 1,
                column: 1,
                offset: 0,
            };

            Ok(AnalyzedExpr::Literal {
                value: lit.clone(),
                data_type: DataType::from_literal(lit),
                span,
            })
        }
        Expression::Column(col) => {
            if !col.name.quoted && col.name.text == "*" {
                return Err(sem(
                    "qualified '*' must appear only in the select list",
                    col.span,
                ));
            }
            let resolved =
                scope.resolve_column(catalog, col.table.as_ref(), &col.name, col.span)?;
            Ok(AnalyzedExpr::Column {
                column: resolved,
                span: col.span,
            })
        }
        Expression::Star { span } => Err(sem(
            "'*' is only valid in the select list or as COUNT(*)",
            *span,
        )),
        Expression::Unary { op, expr, span } => {
            let inner = analyze_expr(expr, catalog, scope)?;
            let data_type = check_unary(*op, &inner, *span)?;
            Ok(AnalyzedExpr::Unary {
                op: *op,
                expr: Box::new(inner),
                data_type,
                span: *span,
            })
        }
        Expression::Binary {
            left,
            op,
            right,
            span,
        } => {
            let l = analyze_expr(left, catalog, scope)?;
            let r = analyze_expr(right, catalog, scope)?;
            let data_type = check_binary(*op, &l, &r, *span)?;
            Ok(AnalyzedExpr::Binary {
                left: Box::new(l),
                op: *op,
                right: Box::new(r),
                data_type,
                span: *span,
            })
        }
        Expression::Function { name, args, span } => {
            analyze_function(name, args, *span, catalog, scope)
        }
    }
}

fn analyze_function(
    name: &Ident,
    args: &[FunctionArg],
    span: Span,
    catalog: &dyn Catalog,
    scope: &Scope,
) -> Result<AnalyzedExpr> {
    let fname = if name.quoted {
        name.text.clone()
    } else {
        name.text.to_ascii_lowercase()
    };

    if fname == "count" {
        if args.len() != 1 {
            return Err(sem(
                format!("COUNT expects 1 argument, found {}", args.len()),
                span,
            ));
        }
        let analyzed_args = match &args[0] {
            FunctionArg::Star => vec![AnalyzedFunctionArg::Star],
            FunctionArg::Expression(e) => {
                let inner = analyze_expr(e, catalog, scope)?;
                if inner.contains_aggregate() {
                    return Err(sem("nested aggregates are not allowed", inner.span()));
                }
                vec![AnalyzedFunctionArg::Expression(inner)]
            }
        };
        return Ok(AnalyzedExpr::Function {
            name: fname,
            args: analyzed_args,
            data_type: DataType::Integer,
            span,
        });
    }

    Err(sem(format!("unknown function '{fname}'"), span))
}

fn check_unary(op: UnaryOp, expr: &AnalyzedExpr, span: Span) -> Result<DataType> {
    let ty = expr.data_type();
    match op {
        UnaryOp::Not => {
            if !ty.is_boolean_like() {
                return Err(sem(
                    format!("NOT requires a boolean operand, found {ty:?}"),
                    span,
                ));
            }
            Ok(DataType::Boolean)
        }
        UnaryOp::Plus | UnaryOp::Minus => {
            if !ty.is_numeric() {
                return Err(sem(
                    format!("unary +/- requires a numeric operand, found {ty:?}"),
                    span,
                ));
            }
            Ok(if ty == DataType::Null {
                DataType::Integer
            } else {
                ty
            })
        }
    }
}

fn check_binary(
    op: BinaryOp,
    left: &AnalyzedExpr,
    right: &AnalyzedExpr,
    span: Span,
) -> Result<DataType> {
    let lt = left.data_type();
    let rt = right.data_type();
    match op {
        BinaryOp::And | BinaryOp::Or => {
            if !lt.is_boolean_like() || !rt.is_boolean_like() {
                return Err(sem(
                    format!("{op:?} requires boolean operands, found {lt:?} and {rt:?}"),
                    span,
                ));
            }
            Ok(DataType::Boolean)
        }
        BinaryOp::Eq
        | BinaryOp::Neq
        | BinaryOp::Lt
        | BinaryOp::Lte
        | BinaryOp::Gt
        | BinaryOp::Gte => {
            if !comparable(lt, rt) {
                return Err(sem(format!("cannot compare {lt:?} with {rt:?}"), span));
            }
            Ok(DataType::Boolean)
        }
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
            if !lt.is_numeric() || !rt.is_numeric() {
                return Err(sem(
                    format!("arithmetic requires numeric operands, found {lt:?} and {rt:?}"),
                    span,
                ));
            }
            Ok(numeric_result(lt, rt))
        }
    }
}

fn comparable(a: DataType, b: DataType) -> bool {
    if a == DataType::Null || b == DataType::Null {
        return true;
    }
    if a == b {
        return true;
    }
    a.is_numeric() && b.is_numeric()
}

fn numeric_result(a: DataType, b: DataType) -> DataType {
    if a == DataType::Float || b == DataType::Float {
        DataType::Float
    } else if a == DataType::Null && b == DataType::Null {
        DataType::Integer
    } else if a == DataType::Null {
        b
    } else if b == DataType::Null {
        a
    } else {
        DataType::Integer
    }
}

pub(crate) fn expect_boolean_like(expr: &AnalyzedExpr, clause: &str) -> Result<()> {
    if !expr.data_type().is_boolean_like() {
        return Err(sem(
            format!(
                "{clause} requires a boolean expression, found {:?}",
                expr.data_type()
            ),
            expr.span(),
        ));
    }
    Ok(())
}

fn check_aggregation(
    projection: &[AnalyzedSelectItem],
    group_by: &[AnalyzedExpr],
    having: &Option<AnalyzedExpr>,
    order_by: &[AnalyzedOrderBy],
) -> Result<()> {
    let has_group = !group_by.is_empty();
    let has_agg = projection.iter().any(|p| p.expr.contains_aggregate())
        || having.as_ref().is_some_and(|h| h.contains_aggregate())
        || order_by.iter().any(|o| o.expr.contains_aggregate());

    if !has_group && !has_agg {
        if let Some(h) = having {
            return Err(sem(
                "HAVING is only valid with GROUP BY or aggregate functions",
                h.span(),
            ));
        }
        return Ok(());
    }

    for item in projection {
        ensure_grouped_or_agg(&item.expr, group_by)?;
    }
    if let Some(h) = having {
        ensure_grouped_or_agg(h, group_by)?;
    }
    for o in order_by {
        ensure_grouped_or_agg(&o.expr, group_by)?;
    }
    Ok(())
}

fn ensure_grouped_or_agg(expr: &AnalyzedExpr, group_by: &[AnalyzedExpr]) -> Result<()> {
    if expr_allowed_in_grouped_context(expr, group_by) {
        return Ok(());
    }
    Err(sem(
        "expression must appear in GROUP BY or be used in an aggregate function",
        expr.span(),
    ))
}

fn expr_allowed_in_grouped_context(expr: &AnalyzedExpr, group_by: &[AnalyzedExpr]) -> bool {
    if group_by.iter().any(|g| exprs_match(g, expr)) {
        return true;
    }
    match expr {
        AnalyzedExpr::Literal { .. } => true,
        AnalyzedExpr::Function { name, args, .. } if is_aggregate_name(name) => {
            let _ = args;
            true
        }
        AnalyzedExpr::Function { args, .. } => args.iter().all(|a| match a {
            AnalyzedFunctionArg::Expression(e) => expr_allowed_in_grouped_context(e, group_by),
            AnalyzedFunctionArg::Star => true,
        }),
        AnalyzedExpr::Unary { expr, .. } => expr_allowed_in_grouped_context(expr, group_by),
        AnalyzedExpr::Binary { left, right, .. } => {
            expr_allowed_in_grouped_context(left, group_by)
                && expr_allowed_in_grouped_context(right, group_by)
        }
        AnalyzedExpr::Column { .. } => false,
    }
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
