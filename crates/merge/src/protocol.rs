use std::fmt;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use crate::{OperationId, ScalarId, ScalarRun};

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
pub enum MarkBoundaryAffinity {
    Fixed,
    Expand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
        delta: crate::integer::Integer,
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
    SequenceInsert(Box<SequenceInsert>),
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
        /// The scalars named, as the wire's ascending runs.
        scalars: Vec<ScalarRun>,
    },
    /// Boxed, with the tree placements, so the operations most groups carry stay small.
    TextMarkAssign(Box<MarkAssign>),
    TextMarkRetract {
        id: OperationId,
        container_id: Address,
        /// The scalars named, as the wire's ascending runs.
        scalars: Vec<ScalarRun>,
        key: String,
        affinity: TextMarkAffinity,
    },
    TreeInsert(Box<TreeInsert>),
    TreeMove(Box<TreeMove>),
    TreeRetract {
        id: OperationId,
        container_id: Address,
        node_id: OperationId,
    },
    /// An operation a state image does not carry: a contribution its field had covered, or a
    /// retraction whose coverage is already settled. It holds its ordinal and renders nothing.
    Elided {
        id: OperationId,
    },
}

const _: () = assert!(size_of::<Operation>() <= 112);

#[derive(Clone, Debug, PartialEq)]
pub struct SequenceInsert {
    pub id: OperationId,
    pub container_id: Address,
    pub after_position_id: Option<OperationId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkAssign {
    pub id: OperationId,
    pub container_id: Address,
    /// The scalars named, as the wire's ascending runs.
    pub scalars: Vec<ScalarRun>,
    pub key: String,
    pub value: CanonicalValue,
    pub affinity: TextMarkAffinity,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeInsert {
    pub id: OperationId,
    pub container_id: Address,
    pub parent_node_id: Option<OperationId>,
    pub after_position_id: Option<OperationId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeMove {
    pub id: OperationId,
    pub container_id: Address,
    pub node_id: OperationId,
    pub parent_node_id: Option<OperationId>,
    pub after_position_id: Option<OperationId>,
}

impl Operation {
    /// A sequence placement's container and anchor: an insert's or a move's.
    #[must_use]
    pub fn sequence_place(&self) -> Option<(Address, Option<OperationId>)> {
        match self {
            Self::SequenceInsert(insert) => Some((insert.container_id, insert.after_position_id)),
            Self::SequenceMove {
                container_id,
                after_position_id,
                ..
            } => Some((*container_id, *after_position_id)),
            _ => None,
        }
    }

    /// A tree placement's container, parent and anchor: an insert's or a move's.
    #[must_use]
    pub fn tree_place(&self) -> Option<(Address, Option<OperationId>, Option<OperationId>)> {
        match self {
            Self::TreeInsert(insert) => Some((
                insert.container_id,
                insert.parent_node_id,
                insert.after_position_id,
            )),
            Self::TreeMove(placed) => Some((
                placed.container_id,
                placed.parent_node_id,
                placed.after_position_id,
            )),
            _ => None,
        }
    }

    /// The value an operation writes, when it writes one.
    #[must_use]
    pub fn written(&self) -> Option<&CanonicalValue> {
        match self {
            Self::CellAssign { value, .. }
            | Self::SetAdd { value, .. }
            | Self::MapAssign { value, .. } => Some(value),
            Self::SequenceInsert(insert) => Some(&insert.value),
            Self::TreeInsert(insert) => Some(&insert.value),
            Self::TextMarkAssign(mark) => Some(&mark.value),
            _ => None,
        }
    }

    /// A mark's key and the affinity its window freezes with.
    #[must_use]
    pub fn mark(&self) -> Option<(&str, TextMarkAffinity)> {
        match self {
            Self::TextMarkRetract { key, affinity, .. } => Some((key, *affinity)),
            Self::TextMarkAssign(mark) => Some((&mark.key, mark.affinity)),
            _ => None,
        }
    }

    /// The scalars a text retraction or mark names.
    #[must_use]
    pub fn named_scalars(&self) -> Option<&[ScalarRun]> {
        match self {
            Self::TextRetract { scalars, .. } | Self::TextMarkRetract { scalars, .. } => {
                Some(scalars)
            }
            Self::TextMarkAssign(mark) => Some(&mark.scalars),
            _ => None,
        }
    }

    #[must_use]
    pub fn id(&self) -> OperationId {
        match self {
            Self::ContainerCreate { id, .. }
            | Self::CellAssign { id, .. }
            | Self::CountAdd { id, .. }
            | Self::SetAdd { id, .. }
            | Self::SetRetract { id, .. }
            | Self::MapAssign { id, .. }
            | Self::MapRetract { id, .. }
            | Self::SequenceMove { id, .. }
            | Self::SequenceRetract { id, .. }
            | Self::TextInsert { id, .. }
            | Self::TextRetract { id, .. }
            | Self::TextMarkRetract { id, .. }
            | Self::TreeRetract { id, .. }
            | Self::Elided { id } => *id,
            Self::TextMarkAssign(mark) => mark.id,
            Self::SequenceInsert(insert) => insert.id,
            Self::TreeInsert(insert) => insert.id,
            Self::TreeMove(placed) => placed.id,
        }
    }

    /// The element an insert places or a move or retraction names: an insert's own identity.
    #[must_use]
    pub fn element(&self) -> Option<OperationId> {
        match self {
            Self::SequenceMove { element_id: id, .. }
            | Self::SequenceRetract { element_id: id, .. }
            | Self::TreeRetract { node_id: id, .. } => Some(*id),
            Self::SequenceInsert(insert) => Some(insert.id),
            Self::TreeInsert(insert) => Some(insert.id),
            Self::TreeMove(placed) => Some(placed.node_id),
            _ => None,
        }
    }

    #[must_use]
    pub fn container_id(&self) -> Option<Address> {
        match self {
            Self::CellAssign { container_id, .. }
            | Self::CountAdd { container_id, .. }
            | Self::SetAdd { container_id, .. }
            | Self::SetRetract { container_id, .. }
            | Self::MapAssign { container_id, .. }
            | Self::MapRetract { container_id, .. }
            | Self::SequenceMove { container_id, .. }
            | Self::SequenceRetract { container_id, .. }
            | Self::TextInsert { container_id, .. }
            | Self::TextRetract { container_id, .. }
            | Self::TextMarkRetract { container_id, .. }
            | Self::TreeRetract { container_id, .. } => Some(*container_id),
            Self::SequenceInsert(insert) => Some(insert.container_id),
            Self::TextMarkAssign(mark) => Some(mark.container_id),
            Self::TreeInsert(insert) => Some(insert.container_id),
            Self::TreeMove(placed) => Some(placed.container_id),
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

impl CanonicalValue {}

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

pub(crate) fn is_decimal(value: &str) -> bool {
    is_unsigned_decimal(value)
        || value
            .strip_prefix('-')
            .is_some_and(|rest| is_unsigned_decimal(rest) && rest != "0")
}

/// The most decimal digits a 32-byte magnitude spells (2^256 - 1 has 78): text longer than that
/// is refused before it is parsed, so a check costs the digits it reads.
const MOST_DIGITS: usize = 78;

pub(crate) fn canonical_integer(value: &str) -> bool {
    is_decimal(value)
        && value.trim_start_matches('-').len() <= MOST_DIGITS
        && crate::integer::Integer::parse(value).is_some_and(|value| value.magnitude().len() <= 32)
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
