//! docs/spec/runtime/limits/fields.yaml, Fits

use value::{Large, Limits, Value};

use crate::error::Error;
use crate::schema::Kind;

/// docs/spec/runtime/limits/fields.yaml, Fits
const ITEM_ID: usize = 30;

const ID: usize = 3 + 1 + 2 + ITEM_ID;

const PARENT: usize = 2 + ITEM_ID - 9;

pub struct Fits;

enum Visit<'v, 'k> {
    Value(&'v Value, Option<&'k Kind>),
    Items {
        items: &'v Vec<Value>,
        left: usize,
        kind: Option<&'k Kind>,
        nodes: bool,
    },
}

impl Fits {
    pub fn check(kind: &Kind, written: &Value) -> Result<(), Error> {
        let mut rendered = 0usize;
        let mut stack: Vec<Visit<'_, '_>> = Vec::new();
        let mut first = Some(Visit::Value(written, Some(kind)));
        while let Some(visit) = first.take().or_else(|| stack.pop()) {
            let (value, kind, node) = match visit {
                Visit::Value(value, kind) => (value, kind, false),
                Visit::Items {
                    items,
                    left,
                    kind,
                    nodes,
                } => {
                    let Some(at) = left.checked_sub(1) else {
                        continue;
                    };
                    stack.push(Visit::Items {
                        items,
                        left: at,
                        kind,
                        nodes,
                    });
                    (&items[at], kind, nodes)
                }
            };
            match value {
                Value::Array(items) => {
                    if items.len() > Limits::ARRAY_ITEMS {
                        return Err(Self::long(items.len()));
                    }
                    let item = kind.and_then(Kind::item);
                    let tree = matches!(kind, Some(Kind::Tree(_)));
                    for value in items {
                        if let (Some(Kind::Map(_)), Value::Object(object)) = (item, value) {
                            let mut fields = object.len();
                            if !object.contains_key("_id") {
                                rendered += ID;
                                fields += 1;
                            }
                            if fields > Limits::OBJECT_FIELDS {
                                return Err(Self::fields(fields));
                            }
                        }
                    }
                    stack.push(Visit::Items {
                        items,
                        left: items.len(),
                        kind: item,
                        nodes: tree,
                    });
                }
                Value::Object(object) => {
                    if object.len() > Limits::OBJECT_FIELDS {
                        return Err(Self::fields(object.len()));
                    }
                    for (key, field) in object {
                        if node && key == "parent" && matches!(field, Value::Float64(_)) {
                            rendered += PARENT;
                        } else {
                            stack.push(Visit::Value(field, kind.and_then(|kind| kind.field(key))));
                        }
                    }
                }
                _ => {}
            }
        }
        Self::sized(written.size() + rendered)
    }

    pub fn text(text: &str) -> Result<(), Error> {
        Self::sized(2 + text.len())
    }

    fn sized(bytes: usize) -> Result<(), Error> {
        match Large::refusal(bytes) {
            Some(refusal) => Err(Error::limit(refusal)),
            None => Ok(()),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn long(len: usize) -> Error {
        Error::limit(format!(
            "Array length is too long ({len} > maximum length {})",
            Limits::ARRAY_ITEMS
        ))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn fields(count: usize) -> Error {
        Error::limit(format!(
            "Object has too many fields ({count} > maximum number {})",
            Limits::OBJECT_FIELDS
        ))
    }
}
