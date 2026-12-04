use crate::error::{Error, Result};
use crate::query::lexer::token::{Span, Token, TokenKind};

pub struct Scanner<'a> {
    source: &'a str,
    chars: Vec<char>,
    index: usize,
    line: u32,
    column: u32,
    offset: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            chars: source.chars().collect(),
            index: 0,
            line: 1,
            column: 1,
            offset: 0,
        }
    }

    pub fn tokenize(mut self) -> Result<Vec<Token>> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token()?;
            let is_eof = token.kind == TokenKind::Eof;
            tokens.push(token);
            if is_eof {
                break;
            }
        }
        Ok(tokens)
    }

    fn next_token(&mut self) -> Result<Token> {
        self.skip_trivia()?;
        let start = self.span();
        let Some(ch) = self.peek() else {
            return Ok(Token {
                kind: TokenKind::Eof,
                span: start,
                lexeme: String::new(),
            });
        };

        match ch {
            '(' => self.single(TokenKind::LParen, "("),
            ')' => self.single(TokenKind::RParen, ")"),
            ',' => self.single(TokenKind::Comma, ","),
            '.' => self.single(TokenKind::Dot, "."),
            ';' => self.single(TokenKind::Semicolon, ";"),
            '+' => self.single(TokenKind::Plus, "+"),
            '*' => self.single(TokenKind::Star, "*"),
            '%' => self.single(TokenKind::Percent, "%"),
            '/' => self.single(TokenKind::Slash, "/"),
            '-' => {
                self.bump();
                Ok(Token {
                    kind: TokenKind::Minus,
                    span: start,
                    lexeme: "-".into(),
                })
            }
            '=' => self.single(TokenKind::Eq, "="),
            '<' => {
                self.bump();
                if self.peek() == Some('>') {
                    self.bump();
                    Ok(Token {
                        kind: TokenKind::Neq,
                        span: start,
                        lexeme: "<>".into(),
                    })
                } else if self.peek() == Some('=') {
                    self.bump();
                    Ok(Token {
                        kind: TokenKind::Lte,
                        span: start,
                        lexeme: "<=".into(),
                    })
                } else {
                    Ok(Token {
                        kind: TokenKind::Lt,
                        span: start,
                        lexeme: "<".into(),
                    })
                }
            }
            '>' => {
                self.bump();
                if self.peek() == Some('=') {
                    self.bump();
                    Ok(Token {
                        kind: TokenKind::Gte,
                        span: start,
                        lexeme: ">=".into(),
                    })
                } else {
                    Ok(Token {
                        kind: TokenKind::Gt,
                        span: start,
                        lexeme: ">".into(),
                    })
                }
            }
            '!' => {
                self.bump();
                if self.peek() == Some('=') {
                    self.bump();
                    Ok(Token {
                        kind: TokenKind::Neq,
                        span: start,
                        lexeme: "!=".into(),
                    })
                } else {
                    Err(Error::lex("unexpected '!'", start.line, start.column))
                }
            }
            '\'' => self.string_literal(start),
            '"' => self.quoted_ident(start),
            c if c.is_ascii_digit() => self.number(start),
            c if is_ident_start(c) => self.ident_or_keyword(start),
            other => Err(Error::lex(
                format!("unexpected character {other:?}"),
                start.line,
                start.column,
            )),
        }
    }

    fn skip_trivia(&mut self) -> Result<()> {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('-') if self.peek_at(1) == Some('-') => {
                    self.bump();
                    self.bump();
                    while let Some(c) = self.peek() {
                        self.bump();
                        if c == '\n' {
                            break;
                        }
                    }
                }
                Some('/') if self.peek_at(1) == Some('*') => {
                    let start = self.span();
                    self.bump();
                    self.bump();
                    let mut closed = false;
                    while let Some(c) = self.peek() {
                        if c == '*' && self.peek_at(1) == Some('/') {
                            self.bump();
                            self.bump();
                            closed = true;
                            break;
                        }
                        self.bump();
                    }
                    if !closed {
                        return Err(Error::lex(
                            "unterminated block comment",
                            start.line,
                            start.column,
                        ));
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn single(&mut self, kind: TokenKind, lexeme: &str) -> Result<Token> {
        let span = self.span();
        self.bump();
        Ok(Token {
            kind,
            span,
            lexeme: lexeme.into(),
        })
    }

    fn string_literal(&mut self, start: Span) -> Result<Token> {
        self.bump();
        let mut value = String::new();
        loop {
            match self.peek() {
                None => {
                    return Err(Error::lex(
                        "unterminated string literal",
                        start.line,
                        start.column,
                    ));
                }
                Some('\'') => {
                    self.bump();
                    if self.peek() == Some('\'') {
                        self.bump();
                        value.push('\'');
                    } else {
                        break;
                    }
                }
                Some(c) => {
                    value.push(c);
                    self.bump();
                }
            }
        }
        let end = self.offset;
        Ok(Token {
            kind: TokenKind::String(value.clone()),
            span: start,
            lexeme: self.source[start.offset..end].to_string(),
        })
    }

    fn quoted_ident(&mut self, start: Span) -> Result<Token> {
        self.bump();
        let mut value = String::new();
        loop {
            match self.peek() {
                None => {
                    return Err(Error::lex(
                        "unterminated quoted identifier",
                        start.line,
                        start.column,
                    ));
                }
                Some('"') => {
                    self.bump();
                    if self.peek() == Some('"') {
                        self.bump();
                        value.push('"');
                    } else {
                        break;
                    }
                }
                Some(c) => {
                    value.push(c);
                    self.bump();
                }
            }
        }
        if value.is_empty() {
            return Err(Error::lex(
                "empty quoted identifier",
                start.line,
                start.column,
            ));
        }
        let end = self.offset;
        Ok(Token {
            kind: TokenKind::QuotedIdent(value.clone()),
            span: start,
            lexeme: self.source[start.offset..end].to_string(),
        })
    }

    fn number(&mut self, start: Span) -> Result<Token> {
        let mut raw = String::new();
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            raw.push(self.bump().unwrap());
        }
        let mut is_float = false;
        if self.peek() == Some('.') && matches!(self.peek_at(1), Some(c) if c.is_ascii_digit()) {
            is_float = true;
            raw.push(self.bump().unwrap());
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                raw.push(self.bump().unwrap());
            }
        }
        if is_float {
            let value: f64 = raw.parse().map_err(|_| {
                Error::lex(
                    format!("invalid float literal {raw}"),
                    start.line,
                    start.column,
                )
            })?;
            Ok(Token {
                kind: TokenKind::Float(value),
                span: start,
                lexeme: raw,
            })
        } else {
            let value: i64 = raw.parse().map_err(|_| {
                Error::lex(
                    format!("invalid integer literal {raw}"),
                    start.line,
                    start.column,
                )
            })?;
            Ok(Token {
                kind: TokenKind::Integer(value),
                span: start,
                lexeme: raw,
            })
        }
    }

    fn ident_or_keyword(&mut self, start: Span) -> Result<Token> {
        let mut raw = String::new();
        while matches!(self.peek(), Some(c) if is_ident_continue(c)) {
            raw.push(self.bump().unwrap());
        }
        let kind = TokenKind::keyword(&raw).unwrap_or_else(|| TokenKind::Ident(raw.clone()));
        Ok(Token {
            kind,
            span: start,
            lexeme: raw,
        })
    }

    fn span(&self) -> Span {
        Span {
            line: self.line,
            column: self.column,
            offset: self.offset,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.index).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.index + ahead).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.chars.get(self.index).copied()?;
        self.index += 1;
        self.offset += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
