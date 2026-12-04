pub mod grammar;

pub use grammar::Parser;

use crate::error::Result;
use crate::query::ast::Statement;
use crate::query::lexer;

pub fn parse(source: &str) -> Result<Statement> {
    let tokens = lexer::tokenize(source)?;
    Parser::new(&tokens).parse_statement()
}
