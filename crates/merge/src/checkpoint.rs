//! A checkpoint: the frames a settled prefix folds to, its lineage and causal scope, and the
//! actor-clock root the fixtures and the storage crate both derive.

use std::fmt;

use crate::hashing::{domain, sha256};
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

    /// The same checkpoint carried into `epoch`, encoded.
    ///
    /// A restore starts a new field generation on the history a revision kept. Every identity
    /// in that history — actors, counters, operation ordinals — is epoch-independent, so the
    /// frames travel as they are; only the epoch each prelude names and the context root it
    /// digests over that epoch change. Rewriting them is what lets a group authored at the new
    /// epoch stand on the restored groups: its leaves name the same actors at the same heights,
    /// and the deployment and every replica derive the same root for them.
    pub fn rekey(&self, epoch: u64) -> Result<Vec<u8>, CheckpointError> {
        const EPOCH_AT: usize = 28;
        const ROOT_END: usize = 68;
        let scope = CausalScope {
            lineage_key: [0u8; 32],
            epoch,
        };
        let mut out = Vec::with_capacity(self.frames.iter().map(|frame| frame.len() + 4).sum());
        for frame in &self.frames {
            let group = crate::wire::decode_group(frame)
                .map_err(|_| CheckpointError("checkpoint frame is not a canonical group"))?;
            // Carrying rewrites the root from the leaves, so a root they do not digest to would be
            // laundered into one that resolves; such a frame is refused, not carried.
            if verify_context_root(&group).is_err() {
                return Err(CheckpointError(
                    "checkpoint frame context root does not digest its leaves",
                ));
            }
            let clock = actor_clock_root(&group.context)?;
            let root = context_digest(&scope, &clock);
            let mut carried = frame.to_vec();
            carried[EPOCH_AT..ROOT_END]
                .copy_from_slice(&[&epoch.to_be_bytes()[..], &root].concat());
            framed(&mut out, &carried);
        }
        Ok(out)
    }
}

/// The half of a context's resolution a frame proves alone: the root it carries digests the leaves
/// it carries at its own epoch. Placement checks the leaves against what the field holds, which a
/// path that trusts placement skips; this needs nothing held, so every path that admits bytes it
/// did not verify itself runs it, and a forged root is `contextMismatch` wherever it arrives.
/// `Frame.rekey` in `packages/embedded/src/merge/frame.ts` is the same check.
pub fn verify_context_root(group: &crate::protocol::Group) -> Result<(), crate::Refusal> {
    let Some(root) = group.context_root else {
        return Ok(());
    };
    let scope = CausalScope {
        lineage_key: [0u8; 32],
        epoch: group
            .epoch
            .parse()
            .map_err(|_| crate::Refusal::ContextMismatch)?,
    };
    let clock = actor_clock_root(&group.context).map_err(|_| crate::Refusal::ContextMismatch)?;
    if context_digest(&scope, &clock) == root {
        Ok(())
    } else {
        Err(crate::Refusal::ContextMismatch)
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
        sha256(&[
            domain::FIELD_LINEAGE_KEY,
            &[kind],
            &u32::try_from(body.len())
                .expect("bounded body")
                .to_be_bytes(),
            &body,
        ])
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

/// The causal scope: one field lineage bound to one epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CausalScope {
    /// The 32-byte `FieldLineageKey`.
    pub lineage_key: [u8; 32],
    /// The epoch generation.
    pub epoch: u64,
}

impl CausalScope {
    /// Binds a lineage to an epoch.
    #[must_use]
    pub fn new(lineage: &FieldLineage, epoch: u64) -> Self {
        Self {
            lineage_key: lineage.key(),
            epoch,
        }
    }

    /// The canonical 40-byte encoding: `FieldLineageKey[32] || epoch:u64_be`.
    #[must_use]
    pub fn encode(&self) -> [u8; 40] {
        let mut output = [0_u8; 40];
        output[..32].copy_from_slice(&self.lineage_key);
        output[32..].copy_from_slice(&self.epoch.to_be_bytes());
        output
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
    /// The normative 128-level sparse trie hash.
    pub hash: [u8; 32],
    /// The derived maximum terminal height across all leaves.
    pub maximum_height: u64,
}

pub(crate) fn actor_bit(actor: &[u8; 16], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

/// The empty-subtree hash at one depth. There are 129 of them and each is a constant, which is
/// what makes memoizing them a derivation detail rather than a second definition: a sparse clock
/// over one or two actors is mostly empty siblings, and the engine rederives its root once per
/// applied group.
pub(crate) fn empty_subtree(depth: usize) -> [u8; 32] {
    static EMPTY: std::sync::OnceLock<[[u8; 32]; 129]> = std::sync::OnceLock::new();
    EMPTY.get_or_init(|| {
        let mut table = [[0u8; 32]; 129];
        for (at, slot) in table.iter_mut().enumerate() {
            *slot = sha256(&[&[2, u8::try_from(at).expect("depth fits")]]);
        }
        table
    })[depth]
}

/// The subtree holding one leaf alone: its leaf hash and, above it, one branch per level with an
/// empty sibling. Every level depends on the leaf and the depth and nothing else, so the chain is
/// remembered per leaf — a clock over a few actors is a few such chains joined near the top, and a
/// root over leaves already seen, which is what resolving a concurrent author's context asks
/// for, then costs the join alone. The chain is a derivation detail: it computes exactly what the
/// recursion below computes for a one-leaf slice.
pub(crate) fn single_leaf_subtree(leaf: &ActorClockLeaf, depth: usize) -> [u8; 32] {
    const REMEMBERED_CHAINS: usize = 4096;
    thread_local! {
        static CHAINS: std::cell::RefCell<std::collections::HashMap<(ActorClockLeaf, usize), [u8; 32]>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let key = (*leaf, depth);
    if let Some(hash) = CHAINS.with(|chains| chains.borrow().get(&key).copied()) {
        return hash;
    }
    let mut hash = sha256(&[
        &[0],
        &leaf.actor,
        &leaf.through_counter.to_be_bytes(),
        &leaf.terminal_height.to_be_bytes(),
    ]);
    for level in (0..128u8).rev().take(128usize.saturating_sub(depth)) {
        let at = usize::from(level);
        let empty = empty_subtree(at + 1);
        let (left, right) = if actor_bit(&leaf.actor, at) == 0 {
            (&hash, &empty)
        } else {
            (&empty, &hash)
        };
        hash = sha256(&[
            &[1, level],
            left,
            right,
            &leaf.terminal_height.to_be_bytes(),
        ]);
    }
    CHAINS.with(|chains| {
        let mut chains = chains.borrow_mut();
        if chains.len() >= REMEMBERED_CHAINS {
            chains.clear();
        }
        chains.insert(key, hash);
    });
    hash
}

fn clock_trie_hash(leaves: &[ActorClockLeaf], depth: usize) -> ([u8; 32], u64) {
    if leaves.is_empty() {
        return (empty_subtree(depth), 0);
    }
    if let [leaf] = leaves {
        return (single_leaf_subtree(leaf, depth), leaf.terminal_height);
    }
    if depth == 128 {
        let leaf = &leaves[0];
        return (
            sha256(&[
                &[0],
                &leaf.actor,
                &leaf.through_counter.to_be_bytes(),
                &leaf.terminal_height.to_be_bytes(),
            ]),
            leaf.terminal_height,
        );
    }
    let split = leaves.partition_point(|leaf| actor_bit(&leaf.actor, depth) == 0);
    let (left, left_height) = clock_trie_hash(&leaves[..split], depth + 1);
    let (right, right_height) = clock_trie_hash(&leaves[split..], depth + 1);
    let maximum = left_height.max(right_height);
    (
        sha256(&[
            &[1, u8::try_from(depth).expect("branch depth fits")],
            &left,
            &right,
            &maximum.to_be_bytes(),
        ]),
        maximum,
    )
}

/// Derives the canonical sparse actor-clock root over one set of leaves.
///
/// Insertion order does not matter: leaves are sorted by actor bytes before hashing, so the same
/// clock produces the same root however its leaves were gathered. A duplicated actor is an error.
pub fn actor_clock_root(leaves: &[ActorClockLeaf]) -> Result<ClockRoot, CheckpointError> {
    let mut sorted = leaves.to_vec();
    sorted.sort_by_key(|leaf| leaf.actor);
    if sorted.windows(2).any(|pair| pair[0].actor == pair[1].actor) {
        return Err(CheckpointError("context actor key is duplicated"));
    }
    let (hash, maximum_height) = clock_trie_hash(&sorted, 0);
    Ok(ClockRoot {
        hash,
        maximum_height,
    })
}

/// The scope-bound context digest over one clock root.
#[must_use]
pub fn context_digest(scope: &CausalScope, clock: &ClockRoot) -> [u8; 32] {
    sha256(&[
        &[3],
        domain::CONTEXT,
        &scope.encode(),
        &clock.hash,
        &clock.maximum_height.to_be_bytes(),
    ])
}
