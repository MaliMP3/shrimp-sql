use crate::error::Error;
use crate::query::lexer::token::Span;

pub fn sem(message: impl Into<String>, span: Span) -> Error {
    Error::semantic(message, span.line, span.column)
}
