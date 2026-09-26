/// One column of a statement's row or parameter list.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Numeric(Numeric),
    Text(String),
    Blob(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Numeric {
    Integer(i64),
    /// Never NaN: `Value::from_f64` stores NaN as `Null`.
    Float(f64),
}

impl Value {
    #[must_use]
    pub fn from_i64(int: i64) -> Self {
        Self::Numeric(Numeric::Integer(int))
    }

    #[must_use]
    pub fn from_f64(real: f64) -> Self {
        if real.is_nan() {
            Self::Null
        } else {
            Self::Numeric(Numeric::Float(real))
        }
    }

    pub fn build_text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }
}
