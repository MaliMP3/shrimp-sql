use crate::error::Error;

pub fn physical_err(message: impl Into<String>) -> Error {
    Error::plan(message)
}
