//! Whether a field's written value fits a Convex document's bounds as it will render
//! (docs/spec/runtime/limits/fields.yaml, Fits): its size at most `documentBytes` as Convex measures
//! a document (`Value::size`), each object at most `objectFields` fields and each array at most
//! `arrayItems` items, refused in Convex's words. A list item or tree node the write places renders
//! with the `_id` it mints, which counts where the written value leaves it out, and a node naming
//! its parent by its index in the write renders that parent's `_id`. The counts are walked without
//! recursion and refused at the first crossed; the size is the whole value's, as Convex refuses it.
//! A field's lists and trees together place at most `arrayItems` items
//! (docs/spec/runtime/limits/fields.yaml, Items), counted in the same walk.
//! `packages/embedded/src/sequence/fits.ts` measures the same.

use value::{Large, Limits, Value};

use crate::error::Error;
use crate::schema::Kind;

/// The most characters of an item id (`ItemId::text`): a minter, `n`, a u32 index or place of ten
/// digits, a dot and a signed counter within 2^53 − 1 (a sign and 16 digits). The writer's index and the counter
/// are fixed at commit, after this walk, so the bound stands for the text
/// (docs/spec/runtime/limits/fields.yaml, Fits).
const ITEM_ID: usize = 30;

/// What a minted `_id` adds to an item's object: `"_id"`, its separator, and the id's text between
/// a marker and a terminator.
const ID: usize = 3 + 1 + 2 + ITEM_ID;

/// What a node's `parent` renders beyond the index the write names it by: the parent's `_id` in
/// place of a number.
const PARENT: usize = 2 + ITEM_ID - 9;

pub struct Fits;

/// What is left to measure: a value and the kind its schema declares for it, when it declares
/// one; or an array's items not yet visited, `left` of them from its start, each under `kind`.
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
    /// Refuses `written` past a bound, `limitExceeded`, naming the bound.
    pub fn check(kind: &Kind, written: &Value) -> Result<(), Error> {
        let mut rendered = 0usize;
        let mut placed = 0usize;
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
                    if tree || matches!(kind, Some(Kind::List(_))) {
                        placed += items.len();
                        if placed > Limits::ARRAY_ITEMS {
                            return Err(Self::placed());
                        }
                    }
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

    /// Refuses a plain text past the document bound, as [`Self::check`] refuses it.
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
    fn placed() -> Error {
        Error::limit(format!(
            "a field holds more than {} list items and tree nodes",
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
