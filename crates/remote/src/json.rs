//! Convex JSON written straight from the values a request already holds, borrowed where they are
//! large, so a push's arguments are written once, never first copied into a value tree.

use crate::sync::Value;

/// One JSON value of a request: a value it borrows or owns, text, a list, or an object
/// whose fields the caller lists in key order, as a [`Value::Object`]'s are written.
pub(crate) enum Json<'a> {
    Value(&'a Value),
    Owned(Value),
    Text(&'a str),
    /// JSON already written, as a pre-rendered entry.
    Raw(&'a str),
    List(Vec<Json<'a>>),
    Object(Vec<(&'static str, Json<'a>)>),
}

impl Json<'_> {
    /// The length [`Json::write`] writes.
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Value(value) => storage::json::size(value),
            Self::Owned(value) => storage::json::size(value),
            Self::Text(text) => storage::json::text_size(text),
            Self::Raw(raw) => raw.len(),
            Self::List(items) => {
                2 + items.len().saturating_sub(1) + items.iter().map(Self::size).sum::<usize>()
            }
            Self::Object(fields) => {
                2 + fields.len().saturating_sub(1)
                    + fields
                        .iter()
                        .map(|(key, field)| storage::json::text_size(key) + 1 + field.size())
                        .sum::<usize>()
            }
        }
    }

    /// The size Convex measures the value at ([`value::Value::size`]), which bounds a function's
    /// arguments.
    pub(crate) fn measure(&self) -> usize {
        match self {
            Self::Value(value) => value.size(),
            Self::Owned(value) => value.size(),
            Self::Text(text) => 2 + text.len(),
            Self::Raw(_) => 0,
            Self::List(items) => 2 + items.iter().map(Self::measure).sum::<usize>(),
            Self::Object(fields) => {
                2 + fields
                    .iter()
                    .map(|(key, field)| key.len() + 1 + field.measure())
                    .sum::<usize>()
            }
        }
    }

    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Self::Value(value) => storage::json::write(value, out),
            Self::Owned(value) => storage::json::write(value, out),
            Self::Text(text) => storage::json::write_text(text, out),
            Self::Raw(raw) => out.push_str(raw),
            Self::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Self::Object(fields) => {
                out.push('{');
                for (index, (key, field)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    storage::json::write_text(key, out);
                    out.push(':');
                    field.write(out);
                }
                out.push('}');
            }
        }
    }
}
