use std::hash::{Hash, Hasher};

use crate::relational::Value;

#[derive(Debug, Clone)]
pub(crate) struct ValueKey {
    kind: KeyKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum KeyKind {
    Null,
    Boolean(bool),
    Integer(i64),

    FloatBits(u64),
    String(String),
}

impl ValueKey {
    pub(crate) fn from_value(v: &Value) -> Self {
        let kind = match v {
            Value::Null => KeyKind::Null,
            Value::Boolean(b) => KeyKind::Boolean(*b),
            Value::Integer(i) => KeyKind::Integer(*i),
            Value::Float(f) => KeyKind::FloatBits(canonical_float_bits(*f)),
            Value::String(s) => KeyKind::String(s.clone()),
        };
        Self { kind }
    }
}

impl PartialEq for ValueKey {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
    }
}

impl Eq for ValueKey {}

impl Hash for ValueKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TupleKey(Vec<ValueKey>);

impl TupleKey {
    pub(crate) fn from_tuple_values(values: &[Value]) -> Self {
        Self(values.iter().map(ValueKey::from_value).collect())
    }
}

fn canonical_float_bits(f: f64) -> u64 {
    if f.is_nan() {
        f64::NAN.to_bits()
    } else if f == 0.0 {
        0.0f64.to_bits()
    } else {
        f.to_bits()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zeros_and_nans_collapse() {
        assert_eq!(
            ValueKey::from_value(&Value::Float(0.0)),
            ValueKey::from_value(&Value::Float(-0.0))
        );
        assert_eq!(
            ValueKey::from_value(&Value::Float(f64::NAN)),
            ValueKey::from_value(&Value::Float(-f64::NAN))
        );
        assert_ne!(
            ValueKey::from_value(&Value::Float(1.0)),
            ValueKey::from_value(&Value::Float(2.0))
        );
    }
}
