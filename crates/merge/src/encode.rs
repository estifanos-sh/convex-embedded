//! Authoring canonical group bytes.
//!
//! A transcription of the decoder's grammar rather than a second reading of the specification.
//! Anything the two could disagree about is a place where a group this engine authored would decode
//! as something else on the peer it was written for, so they are kept adjacent and round-tripped.

use crate::protocol::{CanonicalValue, MarkBoundaryAffinity, TextMarkAffinity};
use crate::token::{PositionAffinity, PositionAnchor};

const OPERATION_ID_BYTES: usize = 25;
const SCALAR_ID_BYTES: usize = 27;
const GROUP_ID_BYTES: usize = 24;
/// The largest scalar offset one insertion may hold, so an insertion holds at most one more.
const MAX_INSERTED_SCALARS_MINUS_ONE: u16 = 32_767;

/// One operation, in the order the wire writes it.
///
/// Deliberately narrower than the decoder's model: an author names a container and a payload, while
/// a decoded operation also carries the identity the frame assigned it. Letting a caller choose that
/// identity would let two operations claim one ordinal.
#[derive(Clone, Debug)]
pub enum AuthoredOperation {
    ContainerCreate {
        kind: u8,
    },
    CellAssign {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        value: CanonicalValue,
    },
    CountAdd {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        delta: String,
    },
    SetAdd {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        value: CanonicalValue,
    },
    SetRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        value: CanonicalValue,
    },
    MapAssign {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        key: String,
        value: CanonicalValue,
    },
    MapRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        key: String,
    },
    SequenceInsert {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        after: Option<[u8; OPERATION_ID_BYTES]>,
        value: CanonicalValue,
    },
    SequenceMove {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        element: [u8; OPERATION_ID_BYTES],
        after: Option<[u8; OPERATION_ID_BYTES]>,
    },
    SequenceRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        element: [u8; OPERATION_ID_BYTES],
    },
    TreeInsert {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        parent: Option<[u8; OPERATION_ID_BYTES]>,
        after: Option<[u8; OPERATION_ID_BYTES]>,
        value: CanonicalValue,
    },
    TreeMove {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        node: [u8; OPERATION_ID_BYTES],
        parent: Option<[u8; OPERATION_ID_BYTES]>,
        after: Option<[u8; OPERATION_ID_BYTES]>,
    },
    TreeRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        node: [u8; OPERATION_ID_BYTES],
    },
    TextInsert {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        after: Option<[u8; 27]>,
        text: String,
    },
    TextRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        scalars: Vec<[u8; 27]>,
    },
    TextMarkAssign {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        scalars: Vec<[u8; 27]>,
        key: String,
        value: CanonicalValue,
        affinity: TextMarkAffinity,
    },
    TextMarkRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        scalars: Vec<[u8; 27]>,
        key: String,
        affinity: TextMarkAffinity,
    },
    GroupVisibilityAssign {
        group: [u8; GROUP_ID_BYTES],
        visible: bool,
    },
    /// Admission refuses the group unless the selected slot still holds exactly the contribution
    /// the author observed, or still holds none. It changes no state, so it trails every
    /// contribution: the ordinals a plan already handed out never shift.
    Require {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        selector: Selector,
        holds: Holds,
    },
}

/// The slot of a container a requirement observed.
#[derive(Clone, Debug, PartialEq)]
pub enum Selector {
    Cell,
    Key(String),
    /// One member of a set, by the canonical value its adds carry.
    Member(CanonicalValue),
    /// A tree node, held by the placement that currently positions it.
    Node([u8; OPERATION_ID_BYTES]),
    /// A sequence element, held by the placement that currently positions it.
    Element([u8; OPERATION_ID_BYTES]),
    /// The elements of a sequence between two stable gaps anchored on placements.
    SequenceRange {
        from: Boundary,
        to: Boundary,
    },
    /// The scalars of a text between two stable gaps anchored on scalars.
    TextRange {
        from: Boundary,
        to: Boundary,
    },
}

/// One end of a range: a gap beside an anchor, sticking to the member on its `affinity` side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub affinity: PositionAffinity,
    pub anchor: PositionAnchor,
}

/// What must still be true of the observed slot at admission, with the evidence it compares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holds {
    /// The same contribution, by identity, or none: a value retracted and assigned again does
    /// not hold.
    Operation(Option<[u8; OPERATION_ID_BYTES]>),
    /// Exactly these placements, in order, between a sequence range's gaps.
    Placements(Vec<[u8; OPERATION_ID_BYTES]>),
    /// Exactly these scalars, in order, between a text range's gaps.
    Scalars(Vec<[u8; SCALAR_ID_BYTES]>),
}

/// A range is observed like a page: the same item bound.
pub const MAX_RANGE_MEMBERS: usize = 64;

impl AuthoredOperation {
    const fn requirement(&self) -> bool {
        matches!(self, Self::Require { .. })
    }
}

/// Why an authored group cannot be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// A group with an identity and nothing to say would spend a counter to record that.
    EmptyGroup,
    /// More operations than one group's `u8` ordinal can name.
    TooManyOperations,
    /// A text insert with no scalars places nothing and names nothing; it is not a smaller edit.
    EmptyText,
    /// A retraction naming no scalar, or naming one twice.
    NonCanonicalScalars,
    /// An insert, retraction or mark covering more scalars than one insert may write.
    TooManyScalars,
    InvalidReference,
    /// A container this group created and published other than exactly once.
    InvalidOwnership,
    /// A container this group created that owns itself through the containers it publishes.
    OwnershipCycle,
    ScalarOffsetOverflow,
    /// A requirement before a contribution, two requirements on one slot, or evidence that does
    /// not fit its selector.
    NonCanonicalRequirements,
    /// Evidence the group itself contributes: admission judges a requirement before the group
    /// lands, so it never holds, and authoring refuses it with admission's `requirementNotHeld`.
    RequirementNotHeld,
    /// A move of a node under itself or under a descendant its author can see.
    TreeCycle,
}

fn vu32(value: u32, out: &mut Vec<u8>) {
    crate::bytes::write_varint(u64::from(value), out);
}

fn framed(bytes: &[u8], out: &mut Vec<u8>) {
    vu32(u32::try_from(bytes.len()).expect("framed length"), out);
    out.extend_from_slice(bytes);
}

/// A bare signed magnitude. Zero has one spelling — no sign, no magnitude — so a signed zero cannot
/// exist to be compared unequal with a plain one.
fn bigint_body(decimal: &str, out: &mut Vec<u8>) {
    let value: num_bigint::BigInt = decimal
        .parse()
        .unwrap_or_else(|_| num_bigint::BigInt::from(0));
    if value == num_bigint::BigInt::from(0) {
        out.push(0x00);
        return;
    }
    let negative = value < num_bigint::BigInt::from(0);
    let magnitude = if negative { -value } else { value };
    let bytes = magnitude.to_bytes_be().1;
    out.push(if negative { 0x80 } else { 0x00 } | u8::try_from(bytes.len()).expect("magnitude"));
    out.extend_from_slice(&bytes);
}

fn address(container: Option<&[u8; OPERATION_ID_BYTES]>, out: &mut Vec<u8>) {
    match container {
        None => out.push(0x00),
        Some(id) => {
            out.push(0x01);
            out.extend_from_slice(id);
        }
    }
}

fn optional(present: Option<&[u8]>, out: &mut Vec<u8>) {
    match present {
        None => out.push(0x00),
        Some(bytes) => {
            out.push(0x01);
            out.extend_from_slice(bytes);
        }
    }
}

/// Sorted scalars spelled as maximal runs, `operation || offset || count`, so a contiguous
/// selection costs one run rather than one identity per scalar.
fn scalar_ids(scalars: &[[u8; 27]], out: &mut Vec<u8>) -> Result<(), EncodeError> {
    if scalars.is_empty() {
        return Err(EncodeError::NonCanonicalScalars);
    }
    let mut sorted = scalars.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != scalars.len() {
        return Err(EncodeError::NonCanonicalScalars);
    }
    let mut runs: Vec<(&[u8], u16, u32)> = Vec::new();
    for scalar in &sorted {
        let (operation, offset) = scalar.split_at(25);
        let offset = u16::from_be_bytes([offset[0], offset[1]]);
        match runs.last_mut() {
            Some((prior, start, count))
                if *prior == operation && u32::from(*start) + *count == u32::from(offset) =>
            {
                *count += 1;
            }
            _ => runs.push((operation, offset, 1)),
        }
    }
    vu32(u32::try_from(runs.len()).expect("run count"), out);
    for (operation, offset, count) in runs {
        out.extend_from_slice(operation);
        out.extend_from_slice(&offset.to_be_bytes());
        vu32(count, out);
    }
    Ok(())
}

fn affinity_bits(affinity: TextMarkAffinity) -> u8 {
    let start = matches!(affinity.start, MarkBoundaryAffinity::Expand);
    let end = matches!(affinity.end, MarkBoundaryAffinity::Expand);
    (u8::from(start) << 1) | u8::from(end)
}

fn encode_value(value: &CanonicalValue, out: &mut Vec<u8>) {
    match value {
        CanonicalValue::Null => out.push(0x00),
        CanonicalValue::Boolean { value } => out.push(if *value { 0x02 } else { 0x01 }),
        CanonicalValue::String { value } => {
            out.push(0x03);
            framed(value.as_bytes(), out);
        }
        CanonicalValue::Integer { value } => {
            out.push(0x04);
            bigint_body(value, out);
        }
        CanonicalValue::Float { bits } => {
            out.push(0x05);
            let raw = (0..bits.len())
                .step_by(2)
                .filter_map(|at| u8::from_str_radix(bits.get(at..at + 2)?, 16).ok())
                .collect::<Vec<_>>();
            out.extend_from_slice(&raw);
        }
        CanonicalValue::Bytes { base64 } => {
            use base64::Engine as _;
            out.push(0x06);
            let raw = base64::engine::general_purpose::STANDARD
                .decode(base64)
                .unwrap_or_default();
            framed(&raw, out);
        }
        CanonicalValue::Container { container_id, .. } => {
            out.push(0x07);
            out.extend_from_slice(&identity_bytes(container_id));
        }
        CanonicalValue::Array { items } => {
            out.push(0x08);
            vu32(u32::try_from(items.len()).expect("array count"), out);
            for item in items {
                encode_value(item, out);
            }
        }
        CanonicalValue::Object { entries } => {
            out.push(0x09);
            vu32(u32::try_from(entries.len()).expect("entry count"), out);
            for entry in entries {
                framed(entry.key.as_bytes(), out);
                encode_value(&entry.value, out);
            }
        }
    }
}

/// `actor:counter:ordinal` back to its twenty-five bytes.
fn identity_bytes(text: &str) -> [u8; OPERATION_ID_BYTES] {
    let mut out = [0u8; OPERATION_ID_BYTES];
    let mut parts = text.split(':');
    if let Some(actor) = parts.next() {
        for (at, byte) in out.iter_mut().enumerate().take(16) {
            let start = at * 2;
            *byte = actor
                .get(start..start + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .unwrap_or(0);
        }
    }
    let counter: u64 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    out[16..24].copy_from_slice(&counter.to_be_bytes());
    out[24] = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    out
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm per operation kind; the match is the wire encoding table"
)]
fn encode_operation(operation: &AuthoredOperation, out: &mut Vec<u8>) -> Result<(), EncodeError> {
    match operation {
        AuthoredOperation::ContainerCreate { kind } => {
            out.push(0x00);
            out.push(*kind);
        }
        AuthoredOperation::CellAssign { container, value } => {
            out.push(0x01);
            address(container.as_ref(), out);
            encode_value(value, out);
        }
        AuthoredOperation::CountAdd { container, delta } => {
            out.push(0x02);
            address(container.as_ref(), out);
            bigint_body(delta, out);
        }
        AuthoredOperation::SetAdd { container, value } => {
            out.push(0x03);
            address(container.as_ref(), out);
            encode_value(value, out);
        }
        AuthoredOperation::SetRetract { container, value } => {
            out.push(0x04);
            address(container.as_ref(), out);
            encode_value(value, out);
        }
        AuthoredOperation::MapAssign {
            container,
            key,
            value,
        } => {
            out.push(0x05);
            address(container.as_ref(), out);
            framed(key.as_bytes(), out);
            encode_value(value, out);
        }
        AuthoredOperation::MapRetract { container, key } => {
            out.push(0x06);
            address(container.as_ref(), out);
            framed(key.as_bytes(), out);
        }
        AuthoredOperation::SequenceInsert { .. }
        | AuthoredOperation::SequenceMove { .. }
        | AuthoredOperation::SequenceRetract { .. }
        | AuthoredOperation::TreeInsert { .. }
        | AuthoredOperation::TreeMove { .. }
        | AuthoredOperation::TreeRetract { .. } => encode_ordered(operation, out),
        AuthoredOperation::TextInsert {
            container,
            after,
            text,
        } => {
            if text.is_empty() {
                return Err(EncodeError::EmptyText);
            }
            if text.chars().count() > usize::from(MAX_INSERTED_SCALARS_MINUS_ONE) + 1 {
                return Err(EncodeError::TooManyScalars);
            }
            out.push(0x0a);
            address(container.as_ref(), out);
            optional(after.as_ref().map(<[u8; 27]>::as_slice), out);
            framed(text.as_bytes(), out);
        }
        AuthoredOperation::TextRetract { container, scalars } => {
            out.push(0x0b);
            address(container.as_ref(), out);
            scalar_ids(scalars, out)?;
        }
        AuthoredOperation::TextMarkAssign {
            container,
            scalars,
            key,
            value,
            affinity,
        } => {
            out.push(0x0c);
            address(container.as_ref(), out);
            scalar_ids(scalars, out)?;
            framed(key.as_bytes(), out);
            encode_value(value, out);
            out.push(affinity_bits(*affinity));
        }
        AuthoredOperation::TextMarkRetract {
            container,
            scalars,
            key,
            affinity,
        } => {
            out.push(0x0d);
            address(container.as_ref(), out);
            scalar_ids(scalars, out)?;
            framed(key.as_bytes(), out);
            out.push(affinity_bits(*affinity));
        }
        AuthoredOperation::GroupVisibilityAssign { group, visible } => {
            out.push(0x11);
            out.extend_from_slice(group);
            out.push(u8::from(*visible));
        }
        AuthoredOperation::Require { .. } => encode_requirement(operation, out),
    }
    Ok(())
}

fn encode_requirement(operation: &AuthoredOperation, out: &mut Vec<u8>) {
    let AuthoredOperation::Require {
        container,
        selector,
        holds,
    } = operation
    else {
        unreachable!("encode_requirement is reached only for requirements");
    };
    out.push(0x12);
    address(container.as_ref(), out);
    match selector {
        Selector::Cell => out.push(0x00),
        Selector::Key(key) => {
            out.push(0x01);
            framed(key.as_bytes(), out);
        }
        Selector::Member(value) => {
            out.push(0x02);
            encode_value(value, out);
        }
        Selector::Node(node) => {
            out.push(0x03);
            out.extend_from_slice(node);
        }
        Selector::Element(element) => {
            out.push(0x04);
            out.extend_from_slice(element);
        }
        Selector::SequenceRange { from, to } => {
            out.push(0x05);
            boundary(*from, out);
            boundary(*to, out);
        }
        Selector::TextRange { from, to } => {
            out.push(0x06);
            boundary(*from, out);
            boundary(*to, out);
        }
    }
    match holds {
        Holds::Operation(evidence) => {
            out.push(0x00);
            optional(
                evidence.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
        }
        Holds::Placements(members) => members_body(members, out),
        Holds::Scalars(members) => members_body(members, out),
    }
}

/// `affinity || anchor`: `0x00` left or `0x01` right, then `0x00` start, `0x01` end, or `0x02`
/// and the placement or scalar the gap sits beside.
fn boundary(Boundary { affinity, anchor }: Boundary, out: &mut Vec<u8>) {
    out.push(match affinity {
        PositionAffinity::Left => 0x00,
        PositionAffinity::Right => 0x01,
    });
    match anchor {
        PositionAnchor::Start => out.push(0x00),
        PositionAnchor::End => out.push(0x01),
        PositionAnchor::Position(placement) => {
            out.push(0x02);
            out.extend_from_slice(&placement);
        }
        PositionAnchor::Scalar(scalar) => {
            out.push(0x02);
            out.extend_from_slice(&scalar);
        }
    }
}

fn members_body<const N: usize>(members: &[[u8; N]], out: &mut Vec<u8>) {
    out.push(0x01);
    vu32(u32::try_from(members.len()).expect("member count"), out);
    for member in members {
        out.extend_from_slice(member);
    }
}

/// At most a page of members, none listed twice.
fn distinct<T: Eq + std::hash::Hash>(members: &[T]) -> bool {
    members.len() <= MAX_RANGE_MEMBERS
        && members
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            == members.len()
}

/// Whether a requirement's evidence fits its selector and is the one spelling the decoder takes:
/// a point holds by operation; a range holds by at most sixty-four distinct members of its kind,
/// between canonical gaps anchored on that same kind.
fn canonical_requirement(selector: &Selector, holds: &Holds) -> bool {
    let gap = |Boundary { affinity, anchor }: &Boundary, text: bool| match anchor {
        PositionAnchor::Start => *affinity == PositionAffinity::Left,
        PositionAnchor::End => *affinity == PositionAffinity::Right,
        PositionAnchor::Position(_) => !text,
        PositionAnchor::Scalar(_) => text,
    };
    match (selector, holds) {
        (Selector::SequenceRange { from, to }, Holds::Placements(members)) => {
            gap(from, false) && gap(to, false) && distinct(members)
        }
        (Selector::TextRange { from, to }, Holds::Scalars(members)) => {
            gap(from, true) && gap(to, true) && distinct(members)
        }
        (Selector::SequenceRange { .. } | Selector::TextRange { .. }, _)
        | (_, Holds::Placements(_) | Holds::Scalars(_)) => false,
        (_, Holds::Operation(_)) => true,
    }
}

/// Requirements trail every contribution, at least one contribution precedes them, and no slot is
/// required twice: one plan has one spelling.
fn canonical_requirements(operations: &[AuthoredOperation]) -> Result<(), EncodeError> {
    let contributions = operations
        .iter()
        .take_while(|operation| !operation.requirement())
        .count();
    if contributions == 0 {
        return Err(EncodeError::EmptyGroup);
    }
    let mut slots = std::collections::HashSet::new();
    for operation in &operations[contributions..] {
        let AuthoredOperation::Require {
            container,
            selector,
            holds,
        } = operation
        else {
            return Err(EncodeError::NonCanonicalRequirements);
        };
        if !canonical_requirement(selector, holds) {
            return Err(EncodeError::NonCanonicalRequirements);
        }
        let mut slot = Vec::new();
        encode_requirement(
            &AuthoredOperation::Require {
                container: *container,
                selector: selector.clone(),
                holds: Holds::Operation(None),
            },
            &mut slot,
        );
        if !slots.insert(slot) {
            return Err(EncodeError::NonCanonicalRequirements);
        }
    }
    Ok(())
}

/// The group's header: who authored it, into which generation, against which causal context.
#[derive(Clone, Debug)]
pub struct GroupHeader {
    pub actor: [u8; 16],
    pub counter: u64,
    pub epoch: u64,
    /// The digest of the clock the author held — the empty clock's for a first group.
    pub context_root: [u8; 32],
    /// The canonical lineage key of the field the group is authored for.
    pub lineage: [u8; 32],
    /// The leaves the root digests, sorted by actor.
    pub context: Vec<crate::checkpoint::ActorClockLeaf>,
}

/// The fixed prefix every group frame opens with, in wire order. Its layout is the one place a
/// wire change moves, so fixture generators and the encoder both write it through [`Self::encode`]
/// and name its parts through [`Self::SECTIONS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prelude {
    pub declared_bytes: u32,
    pub group_id: [u8; 24],
    pub epoch: u64,
    pub context_root: [u8; 32],
    pub field_lineage: [u8; 32],
    pub operation_count: u16,
}

impl Prelude {
    pub const BYTES: usize = crate::wire::PRELUDE_BYTES;
    /// Each part's name and width, in wire order.
    pub const SECTIONS: [(&'static str, usize); 6] = [
        ("declaredBytes", 4),
        ("groupId", 24),
        ("epoch", 8),
        ("contextRoot", 32),
        ("fieldLineage", 32),
        ("operationCount", 2),
    ];

    #[must_use]
    pub fn encode(&self) -> [u8; Self::BYTES] {
        let mut out = [0_u8; Self::BYTES];
        out[..4].copy_from_slice(&self.declared_bytes.to_be_bytes());
        out[4..28].copy_from_slice(&self.group_id);
        out[28..36].copy_from_slice(&self.epoch.to_be_bytes());
        out[36..68].copy_from_slice(&self.context_root);
        out[68..100].copy_from_slice(&self.field_lineage);
        out[100..].copy_from_slice(&self.operation_count.to_be_bytes());
        out
    }

    /// The byte offset `section` starts at, or `None` for a name the layout does not have.
    #[must_use]
    pub fn offset(section: &str) -> Option<usize> {
        let mut offset = 0;
        for (name, width) in Self::SECTIONS {
            if name == section {
                return Some(offset);
            }
            offset += width;
        }
        None
    }
}

/// Write one complete group frame.
///
/// The declared length is taken from the finished bytes rather than predicted. It is the one field
/// a decoder checks against the frame it actually received, so a prediction that drifted from the
/// body would make every group this engine wrote unreadable.
pub fn encode_group(
    header: &GroupHeader,
    operations: &[AuthoredOperation],
) -> Result<Vec<u8>, EncodeError> {
    if operations.is_empty() {
        return Err(EncodeError::EmptyGroup);
    }
    if operations.len() > 256 {
        return Err(EncodeError::TooManyOperations);
    }
    canonical_requirements(operations)?;
    let mut body = Vec::new();
    for operation in operations {
        encode_operation(operation, &mut body)?;
    }

    if header.context.len() > crate::wire::MAX_CONTEXT_LEAVES {
        return Err(EncodeError::TooManyOperations);
    }
    let leaves = header.context.len() * crate::wire::LEAF_BYTES;
    let mut frame = Vec::with_capacity(crate::wire::PRELUDE_BYTES + body.len() + leaves);
    let mut group_id = [0_u8; 24];
    group_id[..16].copy_from_slice(&header.actor);
    group_id[16..].copy_from_slice(&header.counter.to_be_bytes());
    frame.extend_from_slice(
        &Prelude {
            declared_bytes: u32::try_from(crate::wire::PRELUDE_BYTES + body.len() + leaves)
                .expect("frame length"),
            group_id,
            epoch: header.epoch,
            context_root: header.context_root,
            field_lineage: header.lineage,
            operation_count: u16::try_from(operations.len()).expect("operation count"),
        }
        .encode(),
    );
    frame.extend_from_slice(&body);
    for leaf in &header.context {
        frame.extend_from_slice(&leaf.actor);
        frame.extend_from_slice(&leaf.through_counter.to_be_bytes());
        frame.extend_from_slice(&leaf.terminal_height.to_be_bytes());
    }
    Ok(frame)
}

/// The ordered containers, whose placements name an anchor and — for a tree — a parent.
///
/// An insert's element or node identity is its own operation id, which the frame already carries,
/// so only a move or a retraction names one.
fn encode_ordered(operation: &AuthoredOperation, out: &mut Vec<u8>) {
    match operation {
        AuthoredOperation::SequenceInsert {
            container,
            after,
            value,
        } => {
            out.push(0x07);
            address(container.as_ref(), out);
            optional(
                after.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
            encode_value(value, out);
        }
        AuthoredOperation::SequenceMove {
            container,
            element,
            after,
        } => {
            out.push(0x08);
            address(container.as_ref(), out);
            out.extend_from_slice(element);
            optional(
                after.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
        }
        AuthoredOperation::SequenceRetract { container, element } => {
            out.push(0x09);
            address(container.as_ref(), out);
            out.extend_from_slice(element);
        }
        AuthoredOperation::TreeInsert {
            container,
            parent,
            after,
            value,
        } => {
            out.push(0x0e);
            address(container.as_ref(), out);
            optional(
                parent.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
            optional(
                after.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
            encode_value(value, out);
        }
        AuthoredOperation::TreeMove {
            container,
            node,
            parent,
            after,
        } => {
            out.push(0x0f);
            address(container.as_ref(), out);
            out.extend_from_slice(node);
            optional(
                parent.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
            optional(
                after.as_ref().map(<[u8; OPERATION_ID_BYTES]>::as_slice),
                out,
            );
        }
        AuthoredOperation::TreeRetract { container, node } => {
            out.push(0x10);
            address(container.as_ref(), out);
            out.extend_from_slice(node);
        }
        _ => unreachable!("encode_ordered is reached only for sequence and tree operations"),
    }
}
