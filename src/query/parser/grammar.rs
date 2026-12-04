use crate::error::{Error, Result};
use crate::query::ast::{
    BinaryOp, ColumnDefinition, ColumnReference, CreateTableStatement, DeleteStatement,
    DropTableStatement, Expression, FunctionArg, InsertStatement, JoinClause, JoinType, Literal,
    OrderByClause, SelectItem, SelectStatement, Statement, TableReference, UnaryOp,
    UpdateStatement,
};
use crate::query::lexer::token::{Span, Token, TokenKind};

pub struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, index: 0 }
    }

    pub fn parse_statement(&mut self) -> Result<Statement> {
        let stmt = match self.current_kind() {
            TokenKind::BringMe => Statement::Select(Box::new(self.parse_select()?)),
            TokenKind::Add => Statement::Insert(self.parse_insert()?),
            TokenKind::Hatch => Statement::CreateTable(self.parse_create_table()?),
            TokenKind::Update => Statement::Update(self.parse_update()?),
            TokenKind::Fish => Statement::Delete(self.parse_delete()?),
            TokenKind::Sink => Statement::DropTable(self.parse_drop_table()?),
            _ => {
                let span = self.current_span();
                return Err(Error::parse(
                    format!("expected statement, found {}", self.current_lexeme()),
                    span.line,
                    span.column,
                ));
            }
        };
        self.expect(TokenKind::Semicolon, "expected ';' at end of statement")?;
        if !matches!(self.current_kind(), TokenKind::Eof) {
            let span = self.current_span();
            return Err(Error::parse(
                format!(
                    "unexpected token after statement: {}",
                    self.current_lexeme()
                ),
                span.line,
                span.column,
            ));
        }
        Ok(stmt)
    }

    fn parse_select(&mut self) -> Result<SelectStatement> {
        let start = self.current_span();
        self.expect_kind(TokenKind::BringMe, "expected BRINGME")?;
        let distinct = self.match_kind(TokenKind::Unique);
        let projection = self.parse_select_list()?;
        self.expect_kind(TokenKind::From, "expected FROM")?;
        let from = self.parse_table_reference()?;
        let mut joins = Vec::new();
        while self.is_join_start() {
            joins.push(self.parse_join_clause()?);
        }
        let selection = if self.match_kind(TokenKind::Where) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        let group_by = if self.match_kind(TokenKind::Group) {
            self.expect_kind(TokenKind::By, "expected BY after GROUP")?;
            self.parse_expression_list()?
        } else {
            Vec::new()
        };
        let having = if self.match_kind(TokenKind::Having) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        let order_by = if self.match_kind(TokenKind::Sort) {
            self.expect_kind(TokenKind::By, "expected BY after SORT")?;
            self.parse_order_list()?
        } else {
            Vec::new()
        };
        let offset = if self.match_kind(TokenKind::Offset) {
            Some(self.expect_non_negative_integer("OFFSET")?)
        } else {
            None
        };
        let limit = if self.match_kind(TokenKind::Limit) {
            Some(self.expect_non_negative_integer("LIMIT")?)
        } else {
            None
        };
        Ok(SelectStatement {
            distinct,
            projection,
            from,
            joins,
            selection,
            group_by,
            having,
            order_by,
            offset,
            limit,
            span: start,
        })
    }

    fn parse_select_list(&mut self) -> Result<Vec<SelectItem>> {
        let mut items = Vec::new();
        loop {
            items.push(self.parse_select_item()?);
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn parse_select_item(&mut self) -> Result<SelectItem> {
        if matches!(self.current_kind(), TokenKind::Star) {
            let span = self.current_span();
            self.bump();
            return Ok(SelectItem::Star { span });
        }
        let expr = self.parse_expression()?;
        let alias = if self.match_kind(TokenKind::As) {
            Some(self.expect_ident_name("expected alias after AS")?)
        } else if matches!(
            self.current_kind(),
            TokenKind::Ident(_) | TokenKind::QuotedIdent(_)
        ) {
            Some(self.expect_ident_name("expected alias")?)
        } else {
            None
        };
        Ok(SelectItem::Expression { expr, alias })
    }

    fn is_join_start(&self) -> bool {
        matches!(
            self.current_kind(),
            TokenKind::Glue
                | TokenKind::Inner
                | TokenKind::Left
                | TokenKind::Right
                | TokenKind::Cross
        )
    }

    fn parse_join_clause(&mut self) -> Result<JoinClause> {
        let start = self.current_span();
        let join_type = if self.match_kind(TokenKind::Inner) {
            JoinType::Inner
        } else if self.match_kind(TokenKind::Left) {
            JoinType::Left
        } else if self.match_kind(TokenKind::Right) {
            JoinType::Right
        } else if self.match_kind(TokenKind::Cross) {
            JoinType::Cross
        } else {
            JoinType::Inner
        };
        self.expect_kind(TokenKind::Glue, "expected GLUE")?;
        self.expect_kind(TokenKind::With, "expected WITH after GLUE")?;
        let table = self.parse_table_reference()?;
        let on = if self.match_kind(TokenKind::On) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        if join_type != JoinType::Cross && on.is_none() {
            let label = match join_type {
                JoinType::Inner => "INNER GLUE WITH / GLUE WITH",
                JoinType::Left => "LEFT GLUE WITH",
                JoinType::Right => "RIGHT GLUE WITH",
                JoinType::Cross => "CROSS GLUE WITH",
            };
            return Err(Error::parse(
                format!("{label} requires ON"),
                start.line,
                start.column,
            ));
        }
        if join_type == JoinType::Cross && on.is_some() {
            return Err(Error::parse(
                "CROSS GLUE WITH must not have ON",
                start.line,
                start.column,
            ));
        }
        Ok(JoinClause {
            join_type,
            table,
            on,
            span: start,
        })
    }

    fn parse_table_reference(&mut self) -> Result<TableReference> {
        let span = self.current_span();
        let name = self.expect_ident_name("expected table name")?;
        let alias = if self.match_kind(TokenKind::As)
            || matches!(
                self.current_kind(),
                TokenKind::Ident(_) | TokenKind::QuotedIdent(_)
            ) {
            Some(self.expect_ident_name("expected table alias")?)
        } else {
            None
        };
        Ok(TableReference { name, alias, span })
    }

    fn parse_order_list(&mut self) -> Result<Vec<OrderByClause>> {
        let mut items = Vec::new();
        loop {
            let expr = self.parse_expression()?;
            let ascending = if self.match_kind(TokenKind::Desc) {
                false
            } else {
                let _ = self.match_kind(TokenKind::Asc);
                true
            };
            items.push(OrderByClause { expr, ascending });
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn parse_expression_list(&mut self) -> Result<Vec<Expression>> {
        let mut items = Vec::new();
        loop {
            items.push(self.parse_expression()?);
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn parse_expression(&mut self) -> Result<Expression> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expression> {
        let mut left = self.parse_and()?;
        while self.match_kind(TokenKind::Or) {
            let span = self.previous_span();
            let right = self.parse_and()?;
            left = Expression::Binary {
                left: Box::new(left),
                op: BinaryOp::Or,
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expression> {
        let mut left = self.parse_not()?;
        while self.match_kind(TokenKind::And) {
            let span = self.previous_span();
            let right = self.parse_not()?;
            left = Expression::Binary {
                left: Box::new(left),
                op: BinaryOp::And,
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expression> {
        if self.match_kind(TokenKind::Not) {
            let span = self.previous_span();
            let expr = self.parse_not()?;
            return Ok(Expression::Unary {
                op: UnaryOp::Not,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<Expression> {
        let mut left = self.parse_term()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::Eq => BinaryOp::Eq,
                TokenKind::Neq => BinaryOp::Neq,
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::Lte => BinaryOp::Lte,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Gte => BinaryOp::Gte,
                _ => break,
            };
            let span = self.current_span();
            self.bump();
            let right = self.parse_term()?;
            left = Expression::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expression> {
        let mut left = self.parse_factor()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            let span = self.current_span();
            self.bump();
            let right = self.parse_factor()?;
            left = Expression::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_factor(&mut self) -> Result<Expression> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.current_kind() {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Mod,
                _ => break,
            };
            let span = self.current_span();
            self.bump();
            let right = self.parse_unary()?;
            left = Expression::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
                span,
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expression> {
        if self.match_kind(TokenKind::Plus) {
            let span = self.previous_span();
            let expr = self.parse_unary()?;
            return Ok(Expression::Unary {
                op: UnaryOp::Plus,
                expr: Box::new(expr),
                span,
            });
        }
        if self.match_kind(TokenKind::Minus) {
            let span = self.previous_span();
            let expr = self.parse_unary()?;
            return Ok(Expression::Unary {
                op: UnaryOp::Minus,
                expr: Box::new(expr),
                span,
            });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expression> {
        let span = self.current_span();
        match self.current_kind().clone() {
            TokenKind::Null => {
                self.bump();
                Ok(Expression::Literal(Literal::Null))
            }
            TokenKind::True => {
                self.bump();
                Ok(Expression::Literal(Literal::Boolean(true)))
            }
            TokenKind::False => {
                self.bump();
                Ok(Expression::Literal(Literal::Boolean(false)))
            }
            TokenKind::Integer(v) => {
                self.bump();
                Ok(Expression::Literal(Literal::Integer(v)))
            }
            TokenKind::Float(v) => {
                self.bump();
                Ok(Expression::Literal(Literal::Float(v)))
            }
            TokenKind::String(v) => {
                self.bump();
                Ok(Expression::Literal(Literal::String(v)))
            }
            TokenKind::Star => {
                self.bump();
                Ok(Expression::Star { span })
            }
            TokenKind::LParen => {
                self.bump();
                let expr = self.parse_expression()?;
                self.expect_kind(TokenKind::RParen, "expected ')'")?;
                Ok(expr)
            }
            TokenKind::Ident(_) | TokenKind::QuotedIdent(_) => self.parse_ident_expr(),
            other => Err(Error::parse(
                format!("unexpected token in expression: {other:?}"),
                span.line,
                span.column,
            )),
        }
    }

    fn parse_ident_expr(&mut self) -> Result<Expression> {
        let span = self.current_span();
        let first = self.expect_ident_name("expected identifier")?;
        if self.match_kind(TokenKind::LParen) {
            let args = self.parse_function_args()?;
            self.expect_kind(TokenKind::RParen, "expected ')' after function arguments")?;
            return Ok(Expression::Function {
                name: first,
                args,
                span,
            });
        }
        if self.match_kind(TokenKind::Dot) {
            if self.match_kind(TokenKind::Star) {
                return Ok(Expression::Column(ColumnReference {
                    table: Some(first),
                    name: crate::query::ast::Ident::unquoted("*"),
                    span,
                }));
            }
            let second = self.expect_ident_name("expected column name after '.'")?;
            return Ok(Expression::Column(ColumnReference {
                table: Some(first),
                name: second,
                span,
            }));
        }
        Ok(Expression::Column(ColumnReference {
            table: None,
            name: first,
            span,
        }))
    }

    fn parse_function_args(&mut self) -> Result<Vec<FunctionArg>> {
        if matches!(self.current_kind(), TokenKind::RParen) {
            return Ok(Vec::new());
        }
        let mut args = Vec::new();
        loop {
            if matches!(self.current_kind(), TokenKind::Star) {
                self.bump();
                args.push(FunctionArg::Star);
            } else {
                args.push(FunctionArg::Expression(self.parse_expression()?));
            }
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        Ok(args)
    }

    fn parse_insert(&mut self) -> Result<InsertStatement> {
        let span = self.current_span();
        self.expect_kind(TokenKind::Add, "expected ADD")?;
        self.expect_kind(TokenKind::Into, "expected INTO after ADD")?;
        let table = self.expect_ident_name("expected table name after ADD INTO")?;
        self.expect_kind(TokenKind::LParen, "expected '(' after table name")?;
        let mut columns = Vec::new();
        loop {
            columns.push(self.expect_ident_name("expected column name")?.text.clone());
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        self.expect_kind(TokenKind::RParen, "expected ')' after column list")?;
        self.expect_kind(TokenKind::Values, "expected VALUES")?;
        let mut values = Vec::new();
        loop {
            self.expect_kind(TokenKind::LParen, "expected '(' to start VALUES row")?;
            let mut row = Vec::new();
            loop {
                row.push(self.parse_insert_value()?);
                if !self.match_kind(TokenKind::Comma) {
                    break;
                }
            }
            self.expect_kind(TokenKind::RParen, "expected ')' to end VALUES row")?;
            values.push(row);
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        if columns.is_empty() {
            return Err(Error::parse(
                "ADD INTO requires at least one column",
                span.line,
                span.column,
            ));
        }
        for row in &values {
            if row.len() != columns.len() {
                return Err(Error::parse(
                    format!(
                        "VALUES row has {} values but {} columns were listed",
                        row.len(),
                        columns.len()
                    ),
                    span.line,
                    span.column,
                ));
            }
        }
        Ok(InsertStatement {
            table: table.text,
            columns,
            values,
            span,
        })
    }

    fn parse_insert_value(&mut self) -> Result<Expression> {
        let span = self.current_span();
        match self.current_kind().clone() {
            TokenKind::Null => {
                self.bump();
                Ok(Expression::Literal(Literal::Null))
            }
            TokenKind::True => {
                self.bump();
                Ok(Expression::Literal(Literal::Boolean(true)))
            }
            TokenKind::False => {
                self.bump();
                Ok(Expression::Literal(Literal::Boolean(false)))
            }
            TokenKind::Integer(v) => {
                self.bump();
                Ok(Expression::Literal(Literal::Integer(v)))
            }
            TokenKind::Float(v) => {
                self.bump();
                Ok(Expression::Literal(Literal::Float(v)))
            }
            TokenKind::String(s) => {
                self.bump();
                Ok(Expression::Literal(Literal::String(s)))
            }
            TokenKind::Minus => {
                self.bump();
                match self.current_kind().clone() {
                    TokenKind::Integer(v) => {
                        self.bump();
                        let neg = v.checked_neg().ok_or_else(|| {
                            Error::parse("integer literal overflow", span.line, span.column)
                        })?;
                        Ok(Expression::Literal(Literal::Integer(neg)))
                    }
                    TokenKind::Float(v) => {
                        self.bump();
                        Ok(Expression::Literal(Literal::Float(-v)))
                    }
                    _ => Err(Error::parse(
                        "ADD INTO VALUES only supports literals (got unary - without number)",
                        span.line,
                        span.column,
                    )),
                }
            }
            _ => Err(Error::parse(
                "ADD INTO VALUES only supports literals (NULL, TRUE/FALSE, number, string)",
                span.line,
                span.column,
            )),
        }
    }

    fn parse_create_table(&mut self) -> Result<CreateTableStatement> {
        let span = self.current_span();
        self.expect_kind(TokenKind::Hatch, "expected HATCH")?;
        self.expect_kind(TokenKind::Table, "expected TABLE after HATCH")?;
        let table = self.expect_ident_name("expected table name after HATCH TABLE")?;
        self.expect_kind(TokenKind::LParen, "expected '(' after table name")?;
        let mut columns = Vec::new();
        loop {
            columns.push(self.parse_column_definition()?);
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        self.expect_kind(TokenKind::RParen, "expected ')' after column list")?;
        if columns.is_empty() {
            return Err(Error::parse(
                "HATCH TABLE requires at least one column",
                span.line,
                span.column,
            ));
        }
        Ok(CreateTableStatement {
            table,
            columns,
            span,
        })
    }

    fn parse_column_definition(&mut self) -> Result<ColumnDefinition> {
        let span = self.current_span();
        let name = self.expect_ident_name("expected column name")?;
        let type_tok = self.current_kind().clone();
        let type_name = match type_tok {
            TokenKind::Ident(t) => {
                self.bump();
                t
            }
            _ => {
                return Err(Error::parse(
                    "expected column type (INTEGER, FLOAT, STRING, BOOLEAN)",
                    self.current_span().line,
                    self.current_span().column,
                ));
            }
        };
        let nullable = if self.match_kind(TokenKind::Not) {
            self.expect_kind(TokenKind::Null, "expected NULL after NOT")?;
            false
        } else {
            let _ = self.match_kind(TokenKind::Null);
            true
        };
        Ok(ColumnDefinition {
            name,
            type_name,
            nullable,
            span,
        })
    }

    fn parse_update(&mut self) -> Result<UpdateStatement> {
        let span = self.current_span();
        self.expect_kind(TokenKind::Update, "expected UPDATE")?;
        let table = self.expect_ident_name("expected table name after UPDATE")?;
        self.expect_kind(TokenKind::Set, "expected SET after UPDATE table")?;
        let mut assignments = Vec::new();
        loop {
            let column = self.expect_ident_name("expected column name in SET")?;
            self.expect_kind(TokenKind::Eq, "expected '=' after column in SET")?;
            let value = self.parse_expression()?;
            assignments.push((column.text, value));
            if !self.match_kind(TokenKind::Comma) {
                break;
            }
        }
        if assignments.is_empty() {
            return Err(Error::parse(
                "UPDATE SET requires at least one assignment",
                span.line,
                span.column,
            ));
        }
        let selection = if self.match_kind(TokenKind::Where) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        Ok(UpdateStatement {
            table: table.text,
            assignments,
            selection,
            span,
        })
    }

    fn parse_delete(&mut self) -> Result<DeleteStatement> {
        let span = self.current_span();
        self.expect_kind(TokenKind::Fish, "expected FISH")?;
        self.expect_kind(TokenKind::Out, "expected OUT after FISH")?;
        let table = self.expect_ident_name("expected table name after FISH OUT")?;
        let selection = if self.match_kind(TokenKind::Where) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        Ok(DeleteStatement {
            table: table.text,
            selection,
            span,
        })
    }

    fn parse_drop_table(&mut self) -> Result<DropTableStatement> {
        let span = self.current_span();
        self.expect_kind(TokenKind::Sink, "expected SINK")?;
        self.expect_kind(TokenKind::Table, "expected TABLE after SINK")?;
        let table = self.expect_ident_name("expected table name after SINK TABLE")?;
        Ok(DropTableStatement {
            table: table.text,
            span,
        })
    }

    fn expect_non_negative_integer(&mut self, label: &str) -> Result<i64> {
        let span = self.current_span();
        match self.current_kind().clone() {
            TokenKind::Integer(v) if v >= 0 => {
                self.bump();
                Ok(v)
            }
            TokenKind::Integer(_) => Err(Error::parse(
                format!("{label} must be a non-negative integer"),
                span.line,
                span.column,
            )),
            _ => Err(Error::parse(
                format!("expected integer for {label}"),
                span.line,
                span.column,
            )),
        }
    }

    fn expect_ident_name(&mut self, message: &str) -> Result<crate::query::ast::Ident> {
        let span = self.current_span();
        match self.current_kind().clone() {
            TokenKind::Ident(name) => {
                self.bump();
                Ok(crate::query::ast::Ident::unquoted(name))
            }
            TokenKind::QuotedIdent(name) => {
                self.bump();
                Ok(crate::query::ast::Ident::quoted(name))
            }
            _ => Err(Error::parse(message, span.line, span.column)),
        }
    }

    fn expect_kind(&mut self, kind: TokenKind, message: &str) -> Result<()> {
        if self.current_kind() == &kind {
            self.bump();
            Ok(())
        } else {
            let span = self.current_span();
            Err(Error::parse(message, span.line, span.column))
        }
    }

    fn expect(&mut self, kind: TokenKind, message: &str) -> Result<()> {
        self.expect_kind(kind, message)
    }

    fn match_kind(&mut self, kind: TokenKind) -> bool {
        if self.current_kind() == &kind {
            self.bump();
            true
        } else {
            false
        }
    }

    fn current(&self) -> &Token {
        self.tokens
            .get(self.index)
            .or_else(|| self.tokens.last())
            .expect("token stream must contain EOF")
    }

    fn current_kind(&self) -> &TokenKind {
        &self.current().kind
    }

    fn current_lexeme(&self) -> &str {
        &self.current().lexeme
    }

    fn current_span(&self) -> Span {
        self.current().span
    }

    fn previous_span(&self) -> Span {
        if self.index == 0 {
            self.current_span()
        } else {
            self.tokens[self.index - 1].span
        }
    }

    fn bump(&mut self) {
        if self.index + 1 < self.tokens.len() {
            self.index += 1;
        }
    }
}
