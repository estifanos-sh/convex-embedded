use std::fmt::Write as _;

use turso_core::{Numeric, Value};

use crate::error::StorageError;
use crate::types::{ColValue, RevLifecycle};

/// One stepped result row, decoded cell by cell by the type its statement promised. A row is a
/// view over the statement's registers and is invalidated by the next step, so a decoder copies
/// what it keeps.
#[cfg(not(feature = "lsm"))]
#[derive(Clone, Copy)]
pub(crate) struct Row<'a>(&'a turso_core::Row);

/// One result row a key-value plan answered.
#[cfg(feature = "lsm")]
#[derive(Clone, Copy)]
pub(crate) struct Row<'a>(&'a [Value]);

impl<'a> Row<'a> {
    #[cfg(not(feature = "lsm"))]
    pub(crate) const fn new(row: &'a turso_core::Row) -> Self {
        Self(row)
    }

    #[cfg(feature = "lsm")]
    pub(crate) const fn new(row: &'a [Value]) -> Self {
        Self(row)
    }

    #[cfg(not(feature = "lsm"))]
    pub(crate) fn value(self, index: usize) -> &'a Value {
        self.0.get_value(index)
    }

    #[cfg(feature = "lsm")]
    pub(crate) fn value(self, index: usize) -> &'a Value {
        const NULL: Value = Value::Null;
        self.0.get(index).unwrap_or(&NULL)
    }

    /// How many columns the row holds.
    #[cfg(feature = "testkit")]
    pub(crate) fn len(self) -> usize {
        self.0.len()
    }

    fn mismatch(self, expected: &'static str, index: usize) -> StorageError {
        StorageError::Decode {
            expected,
            index,
            got: format!("{:?}", self.value(index)),
        }
    }

    pub(crate) fn text_ref(self, index: usize) -> Result<&'a str, StorageError> {
        match self.value(index) {
            Value::Text(text) => Ok(text.as_str()),
            _ => Err(self.mismatch("text", index)),
        }
    }

    pub(crate) fn text(self, index: usize) -> Result<String, StorageError> {
        self.text_ref(index).map(str::to_owned)
    }

    pub(crate) fn optional_text(self, index: usize) -> Result<Option<String>, StorageError> {
        match self.value(index) {
            Value::Null => Ok(None),
            Value::Text(text) => Ok(Some(text.as_str().to_owned())),
            _ => Err(self.mismatch("optional text", index)),
        }
    }

    pub(crate) fn real(self, index: usize) -> Result<f64, StorageError> {
        match self.value(index) {
            Value::Numeric(Numeric::Float(real)) => Ok(f64::from(*real)),
            Value::Numeric(Numeric::Integer(int)) => Ok(crate::clock::float(*int)),
            _ => Err(self.mismatch("real", index)),
        }
    }

    pub(crate) fn optional_int(self, index: usize) -> Result<Option<i64>, StorageError> {
        match self.value(index) {
            Value::Null => Ok(None),
            Value::Numeric(Numeric::Integer(int)) => Ok(Some(*int)),
            _ => Err(self.mismatch("optional integer", index)),
        }
    }

    pub(crate) fn int(self, index: usize) -> Result<i64, StorageError> {
        match self.value(index) {
            Value::Numeric(Numeric::Integer(int)) => Ok(*int),
            _ => Err(self.mismatch("integer", index)),
        }
    }

    pub(crate) fn blob(self, index: usize) -> Result<&'a [u8], StorageError> {
        match self.value(index) {
            Value::Blob(bytes) => Ok(bytes),
            _ => Err(self.mismatch("blob", index)),
        }
    }

    /// An order column: the built-in columns are stored as themselves, every extracted column as
    /// its order-preserving key.
    pub(crate) fn order_col_value(self, index: usize, col: &str) -> Result<ColValue, StorageError> {
        if col == "creation_time_ms" || col == "id" {
            return match self.value(index) {
                Value::Null => Ok(ColValue::Null),
                Value::Numeric(Numeric::Integer(int)) => Ok(ColValue::Integer(*int)),
                Value::Numeric(Numeric::Float(real)) => Ok(ColValue::Real(f64::from(*real))),
                Value::Text(text) => Ok(ColValue::Text(text.as_str().to_owned())),
                _ => Err(self.mismatch("column value", index)),
            };
        }
        ColValue::decode_key(self.blob(index)?).ok_or(StorageError::Decode {
            expected: "order key",
            index,
            got: "undecodable order key".to_owned(),
        })
    }

    /// A revision lifecycle spread over seven columns starting at `index`.
    pub(crate) fn rev_lifecycle(self, index: usize) -> Result<RevLifecycle, StorageError> {
        let lifecycle_text = self.text(index)?;
        RevLifecycle::decode(
            &lifecycle_text,
            self.optional_text(index + 1)?,
            self.optional_text(index + 2)?,
            self.optional_text(index + 3)?,
            self.optional_text(index + 4)?,
            self.optional_text(index + 5)?,
            self.optional_text(index + 6)?,
        )
        .ok_or(StorageError::Decode {
            expected: "revision lifecycle",
            index,
            got: lifecycle_text,
        })
    }

    /// Appends the row's document — id, creation time, then the stored data body — as one JSON
    /// object.
    pub(crate) fn append_doc(self, buf: &mut String) -> Result<(), StorageError> {
        append_doc(buf, self.text_ref(0)?, self.real(1)?, self.text_ref(2)?)
    }
}

/// One document — id, creation time, then the stored data body — as one JSON object.
pub(crate) fn append_doc(
    buf: &mut String,
    id: &str,
    creation_time: f64,
    data: &str,
) -> Result<(), StorageError> {
    let body = data.strip_prefix('{').ok_or_else(|| StorageError::Decode {
        expected: "json object data",
        index: 2,
        got: data.chars().take(16).collect(),
    })?;
    buf.push_str("{\"_id\":");
    append_json_string(buf, id);
    buf.push_str(",\"_creationTime\":");
    append_f64(buf, creation_time)?;
    if body == "}" {
        buf.push('}');
    } else {
        buf.push(',');
        buf.push_str(body);
    }
    Ok(())
}

pub(crate) fn append_json_string(buf: &mut String, value: &str) {
    buf.push('"');
    if value.bytes().any(|b| b == b'"' || b == b'\\' || b < 0x20) {
        for c in value.chars() {
            match c {
                '"' => buf.push_str("\\\""),
                '\\' => buf.push_str("\\\\"),
                c if (c as u32) < 0x20 => {
                    write!(buf, "\\u{:04x}", c as u32).expect("writing to a String cannot fail");
                }
                c => buf.push(c),
            }
        }
    } else {
        buf.push_str(value);
    }
    buf.push('"');
}

pub(crate) fn append_f64(buf: &mut String, value: f64) -> Result<(), StorageError> {
    if !value.is_finite() {
        return Err(StorageError::Decode {
            expected: "finite creation time",
            index: 1,
            got: value.to_string(),
        });
    }
    write!(buf, "{value}").expect("writing to a String cannot fail");
    Ok(())
}

/// A `COUNT(*)` row as a count; a missing or negative value counts as nothing.
pub(crate) fn count(value: Option<i64>) -> usize {
    usize::try_from(value.unwrap_or(0)).unwrap_or(0)
}
