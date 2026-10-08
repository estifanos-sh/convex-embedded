use std::fmt;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use num_bigint::BigInt;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProtocolError(String);

impl ProtocolError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ProtocolError {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub id: String,
    pub kind: ContainerKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContainerKind {
    Cell,
    Count,
    Set,
    Map,
    Sequence,
    Text,
    Tree,
}

impl ContainerKind {
    /// The kind's camel-case name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cell => "cell",
            Self::Count => "count",
            Self::Set => "set",
            Self::Map => "map",
            Self::Sequence => "sequence",
            Self::Text => "text",
            Self::Tree => "tree",
        }
    }

    /// The kind its camel-case name spells.
    #[must_use]
    pub fn decode(name: &str) -> Option<Self> {
        Some(match name {
            "cell" => Self::Cell,
            "count" => Self::Count,
            "set" => Self::Set,
            "map" => Self::Map,
            "sequence" => Self::Sequence,
            "text" => Self::Text,
            "tree" => Self::Tree,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarkBoundaryAffinity {
    Fixed,
    Expand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextMarkAffinity {
    pub start: MarkBoundaryAffinity,
    pub end: MarkBoundaryAffinity,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub actor_id: String,
    pub counter: String,
    pub dependency_group_ids: Vec<String>,
    /// The canonical causal-context root a production group commits to, when it has one.
    ///
    /// Never a fixture field: the readable codec spells reachability as dependency labels rather
    /// than the production frontier shape. A decoded production group carries this instead.
    #[serde(skip)]
    pub context_root: Option<[u8; 32]>,
    /// The canonical lineage key of the field the group was authored for; a group belongs to that
    /// field alone.
    #[serde(skip)]
    pub lineage: [u8; 32],
    /// How a receiver rebuilds the actor clock the root digests: a base it holds and the actors
    /// past it. Not part of the group's identity; the root is.
    #[serde(skip)]
    pub witness: crate::witness::Witness,
    pub operations: Vec<Operation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Operation {
    ContainerCreate {
        id: String,
        kind: ContainerKind,
        owner: ContainerOwner,
    },
    CellAssign {
        id: String,
        container_id: String,
        value: CanonicalValue,
    },
    CountAdd {
        id: String,
        container_id: String,
        delta: String,
    },
    SetAdd {
        id: String,
        container_id: String,
        value: CanonicalValue,
    },
    SetRetract {
        id: String,
        container_id: String,
        value: CanonicalValue,
    },
    MapAssign {
        id: String,
        container_id: String,
        key: String,
        value: CanonicalValue,
    },
    MapRetract {
        id: String,
        container_id: String,
        key: String,
    },
    SequenceInsert {
        id: String,
        container_id: String,
        element_id: String,
        after_position_id: Option<String>,
        value: CanonicalValue,
    },
    SequenceMove {
        id: String,
        container_id: String,
        element_id: String,
        after_position_id: Option<String>,
    },
    SequenceRetract {
        id: String,
        container_id: String,
        element_id: String,
    },
    TextInsert {
        id: String,
        container_id: String,
        after_scalar_id: Option<String>,
        text: String,
    },
    TextRetract {
        id: String,
        container_id: String,
        scalar_ids: Vec<String>,
    },
    TextMarkAssign {
        id: String,
        container_id: String,
        scalar_ids: Vec<String>,
        key: String,
        value: CanonicalValue,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        affinity: Option<TextMarkAffinity>,
    },
    TextMarkRetract {
        id: String,
        container_id: String,
        scalar_ids: Vec<String>,
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        affinity: Option<TextMarkAffinity>,
    },
    TreeInsert {
        id: String,
        container_id: String,
        node_id: String,
        parent_node_id: Option<String>,
        after_position_id: Option<String>,
        value: CanonicalValue,
    },
    TreeMove {
        id: String,
        container_id: String,
        node_id: String,
        parent_node_id: Option<String>,
        after_position_id: Option<String>,
    },
    TreeRetract {
        id: String,
        container_id: String,
        node_id: String,
    },
    /// An operation a state image does not carry: a contribution its field had covered, or a
    /// retraction whose coverage is already settled. It holds its ordinal and renders nothing.
    #[serde(skip)]
    Elided { id: String },
}

impl Operation {
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::ContainerCreate { id, .. }
            | Self::CellAssign { id, .. }
            | Self::CountAdd { id, .. }
            | Self::SetAdd { id, .. }
            | Self::SetRetract { id, .. }
            | Self::MapAssign { id, .. }
            | Self::MapRetract { id, .. }
            | Self::SequenceInsert { id, .. }
            | Self::SequenceMove { id, .. }
            | Self::SequenceRetract { id, .. }
            | Self::TextInsert { id, .. }
            | Self::TextRetract { id, .. }
            | Self::TextMarkAssign { id, .. }
            | Self::TextMarkRetract { id, .. }
            | Self::TreeInsert { id, .. }
            | Self::TreeMove { id, .. }
            | Self::TreeRetract { id, .. }
            | Self::Elided { id } => id,
        }
    }

    #[must_use]
    pub fn container_id(&self) -> Option<&str> {
        match self {
            Self::CellAssign { container_id, .. }
            | Self::CountAdd { container_id, .. }
            | Self::SetAdd { container_id, .. }
            | Self::SetRetract { container_id, .. }
            | Self::MapAssign { container_id, .. }
            | Self::MapRetract { container_id, .. }
            | Self::SequenceInsert { container_id, .. }
            | Self::SequenceMove { container_id, .. }
            | Self::SequenceRetract { container_id, .. }
            | Self::TextInsert { container_id, .. }
            | Self::TextRetract { container_id, .. }
            | Self::TextMarkAssign { container_id, .. }
            | Self::TextMarkRetract { container_id, .. }
            | Self::TreeInsert { container_id, .. }
            | Self::TreeMove { container_id, .. }
            | Self::TreeRetract { container_id, .. } => Some(container_id),
            Self::ContainerCreate { .. } | Self::Elided { .. } => None,
        }
    }

    #[must_use]
    pub fn target_kind(&self) -> Option<ContainerKind> {
        match self {
            Self::CellAssign { .. } => Some(ContainerKind::Cell),
            Self::CountAdd { .. } => Some(ContainerKind::Count),
            Self::SetAdd { .. } | Self::SetRetract { .. } => Some(ContainerKind::Set),
            Self::MapAssign { .. } | Self::MapRetract { .. } => Some(ContainerKind::Map),
            Self::SequenceInsert { .. }
            | Self::SequenceMove { .. }
            | Self::SequenceRetract { .. } => Some(ContainerKind::Sequence),
            Self::TextInsert { .. }
            | Self::TextRetract { .. }
            | Self::TextMarkAssign { .. }
            | Self::TextMarkRetract { .. } => Some(ContainerKind::Text),
            Self::TreeInsert { .. } | Self::TreeMove { .. } | Self::TreeRetract { .. } => {
                Some(ContainerKind::Tree)
            }
            Self::ContainerCreate { .. } | Self::Elided { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CanonicalValue {
    Null,
    Boolean {
        value: bool,
    },
    String {
        value: String,
    },
    Integer {
        value: String,
    },
    Float {
        bits: String,
    },
    Bytes {
        base64: String,
    },
    Container {
        container_id: String,
        kind: ContainerKind,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<ObjectEntry>,
    },
}

impl CanonicalValue {
    /// The value as an observation spells it: the JSON its serde form writes, built directly so
    /// the derive is compiled for one output, the canonical text a set keys its members by.
    #[must_use]
    pub fn observe(&self) -> serde_json::Value {
        use serde_json::{Map, Value};
        let text = |value: &str| Value::String(value.to_owned());
        let (kind, fields) = match self {
            Self::Null => ("null", Vec::new()),
            Self::Boolean { value } => ("boolean", vec![("value", Value::Bool(*value))]),
            Self::String { value } => ("string", vec![("value", text(value))]),
            Self::Integer { value } => ("integer", vec![("value", text(value))]),
            Self::Float { bits } => ("float", vec![("bits", text(bits))]),
            Self::Bytes { base64 } => ("bytes", vec![("base64", text(base64))]),
            Self::Container { container_id, kind } => (
                "container",
                vec![
                    ("containerId", text(container_id)),
                    ("kind", text(kind.name())),
                ],
            ),
            Self::Array { items } => (
                "array",
                vec![(
                    "items",
                    Value::Array(items.iter().map(Self::observe).collect()),
                )],
            ),
            Self::Object { entries } => (
                "object",
                vec![(
                    "entries",
                    Value::Array(
                        entries
                            .iter()
                            .map(|entry| {
                                let mut object = Map::new();
                                object.insert("key".to_owned(), text(&entry.key));
                                object.insert("value".to_owned(), entry.value.observe());
                                Value::Object(object)
                            })
                            .collect(),
                    ),
                )],
            ),
        };
        let mut object = Map::new();
        object.insert("type".to_owned(), text(kind));
        object.extend(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value)),
        );
        Value::Object(object)
    }
}

impl CanonicalValue {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Null | Self::Boolean { .. } | Self::String { .. } => Ok(()),
            Self::Container { container_id, .. } if !container_id.is_empty() => Ok(()),
            Self::Container { .. } => Err(ProtocolError::new("container reference is empty")),
            Self::Integer { value } if canonical_integer(value) => Ok(()),
            Self::Integer { .. } => Err(ProtocolError::new("integer value is not canonical")),
            Self::Float { bits } => {
                let raw = u64::from_str_radix(bits, 16)
                    .map_err(|_| ProtocolError::new("float bits are not lowercase binary64 hex"))?;
                if bits.len() != 16 || bits.bytes().any(|byte| byte.is_ascii_uppercase()) {
                    return Err(ProtocolError::new(
                        "float bits are not lowercase binary64 hex",
                    ));
                }
                let is_nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                    && raw & 0x000f_ffff_ffff_ffff != 0;
                if is_nan && raw != 0x7ff8_0000_0000_0000 {
                    return Err(ProtocolError::new(
                        "float bits do not use the canonical NaN",
                    ));
                }
                Ok(())
            }
            Self::Bytes { base64 } => {
                let decoded = BASE64
                    .decode(base64)
                    .map_err(|_| ProtocolError::new("bytes are not canonical base64"))?;
                if BASE64.encode(decoded) != *base64 {
                    return Err(ProtocolError::new("bytes are not canonical base64"));
                }
                Ok(())
            }
            Self::Array { items } => items.iter().try_for_each(Self::validate),
            Self::Object { entries } => {
                for pair in entries.windows(2) {
                    if pair[0].key.as_bytes() >= pair[1].key.as_bytes() {
                        return Err(ProtocolError::new(
                            "object keys are duplicated or not sorted by UTF-8 bytes",
                        ));
                    }
                }
                entries.iter().try_for_each(|entry| entry.value.validate())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContainerOwner {
    pub operation_id: String,
    pub path: Vec<ValuePathSegment>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ValuePathSegment {
    Key(ValuePathKey),
    Index(ValuePathIndex),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValuePathKey {
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValuePathIndex {
    pub index: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectEntry {
    pub key: String,
    pub value: CanonicalValue,
}

fn is_unsigned_decimal(value: &str) -> bool {
    value == "0"
        || value
            .strip_prefix(|character: char| ('1'..='9').contains(&character))
            .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_decimal(value: &str) -> bool {
    is_unsigned_decimal(value)
        || value
            .strip_prefix('-')
            .is_some_and(|rest| is_unsigned_decimal(rest) && rest != "0")
}

pub(crate) fn canonical_integer(value: &str) -> bool {
    is_decimal(value)
        && value
            .parse::<BigInt>()
            .is_ok_and(|value| value.to_bytes_be().1.len() <= 32)
}
