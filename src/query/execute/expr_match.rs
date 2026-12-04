use crate::query::ast::Literal;
use crate::query::semantic::{AnalyzedExpr, AnalyzedFunctionArg};

pub(crate) fn exprs_match(a: &AnalyzedExpr, b: &AnalyzedExpr) -> bool {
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
        (Literal::Float(x), Literal::Float(y)) => x.to_bits() == y.to_bits(),
        (Literal::String(x), Literal::String(y)) => x == y,
        _ => false,
    }
}
