use crate::error::{Error, Result};
use crate::relational::schema::ColumnType;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Integer(i64),
    Float(f64),
    String(String),
}

impl Value {
    pub fn column_type(&self) -> Option<ColumnType> {
        match self {
            Self::Null => None,
            Self::Boolean(_) => Some(ColumnType::Boolean),
            Self::Integer(_) => Some(ColumnType::Integer),
            Self::Float(_) => Some(ColumnType::Float),
            Self::String(_) => Some(ColumnType::String),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn type_compatible(&self, expected: ColumnType) -> bool {
        match self {
            Self::Null => true,
            other => other.column_type() == Some(expected),
        }
    }

    pub fn expect_compatible(&self, expected: ColumnType, column_name: &str) -> Result<()> {
        if self.type_compatible(expected) {
            Ok(())
        } else {
            Err(Error::relational(format!(
                "column '{column_name}' expects {expected:?}, found {self:?}"
            )))
        }
    }
}
