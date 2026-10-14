use sequence::Kind;
use value::{Reader, Refusal, Value, Writer};

use crate::types::{MergeFieldDef, MergeFieldKind};

/// A declared kind as the store keeps it beside its field, and as a schema declares it.
pub struct Kinds;

const TAGS: u64 = 9;

impl Kinds {
    pub(crate) fn write(kind: &Kind, out: &mut Writer) {
        match kind {
            Kind::Text => out.byte(0),
            Kind::Rich => out.byte(1),
            Kind::List(item) => {
                out.byte(2);
                Self::write(item, out);
            }
            Kind::Tree(item) => {
                out.byte(3);
                Self::write(item, out);
            }
            Kind::Map(fields) => {
                out.byte(4);
                out.count(fields.len());
                for (key, nested) in fields {
                    out.str(key);
                    Self::write(nested, out);
                }
            }
            Kind::Set => out.byte(5),
            Kind::Count => out.byte(6),
            Kind::Cell => out.byte(7),
            Kind::Value => out.byte(8),
        }
    }

    pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Kind, Refusal> {
        Ok(match reader.tag(TAGS)? {
            0 => Kind::Text,
            1 => Kind::Rich,
            2 => Kind::List(Box::new(Self::read(reader)?)),
            3 => Kind::Tree(Box::new(Self::read(reader)?)),
            4 => {
                let count = reader.count()?;
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    fields.push((reader.str()?, Self::read(reader)?));
                }
                Kind::Map(fields)
            }
            5 => Kind::Set,
            6 => Kind::Count,
            7 => Kind::Cell,
            _ => Kind::Value,
        })
    }

    /// The kind a schema's field declares: a `doc` by its shape (`schema/shape.ts`), each key the
    /// shape names a nested kind that container and every other key plain; a text with marks
    /// rich.
    #[must_use]
    pub fn of(def: &MergeFieldDef) -> Kind {
        match (def.kind, def.shape.as_ref()) {
            (MergeFieldKind::Text, Some(shape)) => Self::shape(shape).unwrap_or(Kind::Text),
            (MergeFieldKind::Text, None) => Kind::Text,
            (MergeFieldKind::Count, _) => Kind::Count,
            (MergeFieldKind::Set, _) => Kind::Set,
            (MergeFieldKind::Doc, shape) => shape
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
            "text" if matches!(fields.get("marks"), Some(Value::Boolean(true))) => Kind::Rich,
            "text" => Kind::Text,
            "count" => Kind::Count,
            "set" => Kind::Set,
            "cell" => Kind::Cell,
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
