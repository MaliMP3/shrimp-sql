use crate::error::Error;

pub fn plan_err(message: impl Into<String>) -> Error {
    Error::plan(message)
}
