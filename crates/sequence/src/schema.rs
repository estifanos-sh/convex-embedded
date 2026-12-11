//! docs/spec/fields/kinds.yaml, Composed

use value::{Object, Value};

use crate::op::Step;

#[derive(Clone, Debug)]
pub enum Kind {
    Text,
    Rich,
    List(Box<Kind>),
    Tree(Box<Kind>),
    Map(Vec<(String, Kind)>),
    Set,
    Count,
    Cell,
    Value,
}

/// docs/spec/fields/log.yaml, Removed
static PRESENCE: Kind = Kind::Cell;

impl Kind {
    #[must_use]
    pub fn containers(&self) -> usize {
        match self {
            Self::List(item) | Self::Tree(item) => 1 + item.containers(),
            Self::Map(fields) => fields.iter().map(|(_, kind)| kind.containers()).sum(),
            _ => 0,
        }
    }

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

    #[must_use]
    pub fn item(&self) -> Option<&Self> {
        match self {
            Self::List(item) | Self::Tree(item) => Some(item),
            _ => None,
        }
    }

    #[must_use]
    pub const fn plain(&self) -> bool {
        matches!(self, Self::List(item) if matches!(**item, Self::Value))
    }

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
