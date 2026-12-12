use sequence::Kind;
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
