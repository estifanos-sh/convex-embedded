//! docs/spec/sync/link.yaml, Written

use crate::sync::Value;

/// docs/spec/sync/link.yaml, Written
pub(crate) enum Json<'a> {
    Value(&'a Value),
    Owned(Value),
    Text(&'a str),
    /// docs/spec/sync/link.yaml, Written
    Raw {
        text: &'a str,
        measured: usize,
    },
    List(Vec<Json<'a>>),
    Object(Vec<(&'static str, Json<'a>)>),
}

impl Json<'_> {
    /// docs/spec/sync/link.yaml, Written
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Value(value) => storage::json::size(value),
            Self::Owned(value) => storage::json::size(value),
            Self::Text(text) => storage::json::text_size(text),
            Self::Raw { text, .. } => text.len(),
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

    /// docs/spec/sync/link.yaml, Written
    pub(crate) fn measure(&self) -> usize {
        match self {
            Self::Value(value) => value.size(),
            Self::Owned(value) => value.size(),
            Self::Text(text) => 2 + text.len(),
            Self::Raw { measured, .. } => *measured,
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
            Self::Raw { text, .. } => out.push_str(text),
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
