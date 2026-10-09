use std::fmt;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use num_bigint::BigInt;
#[cfg(feature = "testkit")]
use serde::{Deserialize, Serialize};

use crate::{OperationId, ScalarId};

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

/// Where an operation writes: the field's root, or a container a group created, named by the
/// operation that created it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Address {
    Root,
    Created(OperationId),
}

impl Address {
    /// The container `id` names, where `None` is the root.
    #[must_use]
    pub const fn of(id: Option<OperationId>) -> Self {
        match id {
            None => Self::Root,
            Some(id) => Self::Created(id),
        }
    }

    /// The operation that created this container; `None` for the root.
    #[must_use]
    pub const fn created(self) -> Option<OperationId> {
        match self {
            Self::Root => None,
            Self::Created(id) => Some(id),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "testkit", serde(rename_all = "camelCase"))]
pub enum MarkBoundaryAffinity {
    Fixed,
    Expand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "testkit", derive(Serialize, Deserialize))]
#[cfg_attr(
    feature = "testkit",
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct TextMarkAffinity {
    pub start: MarkBoundaryAffinity,
    pub end: MarkBoundaryAffinity,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: crate::GroupId,
    /// The canonical causal-context root the group commits to: the digest of the clock its author
    /// held.
    pub context_root: [u8; 32],
    /// The canonical lineage key of the field the group was authored for; a group belongs to that
    /// field alone.
    pub lineage: [u8; 32],
    /// How a receiver rebuilds the actor clock the root digests: a base it holds and the actors
    /// past it. Not part of the group's identity; the root is.
    pub witness: crate::witness::Witness,
    pub operations: Vec<Operation>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    ContainerCreate {
        id: OperationId,
        kind: ContainerKind,
        /// The operation of the group that publishes the container, which owns it; the create
        /// itself when no single operation does.
        owner: OperationId,
    },
    CellAssign {
        id: OperationId,
        container_id: Address,
        value: CanonicalValue,
    },
    CountAdd {
        id: OperationId,
        container_id: Address,
        delta: String,
    },
    SetAdd {
        id: OperationId,
        container_id: Address,
        value: CanonicalValue,
    },
    SetRetract {
        id: OperationId,
        container_id: Address,
        value: CanonicalValue,
    },
    MapAssign {
        id: OperationId,
        container_id: Address,
        key: String,
        value: CanonicalValue,
    },
    MapRetract {
        id: OperationId,
        container_id: Address,
        key: String,
    },
    SequenceInsert {
        id: OperationId,
        container_id: Address,
        after_position_id: Option<OperationId>,
        value: CanonicalValue,
    },
    SequenceMove {
        id: OperationId,
        container_id: Address,
        element_id: OperationId,
        after_position_id: Option<OperationId>,
    },
    SequenceRetract {
        id: OperationId,
        container_id: Address,
        element_id: OperationId,
    },
    TextInsert {
        id: OperationId,
        container_id: Address,
        after_scalar_id: Option<ScalarId>,
        text: String,
    },
    TextRetract {
        id: OperationId,
        container_id: Address,
        scalar_ids: Vec<ScalarId>,
    },
    TextMarkAssign {
        id: OperationId,
        container_id: Address,
        scalar_ids: Vec<ScalarId>,
        key: String,
        value: CanonicalValue,
        affinity: TextMarkAffinity,
    },
    TextMarkRetract {
        id: OperationId,
        container_id: Address,
        scalar_ids: Vec<ScalarId>,
        key: String,
        affinity: TextMarkAffinity,
    },
    TreeInsert {
        id: OperationId,
        container_id: Address,
        parent_node_id: Option<OperationId>,
        after_position_id: Option<OperationId>,
        value: CanonicalValue,
    },
    TreeMove {
        id: OperationId,
        container_id: Address,
        node_id: OperationId,
        parent_node_id: Option<OperationId>,
        after_position_id: Option<OperationId>,
    },
    TreeRetract {
        id: OperationId,
        container_id: Address,
        node_id: OperationId,
    },
    /// An operation a state image does not carry: a contribution its field had covered, or a
    /// retraction whose coverage is already settled. It holds its ordinal and renders nothing.
    Elided { id: OperationId },
}

impl Operation {
    #[must_use]
    pub const fn id(&self) -> OperationId {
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
            | Self::Elided { id } => *id,
        }
    }

    /// The element an insert places or a move or retraction names: an insert's own identity.
    #[must_use]
    pub const fn element(&self) -> Option<OperationId> {
        match self {
            Self::SequenceInsert { id, .. }
            | Self::TreeInsert { id, .. }
            | Self::SequenceMove { element_id: id, .. }
            | Self::SequenceRetract { element_id: id, .. }
            | Self::TreeMove { node_id: id, .. }
            | Self::TreeRetract { node_id: id, .. } => Some(*id),
            _ => None,
        }
    }

    #[must_use]
    pub const fn container_id(&self) -> Option<Address> {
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
            | Self::TreeRetract { container_id, .. } => Some(*container_id),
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

#[derive(Clone, Debug, PartialEq)]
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
        container_id: OperationId,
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
    /// The value as an observation spells it.
    #[cfg(feature = "testkit")]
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
                    ("containerId", text(&container_id.to_string())),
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

/// Convex's index-key tags (convex-backend `crates/value/src/sorting.rs` at
/// 306d92ae7c6dd52069ada3cf191f3688895a34a9), and two it never writes for the values a field holds
/// that Convex has no type for: an integer outside int64 and a container reference.
mod tag {
    pub(super) const NULL: u8 = 0x03;
    pub(super) const ZERO: u8 = 0x08;
    pub(super) const FLOAT: u8 = 0x0d;
    pub(super) const FALSE: u8 = 0x0e;
    pub(super) const TRUE: u8 = 0x0f;
    pub(super) const STRING: u8 = 0x10;
    pub(super) const BYTES: u8 = 0x11;
    pub(super) const ARRAY: u8 = 0x12;
    pub(super) const OBJECT: u8 = 0x15;
    pub(super) const WIDE_INTEGER: u8 = 0x16;
    pub(super) const CONTAINER: u8 = 0x17;
    pub(super) const TERMINATOR: u8 = 0x00;
    pub(super) const ESCAPE: u8 = 0xff;
}

impl CanonicalValue {
    /// The value's key as Convex orders it in an index (`write_sort_key`): bytes that compare as
    /// Convex compares the values, equal exactly when the values are. A set keys its members by it.
    #[must_use]
    pub fn key(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_key(&mut out);
        out
    }

    fn write_key(&self, out: &mut Vec<u8>) {
        match self {
            Self::Null => out.push(tag::NULL),
            Self::Boolean { value } => out.push(if *value { tag::TRUE } else { tag::FALSE }),
            Self::Integer { value } => {
                if let Ok(integer) = value.parse::<i64>() {
                    write_integer(integer, out);
                } else {
                    out.push(tag::WIDE_INTEGER);
                    write_escaped(value.as_bytes(), out);
                }
            }
            Self::Float { bits } => {
                let bits = u64::from_str_radix(bits, 16).unwrap_or_default();
                let ordered = if bits >> 63 == 1 {
                    !bits
                } else {
                    bits | 1 << 63
                };
                out.push(tag::FLOAT);
                out.extend_from_slice(&ordered.to_be_bytes());
            }
            Self::String { value } => {
                out.push(tag::STRING);
                write_escaped(value.as_bytes(), out);
            }
            Self::Bytes { base64 } => {
                out.push(tag::BYTES);
                write_escaped(&BASE64.decode(base64).unwrap_or_default(), out);
            }
            Self::Container { container_id, .. } => {
                out.push(tag::CONTAINER);
                out.extend_from_slice(container_id.as_bytes());
            }
            Self::Array { items } => {
                out.push(tag::ARRAY);
                for item in items {
                    item.write_key(out);
                }
                out.push(tag::TERMINATOR);
            }
            Self::Object { entries } => {
                out.push(tag::OBJECT);
                for entry in entries {
                    write_escaped(entry.key.as_bytes(), out);
                    // An empty field name is told apart from the object's end.
                    if entry.key.is_empty() {
                        out.push(tag::ESCAPE);
                    }
                    entry.value.write_key(out);
                }
                out.push(tag::TERMINATOR);
            }
        }
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Null | Self::Boolean { .. } | Self::String { .. } | Self::Container { .. } => {
                Ok(())
            }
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

#[derive(Clone, Debug, PartialEq)]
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

/// An int64 in the fewest of 1, 2, 4 or 8 big-endian bytes, its tag that many steps from zero's.
fn write_integer(value: i64, out: &mut Vec<u8>) {
    let steps: u8 = match value {
        0 => {
            out.push(tag::ZERO);
            return;
        }
        -128..=127 => 1,
        -32_768..=32_767 => 2,
        -2_147_483_648..=2_147_483_647 => 3,
        _ => 4,
    };
    out.push(if value < 0 {
        tag::ZERO - steps
    } else {
        tag::ZERO + steps
    });
    let width = 1_usize << (steps - 1);
    out.extend_from_slice(&value.to_be_bytes()[8 - width..]);
}

/// `bytes` with every terminator escaped, then a terminator.
fn write_escaped(bytes: &[u8], out: &mut Vec<u8>) {
    for &byte in bytes {
        out.push(byte);
        if byte == tag::TERMINATOR {
            out.push(tag::ESCAPE);
        }
    }
    out.push(tag::TERMINATOR);
}
