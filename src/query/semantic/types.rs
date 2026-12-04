use crate::query::ast::Literal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataType {
    Null,
    Boolean,
    Integer,
    Float,
    String,
}

impl DataType {
    pub fn from_literal(lit: &Literal) -> Self {
        match lit {
            Literal::Null => Self::Null,
            Literal::Boolean(_) => Self::Boolean,
            Literal::Integer(_) => Self::Integer,
            Literal::Float(_) => Self::Float,
            Literal::String(_) => Self::String,
        }
    }

    pub fn is_numeric(self) -> bool {
        matches!(self, Self::Integer | Self::Float | Self::Null)
    }

    pub fn is_boolean_like(self) -> bool {
        matches!(self, Self::Boolean | Self::Null)
    }
}
