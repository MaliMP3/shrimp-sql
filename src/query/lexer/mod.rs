pub mod scanner;
pub mod token;

pub use scanner::Scanner;
pub use token::{Span, Token, TokenKind};

use crate::error::Result;

pub fn tokenize(source: &str) -> Result<Vec<Token>> {
    Scanner::new(source).tokenize()
}
