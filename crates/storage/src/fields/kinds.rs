use sequence::{Kind, Values};
use value::Value;

use crate::types::MergeFieldKind;

pub(crate) struct Kinds;

impl Kinds {
    #[must_use]
    pub(crate) fn of(kind: MergeFieldKind, shape: Option<&Value>) -> Kind {
        match (kind, shape) {
            (MergeFieldKind::Text, _) => Kind::Text,
            (MergeFieldKind::Rich, _) => Kind::Rich,
            (MergeFieldKind::Count, _) => Kind::Count,
            (MergeFieldKind::Set, _) => Kind::Set,
            (MergeFieldKind::Object | MergeFieldKind::List | MergeFieldKind::Tree, shape) => shape
                .and_then(Self::shape)
                .unwrap_or_else(|| Kind::Map(Vec::new())),
        }
    }

    /// docs/spec/fields/kinds.yaml, Opaque
    pub(crate) fn unnamed(kind: &Kind, value: &Value) -> bool {
        match (kind, value) {
            (Kind::Map(keys), Value::Object(fields)) => keys.iter().any(|(key, nested)| {
                fields
                    .get(key)
                    .is_some_and(|value| Self::unnamed(nested, value))
            }),
            (Kind::List(item) | Kind::Tree(item), Value::Array(values)) if !kind.plain() => values
                .iter()
                .any(|value| Values::get(value, "_id").is_none() || Self::unnamed(item, value)),
            _ => false,
        }
    }

    fn shape(shape: &Value) -> Option<Kind> {
        let Value::Object(fields) = shape else {
            return None;
        };
        let Some(Value::String(kind)) = fields.get("kind") else {
            return None;
        };
        let item = || {
            fields
                .get("item")
                .and_then(Self::shape)
                .unwrap_or(Kind::Value)
        };
        Some(match kind.as_str() {
            "text" => Kind::Text,
            "rich" => Kind::Rich,
            "count" => Kind::Count,
            "set" => Kind::Set,
            "list" => Kind::List(Box::new(item())),
            "tree" => Kind::Tree(Box::new(item())),
            "map" => {
                let Some(Value::Object(keys)) = fields.get("keys") else {
                    return Some(Kind::Map(Vec::new()));
                };
                Kind::Map(
                    keys.iter()
                        .filter_map(|(key, nested)| Some((key.to_owned(), Self::shape(nested)?)))
                        .collect(),
                )
            }
            _ => return None,
        })
    }
}
