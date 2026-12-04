use crate::error::{Error, Result};
use crate::query::ast::Ident;
use crate::query::lexer::token::Span;
use crate::query::semantic::analyzed::ResolvedColumnRef;
use crate::query::semantic::catalog::{Catalog, TableId};

#[derive(Debug, Clone)]
pub struct SourceBinding {
    pub table_id: TableId,

    pub qualifier_key: String,
    pub table_name: String,
}

#[derive(Debug, Default)]
pub struct Scope {
    sources: Vec<SourceBinding>,
}

impl Scope {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_source(
        &mut self,
        table_id: TableId,
        table_name: String,
        alias: Option<&Ident>,
        span: Span,
    ) -> Result<()> {
        let qualifier_key = match alias {
            Some(a) => resolution_key(a),
            None => table_name.clone(),
        };
        if self
            .sources
            .iter()
            .any(|s| s.qualifier_key == qualifier_key)
        {
            return Err(Error::semantic(
                format!("duplicate table name or alias '{qualifier_key}'"),
                span.line,
                span.column,
            ));
        }
        self.sources.push(SourceBinding {
            table_id,
            qualifier_key,
            table_name,
        });
        Ok(())
    }

    pub fn sources(&self) -> &[SourceBinding] {
        &self.sources
    }

    pub fn resolve_column(
        &self,
        catalog: &dyn Catalog,
        table: Option<&Ident>,
        name: &Ident,
        span: Span,
    ) -> Result<ResolvedColumnRef> {
        let col_key = resolution_key(name);
        if col_key == "*" {
            return Err(Error::semantic(
                "bare '*' is not a column reference here",
                span.line,
                span.column,
            ));
        }

        if let Some(table_ident) = table {
            let qual = resolution_key(table_ident);
            let source = self
                .sources
                .iter()
                .find(|s| s.qualifier_key == qual)
                .ok_or_else(|| {
                    Error::semantic(
                        format!("unknown table or alias '{qual}'"),
                        span.line,
                        span.column,
                    )
                })?;
            return lookup_column(catalog, source, &col_key, span);
        }

        let mut matches: Vec<ResolvedColumnRef> = Vec::new();
        for source in &self.sources {
            if let Some(resolved) = try_lookup_column(catalog, source, &col_key) {
                matches.push(resolved);
            }
        }
        match matches.len() {
            0 => Err(Error::semantic(
                format!("unknown column '{col_key}'"),
                span.line,
                span.column,
            )),
            1 => Ok(matches.remove(0)),
            _ => Err(Error::semantic(
                format!("ambiguous column '{col_key}'"),
                span.line,
                span.column,
            )),
        }
    }
}

pub fn resolution_key(ident: &Ident) -> String {
    if ident.quoted {
        ident.text.clone()
    } else {
        ident.text.to_ascii_lowercase()
    }
}

fn try_lookup_column(
    catalog: &dyn Catalog,
    source: &SourceBinding,
    col_key: &str,
) -> Option<ResolvedColumnRef> {
    let column_id = catalog.resolve_column(source.table_id, col_key)?;
    let info = catalog.column(source.table_id, column_id)?;
    Some(ResolvedColumnRef {
        table_id: source.table_id,
        column_id,
        data_type: info.data_type,
        nullable: info.nullable,
        table_name: source.table_name.clone(),
        column_name: info.name.clone(),
    })
}

fn lookup_column(
    catalog: &dyn Catalog,
    source: &SourceBinding,
    col_key: &str,
    span: Span,
) -> Result<ResolvedColumnRef> {
    try_lookup_column(catalog, source, col_key).ok_or_else(|| {
        Error::semantic(
            format!(
                "unknown column '{col_key}' in table '{}'",
                source.table_name
            ),
            span.line,
            span.column,
        )
    })
}
