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

use crate::bytes::Cursor;
use crate::checkpoint::ActorClockLeaf;
use crate::WireError;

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

impl Witness {
    /// The empty context.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            base: Base::Empty,
            changes: Vec::new(),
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
        value::Writer::varint(out, self.changes.len() as u64);
        for change in &self.changes {
            out.extend_from_slice(&change.actor);
            value::Writer::varint(out, change.counter);
        }
    }

    /// The witness `bytes` are, which must end exactly where the bytes do.
    pub fn decode(input: &[u8]) -> Result<Self, WireError> {
        let mut reader = Cursor::new(input);
        let base = match reader.byte()? {
            0x00 => Base::Empty,
            0x01 => {
                let id: [u8; GROUP_BYTES] = reader.array()?;
                if id[..ACTOR_BYTES].iter().all(|byte| *byte == 0) {
                    return Err(WireError::ZeroActor);
                }
                Base::Group(id)
            }
            _ => return Err(WireError::UnknownTag),
        };
        let count = reader.count()?;
        if count > value::Limits::WITNESS_CHANGES {
            return Err(WireError::LimitExceeded);
        }
        let mut changes: Vec<Change> = Vec::with_capacity(count.min(input.len() / 17));
        for _ in 0..count {
            let actor: [u8; ACTOR_BYTES] = reader.array()?;
            if actor.iter().all(|byte| *byte == 0) {
                return Err(WireError::ZeroActor);
            }
            if changes.last().is_some_and(|last| last.actor >= actor) {
                return Err(WireError::NonCanonical);
            }
            let counter = reader.u64()?;
            changes.push(Change { actor, counter });
        }
        reader.finish()?;
        Ok(Self { base, changes })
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
