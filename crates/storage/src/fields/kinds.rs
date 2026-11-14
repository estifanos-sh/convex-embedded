use sequence::Kind;
use value::Value;

use crate::types::MergeFieldKind;

/// A declared kind as the store keeps it beside its field, and as a schema declares it.
#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reaches it")
)]
pub struct Kinds;

impl Kinds {
    /// The kind a schema's field declares: an `object`, `list` or `tree` by its shape
    /// (`schema/shape.ts`), each key the shape names a nested kind that container and every other
    /// key plain.
    #[must_use]
    #[cfg_attr(
        not(feature = "bench"),
        expect(unreachable_pub, reason = "the bench alone reaches it")
    )]
    pub fn of(kind: MergeFieldKind, shape: Option<&Value>) -> Kind {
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

    /// A shape's kind: `None` for a plain value.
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
