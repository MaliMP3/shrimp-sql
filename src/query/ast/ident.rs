#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Ident {
    pub text: String,

    pub quoted: bool,
}

impl Ident {
    pub fn new(text: impl Into<String>, quoted: bool) -> Self {
        Self {
            text: text.into(),
            quoted,
        }
    }

    pub fn unquoted(text: impl Into<String>) -> Self {
        Self::new(text, false)
    }

    pub fn quoted(text: impl Into<String>) -> Self {
        Self::new(text, true)
    }
}
