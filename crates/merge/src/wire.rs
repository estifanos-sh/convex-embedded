//! Canonical group bytes decoded into the model the merge engine evaluates.
//!
//! This is the bridge that makes the engine usable by a product rather than by a fixture. The
//! conformance suite feeds the engine a readable scenario; a running replica has bytes. Both must
//! reach the same operations, because a divergence here is a group that merges one way on the
//! device that wrote it and another way everywhere else.
//!
//! Identities are spelled the way the readable model spells them — `actor:counter:ordinal` — so the
//! engine sees one vocabulary whichever side fed it. The actor is the raw 16 bytes as hex, which is
//! what makes the two spellings the same string for the same identity.

use crate::hash::HashMap;

use base64::Engine as _;

use crate::bytes::{self, hex, VarintError};
use crate::protocol::{
    CanonicalValue, ContainerKind, ContainerOwner, Group, Operation, ValuePathIndex, ValuePathKey,
    ValuePathSegment,
};

/// `declaredBytes 4 || groupId 24 || contextRoot 32 || fieldLineage 32 || count 2`,
/// then `count` operations, then the witness of the context the root digests, which runs to the
/// end of the frame.
pub(crate) const PRELUDE_BYTES: usize = 94;
const ACTOR_BYTES: usize = 16;
const GROUP_ID_BYTES: usize = 24;
const OPERATION_ID_BYTES: usize = crate::OPERATION_BYTES;
const SCALAR_ID_BYTES: usize = crate::SCALAR_BYTES;
/// A text scalar's offset is any `u16`: an insertion holds at most 65,536 scalars.
const MAX_SCALAR_OFFSET: u16 = u16::MAX;
/// The scalars one retract or mark may cover: the same bound as one insert may write.
const MAX_REFERENCED_SCALARS: usize = 65_536;
/// Arrays and objects nest at most this deep; a scalar may sit inside the deepest of them.
const MAX_NESTING: usize = 16;
const MAX_MAGNITUDE_BYTES: usize = 32;
/// The one NaN a value may carry, so equal values have equal bytes.
const CANONICAL_NAN: u64 = 0x7ff8_0000_0000_0000;

/// Why a frame is not a group. Each names a different thing to fix, which is why they are separate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    Truncated,
    DeclaredLengthMismatch,
    ZeroActor,
    EmptyGroup,
    UnknownTag,
    NonCanonical,
    InvalidUtf8,
    ScalarOffsetOverflow,
    LimitExceeded,
    TrailingBytes,
}

impl WireError {
    /// The append refusal this decode failure is.
    #[must_use]
    pub const fn refusal(&self) -> crate::Refusal {
        match self {
            Self::Truncated => crate::Refusal::Truncated,
            Self::DeclaredLengthMismatch => crate::Refusal::DeclaredLengthMismatch,
            Self::ZeroActor => crate::Refusal::ZeroActor,
            Self::EmptyGroup => crate::Refusal::EmptyGroup,
            Self::UnknownTag => crate::Refusal::UnknownTag,
            Self::NonCanonical => crate::Refusal::NonCanonical,
            Self::InvalidUtf8 => crate::Refusal::InvalidUtf8,
            Self::ScalarOffsetOverflow => crate::Refusal::ScalarOffsetOverflow,
            Self::LimitExceeded => crate::Refusal::LimitExceeded,
            Self::TrailingBytes => crate::Refusal::TrailingBytes,
        }
    }

    /// The code every decoder spells this refusal with.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.refusal().code()
    }
}

/// The shared cursor speaking this decoder's vocabulary. A short read here is always truncation;
/// no group field is optional.
struct Reader<'a>(bytes::Reader<'a>);

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self(bytes::Reader::new(bytes))
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], WireError> {
        self.0.take(count).ok_or(WireError::Truncated)
    }

    fn byte(&mut self) -> Result<u8, WireError> {
        self.0.byte().ok_or(WireError::Truncated)
    }

    /// Minimal LEB128. A redundant continuation byte is noncanonical rather than merely wasteful:
    /// two spellings of one length would be two spellings of one group. A canonically spelled
    /// value too wide for the field is a limit, not a malformed frame.
    fn vu32(&mut self) -> Result<usize, WireError> {
        let value = self.0.vu32().map_err(|error| match error {
            VarintError::Truncated => WireError::Truncated,
            VarintError::NonCanonical => WireError::NonCanonical,
            VarintError::Overflow => WireError::LimitExceeded,
        })?;
        usize::try_from(value).map_err(|_| WireError::LimitExceeded)
    }

    fn rest(&self) -> &'a [u8] {
        self.0.rest()
    }
}

fn nonzero_actor(identity: &[u8]) -> Result<(), WireError> {
    if identity[..ACTOR_BYTES].iter().all(|byte| *byte == 0) {
        return Err(WireError::ZeroActor);
    }
    Ok(())
}

fn u64_be(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0u64, |value, byte| (value << 8) | u64::from(*byte))
}

/// `actor:counter` — the same spelling the readable model uses for a group.
fn group_text(bytes: &[u8]) -> String {
    format!(
        "{}:{}",
        hex(&bytes[..ACTOR_BYTES]),
        u64_be(&bytes[ACTOR_BYTES..])
    )
}

/// `actor:counter:ordinal` for an operation, element, node, or position.
fn operation_text(bytes: &[u8]) -> String {
    format!(
        "{}:{}",
        group_text(&bytes[..GROUP_ID_BYTES]),
        u16::from_be_bytes([bytes[GROUP_ID_BYTES], bytes[GROUP_ID_BYTES + 1]])
    )
}

/// `actor:counter:ordinal/offset` for a text scalar.
fn scalar_text(bytes: &[u8]) -> String {
    let offset =
        (u16::from(bytes[OPERATION_ID_BYTES]) << 8) | u16::from(bytes[OPERATION_ID_BYTES + 1]);
    format!("{}/{offset}", operation_text(&bytes[..OPERATION_ID_BYTES]))
}

fn read_identity(reader: &mut Reader<'_>, width: usize) -> Result<Vec<u8>, WireError> {
    let bytes = reader.take(width)?;
    nonzero_actor(bytes)?;
    Ok(bytes.to_vec())
}

/// Root or one dynamic container. The root's address is the reserved empty container id, which is
/// how the readable model names it.
fn read_address(reader: &mut Reader<'_>, root: &str) -> Result<String, WireError> {
    match reader.byte()? {
        0x00 => Ok(root.to_owned()),
        0x01 => {
            let bytes = read_identity(reader, OPERATION_ID_BYTES)?;
            Ok(operation_text(&bytes))
        }
        _ => Err(WireError::UnknownTag),
    }
}

fn read_optional_operation(reader: &mut Reader<'_>) -> Result<Option<String>, WireError> {
    match reader.byte()? {
        0x00 => Ok(None),
        0x01 => Ok(Some(operation_text(&read_identity(
            reader,
            OPERATION_ID_BYTES,
        )?))),
        _ => Err(WireError::NonCanonical),
    }
}

fn read_optional_scalar(reader: &mut Reader<'_>) -> Result<Option<String>, WireError> {
    match reader.byte()? {
        0x00 => Ok(None),
        0x01 => {
            let bytes = read_identity(reader, SCALAR_ID_BYTES)?;
            Ok(Some(scalar_text(&bytes)))
        }
        _ => Err(WireError::NonCanonical),
    }
}

fn read_string(reader: &mut Reader<'_>) -> Result<String, WireError> {
    let length = reader.vu32()?;
    let bytes = reader.take(length)?;
    String::from_utf8(bytes.to_vec()).map_err(|_| WireError::InvalidUtf8)
}

/// A nonempty list of scalar runs, each `operation || offset || count`, strictly ascending by
/// operation then offset with no two runs of one operation touching. Strictness is what rejects
/// a duplicate, and refusing a touching pair is what gives one set of scalars exactly one
/// encoding. The list expands to at most [`MAX_REFERENCED_SCALARS`] scalars.
fn read_scalar_ids(reader: &mut Reader<'_>) -> Result<Vec<String>, WireError> {
    let runs = reader.vu32()?;
    if runs == 0 {
        return Err(WireError::NonCanonical);
    }
    let mut previous: Option<(Vec<u8>, usize)> = None;
    let mut ids = Vec::new();
    for _ in 0..runs {
        let operation = read_identity(reader, OPERATION_ID_BYTES)?;
        let offset = usize::from(u16::from_be_bytes([reader.byte()?, reader.byte()?]));
        let count = reader.vu32()?;
        if count == 0 {
            return Err(WireError::NonCanonical);
        }
        let end = offset + count;
        if end - 1 > usize::from(MAX_SCALAR_OFFSET) {
            return Err(WireError::ScalarOffsetOverflow);
        }
        if let Some((prior, prior_end)) = &previous {
            match prior.as_slice().cmp(operation.as_slice()) {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal if *prior_end < offset => {}
                _ => return Err(WireError::NonCanonical),
            }
        }
        if ids.len() + count > MAX_REFERENCED_SCALARS {
            return Err(WireError::LimitExceeded);
        }
        let operation_text = operation_text(&operation);
        ids.extend((offset..end).map(|offset| format!("{operation_text}/{offset}")));
        previous = Some((operation, end));
    }
    Ok(ids)
}

/// Two bits: bit one expands the start, bit zero expands the end. There is no third spelling.
fn read_affinity(reader: &mut Reader<'_>) -> Result<u8, WireError> {
    let affinity = reader.byte()?;
    if affinity > 0b11 {
        return Err(WireError::UnknownTag);
    }
    Ok(affinity)
}

fn read_bigint(reader: &mut Reader<'_>) -> Result<String, WireError> {
    let descriptor = reader.byte()?;
    let negative = descriptor & 0x80 != 0;
    let length = usize::from(descriptor & 0x7f);
    if length > MAX_MAGNITUDE_BYTES {
        return Err(WireError::NonCanonical);
    }
    if length == 0 {
        // Zero has one spelling: no sign and no magnitude. A signed zero would be a second.
        if negative {
            return Err(WireError::NonCanonical);
        }
        return Ok("0".to_owned());
    }
    let magnitude = reader.take(length)?;
    if magnitude[0] == 0 {
        return Err(WireError::NonCanonical);
    }
    let mut value = num_bigint::BigInt::from(0);
    for byte in magnitude {
        value = (value << 8) + num_bigint::BigInt::from(*byte);
    }
    if negative {
        value = -value;
    }
    Ok(value.to_string())
}

fn read_value(reader: &mut Reader<'_>, depth: usize) -> Result<CanonicalValue, WireError> {
    match reader.byte()? {
        0x00 => Ok(CanonicalValue::Null),
        0x01 => Ok(CanonicalValue::Boolean { value: false }),
        0x02 => Ok(CanonicalValue::Boolean { value: true }),
        0x03 => Ok(CanonicalValue::String {
            value: read_string(reader)?,
        }),
        0x04 => Ok(CanonicalValue::Integer {
            value: read_bigint(reader)?,
        }),
        0x05 => {
            let bits = u64_be(reader.take(8)?);
            let nan = bits & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                && bits & 0x000f_ffff_ffff_ffff != 0;
            if nan && bits != CANONICAL_NAN {
                return Err(WireError::NonCanonical);
            }
            Ok(CanonicalValue::Float {
                bits: format!("{bits:016x}"),
            })
        }
        0x06 => {
            let length = reader.vu32()?;
            let bytes = reader.take(length)?;
            Ok(CanonicalValue::Bytes {
                base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            })
        }
        0x07 => {
            let bytes = read_identity(reader, OPERATION_ID_BYTES)?;
            // Resolved from the named `containerCreate` after the complete group has been decoded.
            Ok(CanonicalValue::Container {
                container_id: operation_text(&bytes),
                kind: ContainerKind::Text,
            })
        }
        0x08 => {
            if depth >= MAX_NESTING {
                return Err(WireError::LimitExceeded);
            }
            let count = reader.vu32()?;
            if count > 8_192 {
                return Err(WireError::LimitExceeded);
            }
            let mut items = Vec::with_capacity(count.min(1_024));
            for _ in 0..count {
                items.push(read_value(reader, depth + 1)?);
            }
            Ok(CanonicalValue::Array { items })
        }
        0x09 => {
            if depth >= MAX_NESTING {
                return Err(WireError::LimitExceeded);
            }
            let count = reader.vu32()?;
            if count > 1_024 {
                return Err(WireError::LimitExceeded);
            }
            let mut entries: Vec<crate::protocol::ObjectEntry> =
                Vec::with_capacity(count.min(1_024));
            for _ in 0..count {
                let key = read_string(reader)?;
                // Ordered and unique by raw UTF-8 bytes, so one object has exactly one encoding.
                if entries
                    .last()
                    .is_some_and(|previous| previous.key.as_bytes() >= key.as_bytes())
                {
                    return Err(WireError::NonCanonical);
                }
                entries.push(crate::protocol::ObjectEntry {
                    key,
                    value: read_value(reader, depth + 1)?,
                });
            }
            Ok(CanonicalValue::Object { entries })
        }
        _ => Err(WireError::UnknownTag),
    }
}

/// Decode one complete group frame into the group the engine merges.
///
/// The frame's declared length is checked against the bytes actually received, because it is the
/// only field that can catch a frame reassembled from the wrong pieces.
/// Point each `container.create` at the operation that publishes its ref, and at where inside that
/// operation's value it sits.
///
/// the rule: create "accepts no owner path: the engine derives the owner operation and
/// canonical path from exactly one publication of that ref in the same group". The frame carries
/// only the kind, so the owner has to be recovered here. Left naming itself — which is what a
/// decoder that skipped this step produced — a create can never activate: activation asks whether
/// the owner is a materialized winner among some container's operations, and a create belongs to no
/// container, so it is never among them and every dynamic container stays inert.
///
/// Zero or several publications leave the create naming itself. The law rejects the whole group for
/// that, but rejecting here would refuse frames this decoder has always accepted; the container
/// simply stays inactive, which is what it already did.
fn derive_container_owners(operations: &mut [Operation]) {
    if !operations
        .iter()
        .any(|operation| matches!(operation, Operation::ContainerCreate { .. }))
    {
        return;
    }
    let mut published: HashMap<String, (usize, ContainerOwner)> = HashMap::default();
    for operation in operations.iter() {
        if let Some(value) = operation_value(operation) {
            publications_in(value, operation.id(), None, &mut published);
        }
    }
    for operation in operations.iter_mut() {
        if let Operation::ContainerCreate { id, owner, .. } = operation {
            if let Some((1, found)) = published.remove(id.as_str()) {
                *owner = found;
            }
        }
    }
}

fn resolve_container_kinds(operations: &mut [Operation]) {
    let creates: HashMap<String, ContainerKind> = operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::ContainerCreate { id, kind, .. } => Some((id.clone(), *kind)),
            _ => None,
        })
        .collect();
    for operation in operations {
        if let Some(value) = operation_value_mut(operation) {
            resolve_value_kinds(value, &creates);
        }
    }
}

fn resolve_value_kinds(value: &mut CanonicalValue, creates: &HashMap<String, ContainerKind>) {
    match value {
        CanonicalValue::Container { container_id, kind } => {
            if let Some(created) = creates.get(container_id) {
                *kind = *created;
            }
        }
        CanonicalValue::Array { items } => {
            for item in items {
                resolve_value_kinds(item, creates);
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                resolve_value_kinds(&mut entry.value, creates);
            }
        }
        _ => {}
    }
}

/// The value an operation publishes, for the operations that may own a container.
///
/// The set `validate.rs`/`validate.ts` allow as owners, and no wider: a set retraction or a text
/// mark carries a value but cannot own what it names. `frame.ts` has to admit exactly these, or the
/// two decoders can disagree about which operation owns a container in one frame.
fn operation_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::CellAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn operation_value_mut(operation: &mut Operation) -> Option<&mut CanonicalValue> {
    match operation {
        Operation::CellAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::SetRetract { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TextMarkAssign { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

/// Records every container `value` names into `published`, in one walk of the group's values:
/// how many times each is named, and where it was first. Each reference counts, so two inside one
/// array are two publications and take no owner. An owner's path is the step from the published
/// value to the item or entry holding the reference, one segment deep, as `frame.ts` records it.
fn publications_in(
    value: &CanonicalValue,
    operation: &str,
    step: Option<&ValuePathSegment>,
    published: &mut HashMap<String, (usize, ContainerOwner)>,
) {
    match value {
        CanonicalValue::Container { container_id, .. } => {
            if let Some((count, _)) = published.get_mut(container_id.as_str()) {
                *count += 1;
            } else {
                published.insert(
                    container_id.clone(),
                    (
                        1,
                        ContainerOwner {
                            operation_id: operation.to_owned(),
                            path: step.into_iter().cloned().collect(),
                        },
                    ),
                );
            }
        }
        CanonicalValue::Array { items } => {
            for (index, item) in items.iter().enumerate() {
                if let Some(step) = step {
                    publications_in(item, operation, Some(step), published);
                } else {
                    let here = ValuePathSegment::Index(ValuePathIndex {
                        index: index.to_string(),
                    });
                    publications_in(item, operation, Some(&here), published);
                }
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                if let Some(step) = step {
                    publications_in(&entry.value, operation, Some(step), published);
                } else {
                    let here = ValuePathSegment::Key(ValuePathKey {
                        key: entry.key.clone(),
                    });
                    publications_in(&entry.value, operation, Some(&here), published);
                }
            }
        }
        _ => {}
    }
}

pub fn decode_group(bytes: &[u8]) -> Result<Group, WireError> {
    decode_frame(bytes).map(|(group, _)| group)
}

/// The bytes a group's identity is: its prelude past the declared length, and its operations. The
/// witness that follows is how one receiver rebuilds the context the prelude's root commits to;
/// two frames of one group may describe it against different bases and are still one group.
pub fn canonical_bytes(bytes: &[u8]) -> Result<&[u8], WireError> {
    let witness = decode_frame(bytes)?.1;
    Ok(&bytes[4..witness])
}

#[cfg(feature = "testkit")]
thread_local! {
    static DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Group frames decoded on this thread: the decoding work a cost gate counts.
#[cfg(feature = "testkit")]
#[must_use]
pub fn decodes() -> usize {
    DECODES.with(std::cell::Cell::get)
}

/// The group, and where its witness starts.
fn decode_frame(bytes: &[u8]) -> Result<(Group, usize), WireError> {
    #[cfg(feature = "testkit")]
    DECODES.with(|decodes| decodes.set(decodes.get() + 1));
    if bytes.len() < PRELUDE_BYTES {
        return Err(WireError::Truncated);
    }
    let declared = usize::try_from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
    if declared != Ok(bytes.len()) {
        return Err(WireError::DeclaredLengthMismatch);
    }

    let group_bytes = &bytes[4..4 + GROUP_ID_BYTES];
    nonzero_actor(group_bytes)?;
    let group_id = group_text(group_bytes);
    let actor_id = hex(&group_bytes[..ACTOR_BYTES]);
    let counter = u64_be(&group_bytes[ACTOR_BYTES..]).to_string();
    // Every frame commits to the clock its author held, the empty clock included. The codec reads
    // the digest structurally; whether any clock digests to it is the engine's question, and the
    // all-zero bytes are simply a root no clock produces.
    let context_root = bytes[28..60].try_into().map_err(|_| WireError::Truncated)?;
    let lineage = bytes[60..92].try_into().map_err(|_| WireError::Truncated)?;
    let operation_count = usize::from(u16::from_be_bytes([bytes[92], bytes[93]]));
    if operation_count == 0 {
        return Err(WireError::EmptyGroup);
    }
    if operation_count > 256 {
        return Err(WireError::LimitExceeded);
    }

    if operation_count > bytes.len() - PRELUDE_BYTES {
        return Err(WireError::Truncated);
    }
    let root = String::new();
    let mut reader = Reader::new(&bytes[PRELUDE_BYTES..]);
    let mut operations = Vec::with_capacity(operation_count);
    for ordinal in 0..operation_count {
        let id = format!("{group_id}:{ordinal}");
        operations.push(read_operation(&mut reader, &id, &root)?);
    }
    // What follows the operations is the witness: how a receiver rebuilds the clock the root
    // digests. Whether it does is the engine's question, since only it holds the base and the
    // heights of the groups the changes name.
    let witness_at = bytes.len() - reader.rest().len();
    let witness = crate::witness::Witness::decode(reader.rest())?;
    resolve_container_kinds(&mut operations);
    derive_container_owners(&mut operations);

    Ok((
        Group {
            id: group_id,
            actor_id,
            counter,
            context_root,
            lineage,
            witness,
            operations,
        },
        witness_at,
    ))
}

/// Each operation of `frame`, spelled as the frame spells it: what a state image keeps of a group.
#[cfg(feature = "testkit")]
pub(crate) fn frame_operations(frame: &[u8]) -> Result<Vec<&[u8]>, WireError> {
    let (group, witness) = decode_frame(frame)?;
    let mut reader = Reader::new(&frame[PRELUDE_BYTES..witness]);
    let root = String::new();
    let mut operations = Vec::with_capacity(group.operations.len());
    for operation in &group.operations {
        let start = reader.rest();
        read_operation(&mut reader, operation.id(), &root)?;
        operations.push(&start[..start.len() - reader.rest().len()]);
    }
    Ok(operations)
}

fn read_operation(reader: &mut Reader<'_>, id: &str, root: &str) -> Result<Operation, WireError> {
    let tag = reader.byte()?;
    match tag {
        0x00 => {
            let kind = reader.byte()?;
            let kind = container_kind(kind)?;
            Ok(Operation::ContainerCreate {
                id: id.to_owned(),
                kind,
                owner: ContainerOwner {
                    operation_id: id.to_owned(),
                    path: Vec::new(),
                },
            })
        }
        0x01..=0x10 => read_addressed(reader, id, root, tag),
        _ => Err(WireError::UnknownTag),
    }
}

fn container_kind(tag: u8) -> Result<ContainerKind, WireError> {
    Ok(match tag {
        0 => ContainerKind::Cell,
        1 => ContainerKind::Count,
        2 => ContainerKind::Set,
        3 => ContainerKind::Map,
        4 => ContainerKind::Sequence,
        5 => ContainerKind::Text,
        6 => ContainerKind::Tree,
        _ => return Err(WireError::UnknownTag),
    })
}

fn read_addressed(
    reader: &mut Reader<'_>,
    id: &str,
    root: &str,
    tag: u8,
) -> Result<Operation, WireError> {
    let container_id = read_address(reader, root)?;
    let id = id.to_owned();
    Ok(match tag {
        0x01 => Operation::CellAssign {
            id,
            container_id,
            value: read_value(reader, 0)?,
        },
        0x02 => Operation::CountAdd {
            id,
            container_id,
            delta: read_bigint(reader)?,
        },
        0x03 => Operation::SetAdd {
            id,
            container_id,
            value: read_value(reader, 0)?,
        },
        0x04 => Operation::SetRetract {
            id,
            container_id,
            value: read_value(reader, 0)?,
        },
        0x05 => {
            let key = read_string(reader)?;
            Operation::MapAssign {
                id,
                container_id,
                key,
                value: read_value(reader, 0)?,
            }
        }
        0x06 => Operation::MapRetract {
            id,
            container_id,
            key: read_string(reader)?,
        },
        0x07 => {
            let after_position_id = read_optional_operation(reader)?;
            Operation::SequenceInsert {
                element_id: id.clone(),
                id,
                container_id,
                after_position_id,
                value: read_value(reader, 0)?,
            }
        }
        0x08 => {
            let element_id = operation_text(&read_identity(reader, OPERATION_ID_BYTES)?);
            Operation::SequenceMove {
                id,
                container_id,
                element_id,
                after_position_id: read_optional_operation(reader)?,
            }
        }
        0x09 => Operation::SequenceRetract {
            id,
            container_id,
            element_id: operation_text(&read_identity(reader, OPERATION_ID_BYTES)?),
        },
        _ => return read_text_or_tree(reader, id, container_id, tag),
    })
}

fn read_text_or_tree(
    reader: &mut Reader<'_>,
    id: String,
    container_id: String,
    tag: u8,
) -> Result<Operation, WireError> {
    Ok(match tag {
        0x0a => {
            let after_scalar_id = read_optional_scalar(reader)?;
            let text = read_string(reader)?;
            if text.is_empty() {
                return Err(WireError::NonCanonical);
            }
            // Every scalar of an insertion must be addressable by a `u16` offset.
            if text.chars().count() > MAX_REFERENCED_SCALARS {
                return Err(WireError::LimitExceeded);
            }
            Operation::TextInsert {
                id,
                container_id,
                after_scalar_id,
                text,
            }
        }
        0x0b => Operation::TextRetract {
            id,
            container_id,
            scalar_ids: read_scalar_ids(reader)?,
        },
        0x0c => {
            let scalar_ids = read_scalar_ids(reader)?;
            let key = read_string(reader)?;
            let value = read_value(reader, 0)?;
            let affinity = Some(affinity_of(read_affinity(reader)?));
            Operation::TextMarkAssign {
                id,
                container_id,
                scalar_ids,
                key,
                value,
                affinity,
            }
        }
        0x0d => {
            let scalar_ids = read_scalar_ids(reader)?;
            let key = read_string(reader)?;
            let affinity = Some(affinity_of(read_affinity(reader)?));
            Operation::TextMarkRetract {
                id,
                container_id,
                scalar_ids,
                key,
                affinity,
            }
        }
        0x0e => {
            let parent_node_id = read_optional_operation(reader)?;
            let after_position_id = read_optional_operation(reader)?;
            Operation::TreeInsert {
                node_id: id.clone(),
                id,
                container_id,
                parent_node_id,
                after_position_id,
                value: read_value(reader, 0)?,
            }
        }
        0x0f => {
            let node_id = operation_text(&read_identity(reader, OPERATION_ID_BYTES)?);
            Operation::TreeMove {
                id,
                container_id,
                node_id,
                parent_node_id: read_optional_operation(reader)?,
                after_position_id: read_optional_operation(reader)?,
            }
        }
        0x10 => Operation::TreeRetract {
            id,
            container_id,
            node_id: operation_text(&read_identity(reader, OPERATION_ID_BYTES)?),
        },
        _ => return Err(WireError::UnknownTag),
    })
}

/// Both boundaries are always present on the wire, so this never answers `None`: an absent
/// affinity would be a third spelling the grammar does not have.
fn affinity_of(bits: u8) -> crate::protocol::TextMarkAffinity {
    crate::protocol::TextMarkAffinity {
        start: boundary(bits & 0b10 != 0),
        end: boundary(bits & 0b01 != 0),
    }
}

fn boundary(expands: bool) -> crate::protocol::MarkBoundaryAffinity {
    if expands {
        crate::protocol::MarkBoundaryAffinity::Expand
    } else {
        crate::protocol::MarkBoundaryAffinity::Fixed
    }
}

/// One group as a state image carries it: the operations its field still holds, each at its own
/// ordinal and spelled as its frame spelled it, and every other ordinal elided, so each operation
/// keeps the identity and the place in its group that its frame gave it.
pub(crate) fn decode_kept(
    group: &[u8; GROUP_ID_BYTES],
    lineage: [u8; 32],
    kept: &[(usize, &[u8])],
) -> Result<Group, WireError> {
    nonzero_actor(group)?;
    let group_id = group_text(group);
    let root = String::new();
    let mut operations = Vec::with_capacity(kept.last().map_or(0, |(ordinal, _)| ordinal + 1));
    for (ordinal, bytes) in kept {
        if *ordinal < operations.len() || *ordinal > 255 {
            return Err(WireError::NonCanonical);
        }
        while operations.len() < *ordinal {
            operations.push(Operation::Elided {
                id: format!("{group_id}:{}", operations.len()),
            });
        }
        let id = format!("{group_id}:{ordinal}");
        let mut reader = Reader::new(bytes);
        operations.push(read_operation(&mut reader, &id, &root)?);
        if !reader.rest().is_empty() {
            return Err(WireError::TrailingBytes);
        }
    }
    if operations.is_empty() {
        return Err(WireError::EmptyGroup);
    }
    resolve_container_kinds(&mut operations);
    derive_container_owners(&mut operations);
    Ok(Group {
        id: group_id,
        actor_id: hex(&group[..ACTOR_BYTES]),
        counter: u64_be(&group[ACTOR_BYTES..]).to_string(),
        // An image places its groups at the heights it gives them, so a kept group's context is
        // never resolved.
        context_root: [0; 32],
        lineage,
        witness: crate::witness::Witness::default(),
        operations,
    })
}

/// `actor:counter:ordinal/offset` for a scalar's 28 bytes, as the wire spells it everywhere.
pub(crate) fn scalar_name(bytes: &[u8; SCALAR_ID_BYTES]) -> Result<String, WireError> {
    nonzero_actor(bytes)?;
    Ok(scalar_text(bytes))
}

/// `actor:counter:ordinal` for an operation's 26 bytes.
pub(crate) fn operation_name(bytes: &[u8; OPERATION_ID_BYTES]) -> Result<String, WireError> {
    nonzero_actor(bytes)?;
    Ok(operation_text(bytes))
}
