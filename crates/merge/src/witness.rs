//! How a frame's receiver rebuilds the causal context its prelude's root commits to.
//!
//! The context is committed, not carried: the root binds the set, and the witness is the cheapest
//! description of it relative to something every receiver able to judge the group already holds.
//! A witness is never part of a group's identity, so any hop may describe the same context
//! another way and the group stays the same group.
//!
//! `kind 0x00 empty`: the context is the changes alone. `kind 0x01 group`: it is the named group's
//! own context with that group added, then the changes. A change names an actor and the counter
//! the context holds it through; its height is the receiver's own placement of that group, which
//! the root checks.

use crate::bytes;
use crate::checkpoint::ActorClockLeaf;
use crate::WireError;

/// At most this many changes in one witness: a context larger than its base by more than this is
/// carried against a nearer base. Admitting a change reads its group's row, and filing the
/// context writes about one branch per change, so the bound keeps a witness inside one Convex
/// transaction's 4,096 index ranges.
pub const MAX_CHANGES: usize = 1024;
const ACTOR_BYTES: usize = 16;
const GROUP_BYTES: usize = 24;

/// What a witness's changes are applied to.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Base {
    /// Nothing: the changes are the whole context.
    #[default]
    Empty,
    /// The context of this group (`actor ‖ counter`), with the group itself added.
    Group([u8; GROUP_BYTES]),
}

/// One actor the context holds through `counter`, past what its base holds.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, PartialOrd, Ord)]
pub struct Change {
    pub actor: [u8; ACTOR_BYTES],
    pub counter: u64,
}

impl Change {
    #[must_use]
    pub const fn of(leaf: &ActorClockLeaf) -> Self {
        Self {
            actor: leaf.actor,
            counter: leaf.through_counter,
        }
    }
}

/// A context described relative to a base: what the frame carries after its operations.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Witness {
    pub base: Base,
    /// Ascending by actor, one per actor.
    pub changes: Vec<Change>,
}

/// Why witness bytes are not a witness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WitnessError {
    Truncated,
    NonCanonical,
    LimitExceeded,
    ZeroActor,
}

impl Witness {
    /// The empty context.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            base: Base::Empty,
            changes: Vec::new(),
        }
    }

    /// `leaves` as a self-contained witness: the empty base and every leaf a change.
    #[must_use]
    pub fn full(leaves: &[ActorClockLeaf]) -> Self {
        let mut changes: Vec<Change> = leaves.iter().map(Change::of).collect();
        changes.sort();
        Self {
            base: Base::Empty,
            changes,
        }
    }

    /// The base group, as `actor:counter`.
    #[must_use]
    pub fn base_group(&self) -> Option<([u8; ACTOR_BYTES], u64)> {
        match self.base {
            Base::Empty => None,
            Base::Group(id) => Some(split(&id)),
        }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        match self.base {
            Base::Empty => out.push(0x00),
            Base::Group(id) => {
                out.push(0x01);
                out.extend_from_slice(&id);
            }
        }
        bytes::write_varint(self.changes.len() as u64, out);
        for change in &self.changes {
            out.extend_from_slice(&change.actor);
            bytes::write_varint(change.counter, out);
        }
    }

    /// The witness `bytes` are, which must end exactly where the bytes do.
    pub fn decode(input: &[u8]) -> Result<Self, WireError> {
        let mut reader = bytes::Reader::new(input);
        let base = match reader.byte().ok_or(WireError::Truncated)? {
            0x00 => Base::Empty,
            0x01 => {
                let id: [u8; GROUP_BYTES] = reader
                    .take(GROUP_BYTES)
                    .ok_or(WireError::Truncated)?
                    .try_into()
                    .map_err(|_| WireError::Truncated)?;
                if id[..ACTOR_BYTES].iter().all(|byte| *byte == 0) {
                    return Err(WireError::ZeroActor);
                }
                Base::Group(id)
            }
            _ => return Err(WireError::UnknownTag),
        };
        let count = usize::try_from(reader.vu32().map_err(varint)?)
            .map_err(|_| WireError::LimitExceeded)?;
        if count > MAX_CHANGES {
            return Err(WireError::LimitExceeded);
        }
        let mut changes: Vec<Change> = Vec::with_capacity(count.min(input.len() / 17));
        for _ in 0..count {
            let actor: [u8; ACTOR_BYTES] = reader
                .take(ACTOR_BYTES)
                .ok_or(WireError::Truncated)?
                .try_into()
                .map_err(|_| WireError::Truncated)?;
            if actor.iter().all(|byte| *byte == 0) {
                return Err(WireError::ZeroActor);
            }
            if changes.last().is_some_and(|last| last.actor >= actor) {
                return Err(WireError::NonCanonical);
            }
            let counter = reader.vu64().map_err(varint)?;
            changes.push(Change { actor, counter });
        }
        if !reader.rest().is_empty() {
            return Err(WireError::TrailingBytes);
        }
        Ok(Self { base, changes })
    }
}

fn varint(error: bytes::VarintError) -> WireError {
    match error {
        bytes::VarintError::Truncated => WireError::Truncated,
        bytes::VarintError::NonCanonical => WireError::NonCanonical,
        bytes::VarintError::Overflow => WireError::LimitExceeded,
    }
}

/// `actor ‖ counter` as its parts.
#[must_use]
pub fn split(id: &[u8; GROUP_BYTES]) -> ([u8; ACTOR_BYTES], u64) {
    let mut actor = [0u8; ACTOR_BYTES];
    actor.copy_from_slice(&id[..ACTOR_BYTES]);
    let mut counter = [0u8; 8];
    counter.copy_from_slice(&id[ACTOR_BYTES..]);
    (actor, u64::from_be_bytes(counter))
}
