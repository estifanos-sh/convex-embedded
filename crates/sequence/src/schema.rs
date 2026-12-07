//! What a field declares: its root kind and, inside a map (a `doc`, a list item, a tree node), the
//! keys that hold nested kinds. Every other key of a map is plain, and a list whose items are
//! plain values (`e.list(v.id(...))`) holds `Kind::Value` items, each its own identity.
//! `packages/embedded/src/sequence/schema.ts` is the same.

use value::{Object, Value};

use crate::op::Step;

/// A kind and its role tag in the digest.
#[derive(Clone, Debug)]
pub enum Kind {
    Text,
    Rich,
    /// Items: maps of the fields their schema declares, or plain values.
    List(Box<Kind>),
    /// Nodes, each a map, ordered under their parent.
    Tree(Box<Kind>),
    Map(Vec<(String, Kind)>),
    Set,
    Count,
    Cell,
    /// A plain value: a plain-value list's item, a slot `0x00 ‖ val(v)` in its list's leaf.
    Value,
}

/// docs/spec/fields/log.yaml, Removed
static PRESENCE: Kind = Kind::Cell;

impl Kind {
    /// The lists and trees the kind declares, those its items declare among them.
    #[must_use]
    pub fn containers(&self) -> usize {
        match self {
            Self::List(item) | Self::Tree(item) => 1 + item.containers(),
            Self::Map(fields) => fields.iter().map(|(_, kind)| kind.containers()).sum(),
            _ => 0,
        }
    }

    /// Whether a declared key of this kind is held as keyed entries alone: a count, a set, a cell,
    /// or a map of those.
    #[must_use]
    pub fn entries(&self) -> bool {
        match self {
            Self::Count | Self::Set | Self::Cell => true,
            Self::Map(fields) => fields.iter().all(|(_, inner)| inner.entries()),
            Self::Text | Self::Rich | Self::List(_) | Self::Tree(_) | Self::Value => false,
        }
    }

    #[must_use]
    pub const fn tag(&self) -> u8 {
        match self {
            Self::Text => 0x01,
            Self::Rich => 0x02,
            Self::List(_) => 0x03,
            Self::Tree(_) => 0x04,
            Self::Map(_) => 0x05,
            Self::Set => 0x06,
            Self::Count => 0x07,
            Self::Cell => 0x08,
            Self::Value => 0x00,
        }
    }

    /// docs/spec/fields/kinds.yaml, Unwritten
    #[must_use]
    pub fn empty(&self) -> Option<Value> {
        match self {
            Self::Text => Some(Value::String(String::new())),
            Self::Rich => {
                let mut out = Object::with_capacity(2);
                out.insert("marks", Value::Array(Vec::new()));
                out.insert("text", Value::String(String::new()));
                Some(Value::Object(out))
            }
            Self::List(_) | Self::Tree(_) | Self::Set => Some(Value::Array(Vec::new())),
            Self::Map(_) => Some(Value::Object(Object::new())),
            Self::Count => Some(Value::Float64(0.0)),
            Self::Cell | Self::Value => None,
        }
    }

    /// The kind a nested key of this map declares.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(fields) => fields
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, kind)| kind),
            _ => None,
        }
    }

    /// An item's or node's kind.
    #[must_use]
    pub fn item(&self) -> Option<&Self> {
        match self {
            Self::List(item) | Self::Tree(item) => Some(item),
            _ => None,
        }
    }

    /// Whether this is a list of plain values, each its own identity.
    #[must_use]
    pub const fn plain(&self) -> bool {
        matches!(self, Self::List(item) if matches!(**item, Self::Value))
    }

    /// The kind at `path` under this one.
    #[must_use]
    pub fn at<'a>(&'a self, path: &[Step]) -> Option<&'a Self> {
        if Step::present(path) {
            return Some(&PRESENCE);
        }
        let mut kind = self;
        for step in path {
            kind = match step {
                Step::Key(key) => kind.field(key)?,
                Step::Item(_) => kind.item()?,
            };
        }
        Some(kind)
    }
}
