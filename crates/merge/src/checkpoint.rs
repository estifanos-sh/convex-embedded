//! A checkpoint: the frames a settled prefix folds to, its lineage and causal scope, and the
//! actor-clock root the fixtures and the storage crate both derive.

use std::fmt;

use value::{Domain, Hasher};

use crate::identity::{
    derive_identity_key, derive_provisional_field_lineage, derive_unauthenticated_identity_key,
    IdentityKey,
};

/// A closed checkpoint failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckpointError(&'static str);

impl fmt::Display for CheckpointError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl std::error::Error for CheckpointError {}

/// Every group a field holds, as the length-delimited frames a fold publishes and a hydration
/// reads back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Checkpoint<'a> {
    frames: Vec<&'a [u8]>,
}

impl<'a> Checkpoint<'a> {
    #[must_use]
    pub const fn new(frames: Vec<&'a [u8]>) -> Self {
        Self { frames }
    }

    /// The frames one self-describing byte string delimits; the frames themselves are not read.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, CheckpointError> {
        let mut frames = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let end = at
                .checked_add(4)
                .ok_or(CheckpointError("checkpoint frame length is truncated"))?;
            let header = bytes
                .get(at..end)
                .ok_or(CheckpointError("checkpoint frame length is truncated"))?;
            let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
            let frame_end = usize::try_from(length)
                .ok()
                .and_then(|length| end.checked_add(length))
                .ok_or(CheckpointError("checkpoint frame length overflows"))?;
            frames.push(
                bytes
                    .get(end..frame_end)
                    .ok_or(CheckpointError("checkpoint frame runs past its end"))?,
            );
            at = frame_end;
        }
        Ok(Self { frames })
    }

    #[must_use]
    pub fn frames(&self) -> &[&'a [u8]] {
        &self.frames
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.frames.iter().map(|frame| frame.len() + 4).sum());
        for frame in &self.frames {
            framed(&mut out, frame);
        }
        out
    }
}

/// A frame's length prefix is the u32 a decode reads back; a frame can only be that long.
fn framed(out: &mut Vec<u8>, frame: &[u8]) {
    out.extend_from_slice(&u32::try_from(frame.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(frame);
}

/// One collaborative field's durable lineage identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FieldLineage {
    /// A final-addressed lineage: the hosted row the field lives on.
    Final {
        /// The application table name.
        table: String,
        /// The hosted row id as the deployment spells it.
        hosted_row_id: String,
        /// The field name on that row.
        field: String,
    },
    /// A provisional lineage: the retained raw `pf1` digest.
    Provisional {
        /// The 32-byte provisional-lineage digest.
        digest: [u8; 32],
    },
}

impl FieldLineage {
    /// Derives provisional lineage from the authenticated insert provenance registered by the
    /// identity protocol.
    pub fn from_insert_provenance(
        identity_key: &[u8; 32],
        mutation_id: &str,
        insert_ordinal: u32,
        table: &str,
        field: &str,
    ) -> Result<Self, CheckpointError> {
        let lineage = derive_provisional_field_lineage(
            &IdentityKey::from_bytes(*identity_key),
            mutation_id,
            u64::from(insert_ordinal),
            table,
            field,
        )
        .map_err(|_| CheckpointError("invalid merge insert provenance"))?;
        Ok(Self::Provisional { digest: lineage })
    }

    /// Derives the registered 32-byte `FieldLineageKey`, which is also the `StateScope`.
    #[must_use]
    pub fn key(&self) -> [u8; 32] {
        let mut body = Vec::new();
        let kind: u8 = match self {
            Self::Final {
                table,
                hosted_row_id,
                field,
            } => {
                for part in [table, hosted_row_id, field] {
                    body.extend_from_slice(
                        &u32::try_from(part.len())
                            .expect("bounded part")
                            .to_be_bytes(),
                    );
                    body.extend_from_slice(part.as_bytes());
                }
                0
            }
            Self::Provisional { digest } => {
                body.extend_from_slice(digest);
                1
            }
        };
        let mut hasher = Hasher::new(Domain::FIELD_LINEAGE_KEY);
        hasher.fixed(&[kind]).bytes(&body);
        hasher.finish()
    }
}

/// Derives the canonical authenticated identity bytes from its token identifier.
pub fn authenticated_identity_key(token_identifier: &str) -> Result<[u8; 32], CheckpointError> {
    derive_identity_key(token_identifier)
        .map(|key| *key.as_bytes())
        .map_err(|_| CheckpointError("invalid authenticated identity"))
}

/// Returns the canonical identity bytes for an unauthenticated writer.
#[must_use]
pub fn unauthenticated_identity_key() -> [u8; 32] {
    *derive_unauthenticated_identity_key().as_bytes()
}

/// The causal scope: one field lineage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CausalScope {
    /// The 32-byte `FieldLineageKey`.
    pub lineage_key: [u8; 32],
}

impl CausalScope {
    /// The scope of `lineage`.
    #[must_use]
    pub fn new(lineage: &FieldLineage) -> Self {
        Self {
            lineage_key: lineage.key(),
        }
    }

    /// The canonical 32-byte encoding: the `FieldLineageKey`.
    #[must_use]
    pub fn encode(&self) -> [u8; 32] {
        self.lineage_key
    }
}

/// One actor's clock leaf: greatest applied counter and terminal causal height.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ActorClockLeaf {
    /// The 128-bit actor id.
    pub actor: [u8; 16],
    /// The greatest applied counter for that actor.
    pub through_counter: u64,
    /// The terminal causal height of that counter's group.
    pub terminal_height: u64,
}

/// A derived actor-clock trie root and its maximum height.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClockRoot {
    /// The path-compressed actor trie's hash.
    pub hash: [u8; 32],
    /// The derived maximum terminal height across all leaves.
    pub maximum_height: u64,
}

pub(crate) fn actor_bit(actor: &[u8; 16], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

/// The root of a clock with no leaves.
pub(crate) fn empty_clock() -> [u8; 32] {
    let mut hasher = Hasher::new(Domain::CLOCK);
    hasher.fixed(&[0x12]);
    hasher.finish()
}

/// One leaf's hash. It is the hash of any subtree holding that leaf alone, at whatever depth: the
/// trie is path-compressed, so a branch exists only at a bit where both sides hold leaves, and the
/// leaf's full actor bytes bind the prefix a compressed path skips.
pub(crate) fn leaf_hash(leaf: &ActorClockLeaf) -> [u8; 32] {
    let mut hasher = Hasher::new(Domain::CLOCK);
    hasher
        .fixed(&[0x10])
        .fixed(&leaf.actor)
        .fixed(&leaf.through_counter.to_be_bytes())
        .fixed(&leaf.terminal_height.to_be_bytes());
    hasher.finish()
}

/// A branch at actor bit `depth` over two nonempty subtrees.
pub(crate) fn branch_hash(
    depth: usize,
    left: &[u8; 32],
    right: &[u8; 32],
    maximum: u64,
) -> [u8; 32] {
    let mut hasher = Hasher::new(Domain::CLOCK);
    hasher
        .fixed(&[0x11, u8::try_from(depth).unwrap_or(u8::MAX)])
        .fixed(left)
        .fixed(right)
        .fixed(&maximum.to_be_bytes());
    hasher.finish()
}

/// The scope-bound context digest over one clock root.
#[must_use]
pub fn context_digest(scope: &CausalScope, clock: &ClockRoot) -> [u8; 32] {
    let mut hasher = Hasher::new(Domain::CONTEXT);
    hasher
        .fixed(&scope.encode())
        .fixed(&clock.hash)
        .fixed(&clock.maximum_height.to_be_bytes());
    hasher.finish()
}
