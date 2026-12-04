use crate::error::{Error, Result};
use crate::query::semantic::DataType;
use crate::relational::ids::{ColumnId, TableId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnType {
    Boolean,
    Integer,
    Float,
    String,
}

impl ColumnType {
    pub fn to_data_type(self) -> DataType {
        match self {
            Self::Boolean => DataType::Boolean,
            Self::Integer => DataType::Integer,
            Self::Float => DataType::Float,
            Self::String => DataType::String,
        }
    }

    pub fn from_data_type(ty: DataType) -> Result<Self> {
        match ty {
            DataType::Boolean => Ok(Self::Boolean),
            DataType::Integer => Ok(Self::Integer),
            DataType::Float => Ok(Self::Float),
            DataType::String => Ok(Self::String),
            DataType::Null => Err(Error::relational(
                "DataType::Null is not a valid column type",
            )),
        }
    }

    pub fn tag(self) -> u8 {
        match self {
            Self::Boolean => 1,
            Self::Integer => 2,
            Self::Float => 3,
            Self::String => 4,
        }
    }

    pub fn from_tag(tag: u8) -> Result<Self> {
        match tag {
            1 => Ok(Self::Boolean),
            2 => Ok(Self::Integer),
            3 => Ok(Self::Float),
            4 => Ok(Self::String),
            other => Err(Error::relational(format!(
                "unknown column type tag {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnSchema {
    pub id: ColumnId,
    pub name: String,
    pub data_type: ColumnType,
    pub nullable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSchema {
    pub id: TableId,
    pub name: String,
    pub columns: Vec<ColumnSchema>,
}

impl TableSchema {
    pub fn new(id: TableId, name: impl Into<String>, columns: Vec<ColumnSchema>) -> Result<Self> {
        let schema = Self {
            id,
            name: name.into(),
            columns,
        };
        schema.validate()?;
        Ok(schema)
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            return Err(Error::relational("table name must be non-empty"));
        }
        let mut seen_ids = std::collections::BTreeSet::new();
        let mut seen_names = std::collections::BTreeSet::new();
        for (i, col) in self.columns.iter().enumerate() {
            if col.name.is_empty() {
                return Err(Error::relational(format!(
                    "column {i} in table '{}' has an empty name",
                    self.name
                )));
            }
            if !seen_ids.insert(col.id) {
                return Err(Error::relational(format!(
                    "duplicate column id {:?} in table '{}'",
                    col.id, self.name
                )));
            }
            if !seen_names.insert(col.name.as_str()) {
                return Err(Error::relational(format!(
                    "duplicate column name '{}' in table '{}'",
                    col.name, self.name
                )));
            }
        }
        Ok(())
    }

    pub fn column(&self, id: ColumnId) -> Option<&ColumnSchema> {
        self.columns.iter().find(|c| c.id == id)
    }
}
