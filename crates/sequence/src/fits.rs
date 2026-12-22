//! docs/spec/runtime/limits/fields.yaml, Fits

use value::{Large, Value};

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
                    Self::held(Large::array(items.len()))?;
                    let item = kind.and_then(Kind::item);
                    let tree = matches!(kind, Some(Kind::Tree(_)));
                    for value in items {
                        if let (Some(Kind::Map(_)), Value::Object(object)) = (item, value) {
                            let mut fields = object.len();
                            if !object.contains_key("_id") {
                                rendered += ID;
                                fields += 1;
                            }
                            Self::held(Large::object(fields))?;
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
                    Self::held(Large::object(object.len()))?;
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
        Self::held(Large::refusal(written.size() + rendered))
    }

    pub fn text(text: &str) -> Result<(), Error> {
        Self::held(Large::refusal(2 + text.len()))
    }

    fn held(refusal: Option<String>) -> Result<(), Error> {
        refusal.map_or(Ok(()), |refusal| Err(Error::limit(refusal)))
    }
}
