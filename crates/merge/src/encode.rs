//! Authoring canonical group bytes.
//!
//! A transcription of the decoder's grammar rather than a second reading of the specification.
//! Anything the two could disagree about is a place where a group this engine authored would decode
//! as something else on the peer it was written for, so they are kept adjacent and round-tripped.

use crate::protocol::{CanonicalValue, MarkBoundaryAffinity, TextMarkAffinity};

const OPERATION_ID_BYTES: usize = crate::OPERATION_BYTES;
/// The largest scalar offset one insertion may hold, so an insertion holds at most one more.
const MAX_INSERTED_SCALARS_MINUS_ONE: u16 = u16::MAX;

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
        after: Option<[u8; 28]>,
        text: String,
    },
    TextRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        scalars: Vec<[u8; 28]>,
    },
    TextMarkAssign {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        scalars: Vec<[u8; 28]>,
        key: String,
        value: CanonicalValue,
        affinity: TextMarkAffinity,
    },
    TextMarkRetract {
        container: Option<[u8; OPERATION_ID_BYTES]>,
        scalars: Vec<[u8; 28]>,
        key: String,
        affinity: TextMarkAffinity,
    },
}

/// Why an authored group cannot be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    /// A group with an identity and nothing to say would spend a counter to record that.
    EmptyGroup,
    /// More operations than one group's `u8` ordinal can name.
    TooManyOperations,
    /// A witness changes more actors past its base than one frame carries.
    TooManyChanges,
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
fn scalar_ids(scalars: &[[u8; 28]], out: &mut Vec<u8>) -> Result<(), EncodeError> {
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
        let (operation, offset) = scalar.split_at(OPERATION_ID_BYTES);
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

/// `actor:counter:ordinal` back to its twenty-six bytes.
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
    let ordinal: u16 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    out[24..].copy_from_slice(&ordinal.to_be_bytes());
    out
}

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
            optional(after.as_ref().map(<[u8; 28]>::as_slice), out);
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
    /// How a receiver rebuilds the clock the root digests.
    pub witness: crate::witness::Witness,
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
    let mut body = Vec::new();
    for operation in operations {
        encode_operation(operation, &mut body)?;
    }

    if header.witness.changes.len() > crate::witness::MAX_CHANGES {
        return Err(EncodeError::TooManyChanges);
    }
    let mut witness = Vec::new();
    header.witness.encode(&mut witness);
    let leaves = witness.len();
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
    frame.extend_from_slice(&witness);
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
