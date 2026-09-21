//! The public checkpoint API: fold a settled, causally closed prefix into a `FullFoldBase`.
//!
//! `evaluate` stays a pure function. A checkpoint therefore lives at the group level: a settled
//! prefix is replaced by a smaller equivalent representation whose registered roots commit to it,
//! and a read remains
//! `evaluate(checkpoint + tail)`. The merge-state roots (`stateRoot`, `pageDirectoryRoot`,
//! `orderDirectoryRoot`) are caller-supplied opaque [`NodeRef`] values here — the fold hashes
//! them into the semantic root and never inspects them, exactly as the registered semantic
//! preimage does. Producing them is the page/order builders' job, at fold cadence.
//!
//! Everything byte-producing in this module is the same derivation the language-neutral
//! conformance fixtures execute; the fixture tests call into this module rather than compiling
//! a second copy that could drift.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use sha2::{Digest, Sha256};

use crate::bytes::hex;
use crate::hashing::{domain, node_content_hash, sha256};
use crate::identity::{
    derive_identity_key, derive_provisional_field_lineage, derive_unauthenticated_identity_key,
    IdentityKey,
};

/// Codec-one hot-page target; a settlement page over it splits on the next route bit.
const PAGE_TARGET_BYTES: usize = 16_384;
/// Codec-one hot-page hard maximum; only a single oversized record may exceed the target.
const PAGE_MAXIMUM_BYTES: usize = 32_768;
/// A settlement route has 256 bits, so partitioning stops splitting at this depth.
const ROUTE_BITS: usize = 256;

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
            let root = context_digest(&scope, &actor_clock_root(&group.context)?);
            let mut carried = frame.to_vec();
            carried[EPOCH_AT..ROOT_END]
                .copy_from_slice(&[&epoch.to_be_bytes()[..], &root].concat());
            framed(&mut out, &carried);
        }
        Ok(out)
    }
}

/// A frame's length prefix is the u32 a decode reads back; a frame can only be that long.
fn framed(out: &mut Vec<u8>, frame: &[u8]) {
    out.extend_from_slice(&u32::try_from(frame.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(frame);
}

fn vu32(value: usize) -> Vec<u8> {
    crate::bytes::varint(value as u64)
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

    /// The epoch-free `StateScope` this causal scope narrows.
    #[must_use]
    pub const fn state_scope(&self) -> [u8; 32] {
        self.lineage_key
    }
}

/// The closed node-family registry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum NodeFamily {
    /// Actor-clock Patricia nodes.
    Clock = 0,
    /// The merge-state root wrapper.
    State = 1,
    /// Page/order directory nodes.
    Directory = 2,
    /// Settlement facts and their root wrapper.
    Settlement = 3,
    /// Visibility facts.
    Visibility = 4,
    /// Normalized capsules.
    Capsule = 5,
    /// Container facts.
    Container = 6,
    /// Register candidates.
    Register = 7,
    /// Count history and aggregates.
    Count = 8,
    /// Set facts.
    Set = 9,
    /// Map facts.
    Map = 10,
    /// Sequence facts.
    Sequence = 11,
    /// Text facts.
    Text = 12,
    /// Tree facts.
    Tree = 13,
    /// Cold content-addressed value nodes.
    Value = 14,
}

impl NodeFamily {
    /// The registered one-byte family tag.
    #[must_use]
    pub const fn tag(self) -> u8 {
        self as u8
    }

    /// Decodes a registered family tag.
    pub const fn decode(tag: u8) -> Result<Self, CheckpointError> {
        Ok(match tag {
            0 => Self::Clock,
            1 => Self::State,
            2 => Self::Directory,
            3 => Self::Settlement,
            4 => Self::Visibility,
            5 => Self::Capsule,
            6 => Self::Container,
            7 => Self::Register,
            8 => Self::Count,
            9 => Self::Set,
            10 => Self::Map,
            11 => Self::Sequence,
            12 => Self::Text,
            13 => Self::Tree,
            14 => Self::Value,
            _ => return Err(CheckpointError("node family tag is not registered")),
        })
    }
}

/// A semantic content-addressed node reference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NodeRef {
    /// The registered node family.
    pub family: NodeFamily,
    /// The exact canonical byte length of the referenced node.
    pub canonical_length: u32,
    /// The registered node-content hash.
    pub root_hash: [u8; 32],
}

/// The fixed width of one canonically encoded [`NodeRef`].
pub const ENCODED_NODE_REF_BYTES: usize = 37;

impl NodeRef {
    /// References canonical node bytes under the registered node-content domain.
    #[must_use]
    pub fn for_content(family: NodeFamily, bytes: &[u8]) -> Self {
        Self {
            family,
            canonical_length: u32::try_from(bytes.len()).expect("bounded canonical node"),
            root_hash: node_content_hash(family.tag(), bytes),
        }
    }

    /// The canonical 37-byte encoding.
    #[must_use]
    pub fn encode(&self) -> [u8; ENCODED_NODE_REF_BYTES] {
        let mut output = [0_u8; ENCODED_NODE_REF_BYTES];
        output[0] = self.family.tag();
        output[1..5].copy_from_slice(&self.canonical_length.to_be_bytes());
        output[5..].copy_from_slice(&self.root_hash);
        output
    }

    fn decode(bytes: &[u8]) -> Result<Self, CheckpointError> {
        if bytes.len() != ENCODED_NODE_REF_BYTES {
            return Err(CheckpointError("node reference must be exactly 37 bytes"));
        }
        Ok(Self {
            family: NodeFamily::decode(bytes[0])?,
            canonical_length: u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]),
            root_hash: bytes[5..].try_into().expect("checked length"),
        })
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

fn actor_bit(actor: &[u8; 16], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

/// The empty-subtree hash at one depth. There are 129 of them and each is a constant, which is
/// what makes memoizing them a derivation detail rather than a second definition: a sparse clock
/// over one or two actors is mostly empty siblings, and the engine rederives its root once per
/// applied group.
fn empty_subtree(depth: usize) -> [u8; 32] {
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
fn single_leaf_subtree(leaf: &ActorClockLeaf, depth: usize) -> [u8; 32] {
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

/// The external `cc_`-prefixed spelling of [`context_digest`].
#[must_use]
pub fn causal_context_root(scope: &CausalScope, clock: &ClockRoot) -> String {
    format!("cc_{}", hex(&context_digest(scope, clock)))
}

/// The body kind of an applied group.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppliedKind {
    /// An ordinary atomic authored group.
    Ordinary,
    /// A sole-operation visibility control group.
    Visibility,
}

/// The closed durable settlement disposition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettlementDisposition {
    /// The group applied, with its body kind.
    Applied(AppliedKind),
    /// Rejected: authored against a superseded epoch.
    StaleEpoch,
    /// Rejected: a registered limit was exceeded.
    LimitExceeded,
    /// Rejected: a causal dependency was rejected.
    DependencyRejected,
    /// Rejected: a causal dependency is outside the authored context.
    DependencyExcluded,
    /// Rejected: the group itself is semantically invalid.
    InvalidGroup,
    /// Rejected: a sibling member of the same bundle failed.
    BundleRejected,
}

impl SettlementDisposition {
    /// The registered disposition byte.
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Applied(_) => 0,
            Self::StaleEpoch => 1,
            Self::LimitExceeded => 2,
            Self::DependencyRejected => 3,
            Self::DependencyExcluded => 4,
            Self::InvalidGroup => 5,
            Self::BundleRejected => 6,
        }
    }
}

/// One canonical settlement fact, keyed by its group id.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementFact {
    /// The 24-byte group identity.
    pub group_id: [u8; 24],
    /// The immutable outer-owner digest.
    pub outer_owner: [u8; 32],
    /// The derived causal height.
    pub causal_height: u64,
    /// The raw digest portion of the author's context root.
    pub author_context_root: [u8; 32],
    /// The canonical authored group length.
    pub canonical_group_length: u32,
    /// The registered group fingerprint digest.
    pub group_fingerprint: [u8; 32],
    /// The terminal disposition; the applied kind travels with it by construction.
    pub disposition: SettlementDisposition,
}

impl SettlementFact {
    /// The registered `SettlementPagePayload` bytes: the fact without its page-owned scope and
    /// semantic-key group id.
    #[must_use]
    pub fn page_payload(&self) -> Vec<u8> {
        let mut output = self.outer_owner.to_vec();
        output.extend_from_slice(&self.causal_height.to_be_bytes());
        output.extend_from_slice(&self.author_context_root);
        output.extend_from_slice(&self.canonical_group_length.to_be_bytes());
        output.extend_from_slice(&self.group_fingerprint);
        output.push(self.disposition.tag());
        if let SettlementDisposition::Applied(kind) = self.disposition {
            output.push(match kind {
                AppliedKind::Ordinary => 0,
                AppliedKind::Visibility => 1,
            });
        }
        output
    }
}

/// One immutable settlement family page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementPage {
    /// The partition-prefix bit length.
    pub prefix_bits: usize,
    /// The zero-padded partition prefix bytes.
    pub prefix: Vec<u8>,
    /// How many settlement facts the page packs.
    pub record_count: usize,
    /// The canonical page bytes.
    pub bytes: Vec<u8>,
    /// The page's content reference.
    pub node_ref: NodeRef,
}

/// One routing node of the settlement page tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementTreeNode {
    /// Whether the node routes two children rather than one leaf page.
    pub branch: bool,
    /// The common prefix bit length.
    pub prefix_bits: usize,
    /// The zero-padded common prefix bytes.
    pub prefix: Vec<u8>,
    /// How many settlement facts the subtree covers.
    pub record_count: usize,
    /// The node's content reference.
    pub node_ref: NodeRef,
}

/// The deterministic settlement pages, routing tree, and root for one fact set.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettlementBuild {
    /// The immutable family pages, in route order.
    pub pages: Vec<SettlementPage>,
    /// The routing tree nodes, children before parents.
    pub tree_nodes: Vec<SettlementTreeNode>,
    /// The routing tree's root reference.
    pub tree_root: NodeRef,
    /// The canonical `SettlementRoot` wrapper bytes.
    pub root_bytes: Vec<u8>,
    /// The settlement root reference.
    pub root: NodeRef,
}

struct SettlementRecord {
    group_id: [u8; 24],
    route: [u8; 32],
    frame: Vec<u8>,
}

fn settlement_route(group_id: &[u8; 24]) -> [u8; 32] {
    sha256(&[
        domain::PAGE_ROUTE,
        &[NodeFamily::Settlement.tag()],
        group_id,
    ])
}

fn route_prefix(route: &[u8; 32], bits: usize) -> Vec<u8> {
    let mut output = route[..bits.div_ceil(8)].to_vec();
    if !bits.is_multiple_of(8) {
        *output.last_mut().expect("nonempty prefix") &= 0xff << (8 - bits % 8);
    }
    output
}

fn route_bit(route: &[u8; 32], depth: usize) -> u8 {
    (route[depth / 8] >> (7 - depth % 8)) & 1
}

fn settlement_page_bytes(
    scope: &CausalScope,
    records: &[SettlementRecord],
    bits: usize,
) -> Vec<u8> {
    let mut output = domain::FAMILY_PAGE.to_vec();
    output.extend_from_slice(&scope.encode());
    output.extend_from_slice(&[NodeFamily::Settlement.tag(), 0]);
    output.extend_from_slice(&u16::try_from(bits).expect("route depth").to_be_bytes());
    output.extend_from_slice(&route_prefix(&records[0].route, bits));
    output.extend_from_slice(&vu32(records.len()));
    let mut offset = 0_u32;
    for record in records {
        output.extend_from_slice(&offset.to_be_bytes());
        offset = offset
            .checked_add(u32::try_from(record.frame.len()).expect("bounded frame"))
            .expect("bounded page");
    }
    for record in records {
        output.extend_from_slice(&record.frame);
    }
    output
}

fn partition_settlement(
    scope: &CausalScope,
    records: &[SettlementRecord],
    depth: usize,
) -> Result<Vec<SettlementPage>, CheckpointError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = settlement_page_bytes(scope, records, depth);
    if bytes.len() <= PAGE_TARGET_BYTES || records.len() == 1 || depth == ROUTE_BITS {
        if bytes.len() > PAGE_MAXIMUM_BYTES {
            return Err(CheckpointError("settlement page exceeds its hard maximum"));
        }
        let node_ref = NodeRef::for_content(NodeFamily::Settlement, &bytes);
        return Ok(vec![SettlementPage {
            prefix_bits: depth,
            prefix: route_prefix(&records[0].route, depth),
            record_count: records.len(),
            bytes,
            node_ref,
        }]);
    }
    let split = records.partition_point(|record| route_bit(&record.route, depth) == 0);
    let mut output = partition_settlement(scope, &records[..split], depth + 1)?;
    output.extend(partition_settlement(scope, &records[split..], depth + 1)?);
    Ok(output)
}

fn padded_page_prefix(page: &SettlementPage) -> [u8; 32] {
    let mut output = [0_u8; 32];
    output[..page.prefix.len()].copy_from_slice(&page.prefix);
    output
}

fn common_page_prefix(pages: &[SettlementPage]) -> usize {
    if pages.len() == 1 {
        return pages[0].prefix_bits;
    }
    let first = padded_page_prefix(&pages[0]);
    let last = padded_page_prefix(pages.last().expect("nonempty pages"));
    let limit = pages
        .iter()
        .map(|page| page.prefix_bits)
        .min()
        .expect("nonempty pages");
    (0..limit)
        .take_while(|depth| route_bit(&first, *depth) == route_bit(&last, *depth))
        .count()
}

fn settlement_tree_bytes(
    scope: &CausalScope,
    kind: u8,
    prefix_bits: usize,
    prefix: &[u8],
    record_count: usize,
    refs: &[NodeRef],
) -> Vec<u8> {
    let mut output = domain::PAGE_TREE_NODE.to_vec();
    output.extend_from_slice(&scope.encode());
    output.extend_from_slice(&[NodeFamily::Settlement.tag(), 0, kind]);
    output.extend_from_slice(
        &u16::try_from(prefix_bits)
            .expect("route depth")
            .to_be_bytes(),
    );
    output.extend_from_slice(prefix);
    output.extend_from_slice(&vu32(record_count));
    for reference in refs {
        output.extend_from_slice(&reference.encode());
    }
    output
}

fn build_settlement_tree(
    scope: &CausalScope,
    pages: &[SettlementPage],
) -> (NodeRef, Vec<SettlementTreeNode>) {
    if pages.len() == 1 {
        let page = &pages[0];
        let bytes = settlement_tree_bytes(
            scope,
            0,
            page.prefix_bits,
            &page.prefix,
            page.record_count,
            std::slice::from_ref(&page.node_ref),
        );
        let reference = NodeRef::for_content(NodeFamily::Directory, &bytes);
        return (
            reference,
            vec![SettlementTreeNode {
                branch: false,
                prefix_bits: page.prefix_bits,
                prefix: page.prefix.clone(),
                record_count: page.record_count,
                node_ref: reference,
            }],
        );
    }
    let prefix_bits = common_page_prefix(pages);
    let split =
        pages.partition_point(|page| route_bit(&padded_page_prefix(page), prefix_bits) == 0);
    let (left_pages, right_pages) = pages.split_at(split);
    let (left_root, mut nodes) = build_settlement_tree(scope, left_pages);
    let (right_root, right_nodes) = build_settlement_tree(scope, right_pages);
    nodes.extend(right_nodes);
    let prefix = route_prefix(&padded_page_prefix(&pages[0]), prefix_bits);
    let record_count = pages.iter().map(|page| page.record_count).sum();
    let bytes = settlement_tree_bytes(
        scope,
        1,
        prefix_bits,
        &prefix,
        record_count,
        &[left_root, right_root],
    );
    let reference = NodeRef::for_content(NodeFamily::Directory, &bytes);
    nodes.push(SettlementTreeNode {
        branch: true,
        prefix_bits,
        prefix,
        record_count,
        node_ref: reference,
    });
    (reference, nodes)
}

/// Builds the deterministic settlement pages, tree, and root over one fact set.
///
/// Facts are sorted by route and group id before packing, so the same causally closed prefix
/// delivered in any topological order produces identical page and root bytes. A duplicated
/// group id is an error: settlement facts are unique by group identity.
pub fn settlement_build(
    scope: &CausalScope,
    facts: &[SettlementFact],
) -> Result<SettlementBuild, CheckpointError> {
    if facts.is_empty() {
        return Err(CheckpointError("settlement fact set must not be empty"));
    }
    let mut group_ids = BTreeSet::new();
    for fact in facts {
        if !group_ids.insert(fact.group_id) {
            return Err(CheckpointError("settlement group id is duplicated"));
        }
    }
    let mut records = facts
        .iter()
        .map(|fact| {
            let route = settlement_route(&fact.group_id);
            let payload = fact.page_payload();
            let mut body = route.to_vec();
            body.extend_from_slice(&vu32(fact.group_id.len()));
            body.extend_from_slice(&fact.group_id);
            // Settlement facts carry a zero 33-byte priority key and zero eligibility flags:
            // the group id alone is the semantic key.
            body.extend_from_slice(&[0; 33]);
            body.push(0);
            body.extend_from_slice(&vu32(payload.len()));
            body.extend_from_slice(&payload);
            let mut frame = vu32(body.len());
            frame.extend(body);
            SettlementRecord {
                group_id: fact.group_id,
                route,
                frame,
            }
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        left.route
            .cmp(&right.route)
            .then_with(|| left.group_id.cmp(&right.group_id))
    });
    let pages = partition_settlement(scope, &records, 0)?;
    let (tree_root, tree_nodes) = build_settlement_tree(scope, &pages);
    let mut root_bytes = domain::SETTLEMENT_ROOT.to_vec();
    root_bytes.extend_from_slice(&scope.encode());
    root_bytes.extend_from_slice(
        &u64::try_from(facts.len())
            .expect("bounded fact count")
            .to_be_bytes(),
    );
    root_bytes.extend_from_slice(&tree_root.encode());
    let root = NodeRef::for_content(NodeFamily::Settlement, &root_bytes);
    Ok(SettlementBuild {
        pages,
        tree_nodes,
        tree_root,
        root_bytes,
        root,
    })
}

/// The captured source base a restored epoch descends from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RestoreOrigin {
    /// The revision the restore selected.
    pub rev_id: String,
    /// The source base's epoch.
    pub source_epoch: u64,
    /// The source base's feed cut; null only at a source genesis.
    pub source_through_commit_ts: Option<i64>,
    /// The source base's entry count.
    pub source_entry_count: u64,
    /// The source base's prefix digest.
    pub source_prefix_digest: [u8; 32],
    /// The source base's context digest.
    pub source_context_root: [u8; 32],
    /// The source base's clock witness.
    pub source_clock_root: NodeRef,
    /// The source base's merge-state root.
    pub source_state_root: NodeRef,
    /// The source base's page-directory root.
    pub source_page_directory_root: NodeRef,
    /// The source base's order-directory root.
    pub source_order_directory_root: NodeRef,
    /// The source base's settlement root.
    pub source_settlement_root: NodeRef,
    /// The source clock's derived maximum height.
    pub source_maximum_height: u64,
    /// The source base's retention root.
    pub source_retention_root: [u8; 32],
    /// The source base's semantic root.
    pub source_semantic_root: [u8; 32],
}

impl RestoreOrigin {
    /// The registered `RestoreOriginBytes` encoding.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut output = u16::try_from(self.rev_id.len())
            .expect("bounded revision id")
            .to_be_bytes()
            .to_vec();
        output.extend_from_slice(self.rev_id.as_bytes());
        output.extend_from_slice(&self.source_epoch.to_be_bytes());
        output.push(u8::from(self.source_through_commit_ts.is_some()));
        if let Some(through) = self.source_through_commit_ts {
            output.extend_from_slice(&through.to_be_bytes());
        }
        output.extend_from_slice(&self.source_entry_count.to_be_bytes());
        output.extend_from_slice(&self.source_prefix_digest);
        output.extend_from_slice(&self.source_context_root);
        output.extend_from_slice(&self.source_clock_root.encode());
        output.extend_from_slice(&self.source_state_root.encode());
        output.extend_from_slice(&self.source_page_directory_root.encode());
        output.extend_from_slice(&self.source_order_directory_root.encode());
        output.extend_from_slice(&self.source_settlement_root.encode());
        output.extend_from_slice(&self.source_maximum_height.to_be_bytes());
        output.extend_from_slice(&self.source_retention_root);
        output.extend_from_slice(&self.source_semantic_root);
        output
    }
}

/// Epoch retention: the one schema root's kind, and where the epoch came from.
///
/// Deliberately narrow. Revision pins, active-origin pins, and replica acknowledgements are
/// excluded because they change without a feed entry, and a root identified by one feed cut
/// cannot depend on something that moves underneath it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EpochRetention {
    /// The reserved schema root's kind tag.
    pub root_kind: u8,
    /// The captured source base for a restored epoch.
    pub restore_origin: Option<RestoreOrigin>,
}

impl EpochRetention {
    /// The registered retention preimage.
    #[must_use]
    pub fn preimage(&self, scope: &CausalScope) -> Vec<u8> {
        let mut output = domain::EPOCH_RETENTION.to_vec();
        output.extend_from_slice(&scope.encode());
        output.push(self.root_kind);
        output.push(u8::from(self.restore_origin.is_some()));
        if let Some(origin) = &self.restore_origin {
            output.extend_from_slice(&origin.encode());
        }
        output
    }

    /// The registered retention root.
    #[must_use]
    pub fn root(&self, scope: &CausalScope) -> [u8; 32] {
        Sha256::digest(self.preimage(scope)).into()
    }
}

/// A confirmed feed prefix: the fold's causally closed input cut.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeedPrefix {
    /// The resolved inclusive commit-timestamp cut; null only at genesis.
    pub through_commit_ts: Option<i64>,
    /// How many terminal feed entries the prefix chains.
    pub entry_count: u64,
    /// The chained prefix digest.
    pub prefix_digest: [u8; 32],
    /// The context digest at the cut.
    pub context_root: [u8; 32],
    /// The opaque merge-state root at the cut.
    pub state_root: NodeRef,
    /// The opaque page-directory root paired with the state root.
    pub page_directory_root: NodeRef,
    /// The opaque order-acceleration root paired with the exact feed cut.
    pub order_directory_root: NodeRef,
}

/// The durable checkpoint continuation value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FullFoldBase {
    /// The scope the base belongs to.
    pub scope: CausalScope,
    /// The confirmed feed prefix the base folds.
    pub feed: FeedPrefix,
    /// The clock witness for the prefix's context root.
    pub clock_root: NodeRef,
    /// The clock's derived maximum height.
    pub context_maximum_height: u64,
    /// The settlement root over the prefix's durable members.
    pub settlement_root: NodeRef,
    /// The epoch retention value.
    pub retention: EpochRetention,
    /// The derived retention root.
    pub retention_root: [u8; 32],
    /// The composed semantic root over everything above.
    pub semantic_root: [u8; 32],
}

/// A fold's outputs: the base plus the settlement representation it publishes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fold {
    /// The durable continuation value.
    pub base: FullFoldBase,
    /// The settlement pages, tree, and root the base commits to.
    pub settlement: SettlementBuild,
}

fn require_family(
    reference: &NodeRef,
    family: NodeFamily,
    message: &'static str,
) -> Result<(), CheckpointError> {
    if reference.family == family {
        Ok(())
    } else {
        Err(CheckpointError(message))
    }
}

fn require_root_families(
    feed: &FeedPrefix,
    clock_root: &NodeRef,
    settlement_root: &NodeRef,
) -> Result<(), CheckpointError> {
    require_family(
        clock_root,
        NodeFamily::Clock,
        "clock root family must be clock",
    )?;
    require_family(
        &feed.state_root,
        NodeFamily::State,
        "state root family must be state",
    )?;
    require_family(
        &feed.page_directory_root,
        NodeFamily::Directory,
        "page directory root family must be directory",
    )?;
    require_family(
        &feed.order_directory_root,
        NodeFamily::Directory,
        "order directory root family must be directory",
    )?;
    require_family(
        settlement_root,
        NodeFamily::Settlement,
        "settlement root family must be settlement",
    )
}

impl FullFoldBase {
    /// The registered semantic-root preimage.
    #[must_use]
    pub fn semantic_preimage(&self) -> Vec<u8> {
        let mut output = domain::FULL_FOLD_BASE.to_vec();
        output.extend_from_slice(&self.scope.encode());
        output.push(u8::from(self.feed.through_commit_ts.is_some()));
        if let Some(through) = self.feed.through_commit_ts {
            output.extend_from_slice(&through.to_be_bytes());
        }
        output.extend_from_slice(&self.feed.entry_count.to_be_bytes());
        output.extend_from_slice(&self.feed.prefix_digest);
        output.extend_from_slice(&self.feed.context_root);
        output.extend_from_slice(&self.clock_root.encode());
        output.extend_from_slice(&self.context_maximum_height.to_be_bytes());
        output.extend_from_slice(&self.feed.state_root.encode());
        output.extend_from_slice(&self.feed.page_directory_root.encode());
        output.extend_from_slice(&self.feed.order_directory_root.encode());
        output.extend_from_slice(&self.settlement_root.encode());
        output.extend_from_slice(&self.retention_root);
        output
    }

    /// Encodes the base as its two registered preimages, retention first.
    ///
    /// Both preimages embed the scope and every field at a fixed or self-framing width, so the
    /// concatenation decodes unambiguously and [`FullFoldBase::admit`] recovers the exact base.
    #[must_use]
    pub fn emit(&self) -> Vec<u8> {
        let mut output = self.retention.preimage(&self.scope);
        output.extend_from_slice(&self.semantic_preimage());
        output
    }

    /// Strictly decodes and revalidates one emitted base.
    ///
    /// Both sections must carry their registered domains and one scope, decode to exhaustion,
    /// and reproduce the retention root the semantic preimage embeds; the semantic root is then
    /// recomputed rather than trusted.
    pub fn admit(bytes: &[u8]) -> Result<Self, CheckpointError> {
        let mut reader = Reader::new(bytes);
        reader.expect_domain(domain::EPOCH_RETENTION, "retention domain is missing")?;
        let scope = reader.scope()?;
        let root_kind = reader.byte("retention root kind is truncated")?;
        let restore_origin = match reader.byte("restore tag is truncated")? {
            0 => None,
            1 => Some(reader.restore_origin()?),
            _ => return Err(CheckpointError("restore tag must be zero or one")),
        };
        let retention = EpochRetention {
            root_kind,
            restore_origin,
        };
        let semantic_start = reader.0.position();
        reader.expect_domain(domain::FULL_FOLD_BASE, "semantic domain is missing")?;
        if reader.scope()? != scope {
            return Err(CheckpointError(
                "semantic scope disagrees with retention scope",
            ));
        }
        let through_commit_ts = match reader.byte("through tag is truncated")? {
            0 => None,
            1 => Some(reader.i64("through timestamp is truncated")?),
            _ => return Err(CheckpointError("through tag must be zero or one")),
        };
        let entry_count = reader.u64("entry count is truncated")?;
        let prefix_digest = reader.array32("prefix digest is truncated")?;
        let context_root = reader.array32("context root is truncated")?;
        let clock_root = reader.node_ref()?;
        let context_maximum_height = reader.u64("maximum height is truncated")?;
        let state_root = reader.node_ref()?;
        let page_directory_root = reader.node_ref()?;
        let order_directory_root = reader.node_ref()?;
        let settlement_root = reader.node_ref()?;
        let retention_root = reader.array32("retention root is truncated")?;
        if !reader.0.done() {
            return Err(CheckpointError("emitted base carries trailing bytes"));
        }
        if retention.root(&scope) != retention_root {
            return Err(CheckpointError("retention root does not reproduce"));
        }
        let feed = FeedPrefix {
            through_commit_ts,
            entry_count,
            prefix_digest,
            context_root,
            state_root,
            page_directory_root,
            order_directory_root,
        };
        require_root_families(&feed, &clock_root, &settlement_root)?;
        Ok(Self {
            scope,
            feed,
            clock_root,
            context_maximum_height,
            settlement_root,
            retention,
            retention_root,
            semantic_root: Sha256::digest(&bytes[semantic_start..]).into(),
        })
    }
}

/// The shared cursor speaking this decoder's vocabulary. Every read carries the message naming
/// which field ran out, because a checkpoint that fails to decode is diagnosed by field.
struct Reader<'a>(crate::bytes::Reader<'a>);

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self(crate::bytes::Reader::new(bytes))
    }

    fn take(&mut self, count: usize, message: &'static str) -> Result<&'a [u8], CheckpointError> {
        self.0.take(count).ok_or(CheckpointError(message))
    }

    fn expect_domain(
        &mut self,
        domain: &'static [u8],
        message: &'static str,
    ) -> Result<(), CheckpointError> {
        if self
            .0
            .expect_domain(domain)
            .ok_or(CheckpointError(message))?
        {
            Ok(())
        } else {
            Err(CheckpointError(message))
        }
    }

    fn byte(&mut self, message: &'static str) -> Result<u8, CheckpointError> {
        self.0.byte().ok_or(CheckpointError(message))
    }

    fn u64(&mut self, message: &'static str) -> Result<u64, CheckpointError> {
        self.0.u64().ok_or(CheckpointError(message))
    }

    fn i64(&mut self, message: &'static str) -> Result<i64, CheckpointError> {
        self.0.i64().ok_or(CheckpointError(message))
    }

    fn array32(&mut self, message: &'static str) -> Result<[u8; 32], CheckpointError> {
        self.0.array().ok_or(CheckpointError(message))
    }

    fn scope(&mut self) -> Result<CausalScope, CheckpointError> {
        let lineage_key = self.array32("scope lineage key is truncated")?;
        let epoch = self.u64("scope epoch is truncated")?;
        Ok(CausalScope { lineage_key, epoch })
    }

    fn node_ref(&mut self) -> Result<NodeRef, CheckpointError> {
        NodeRef::decode(self.take(ENCODED_NODE_REF_BYTES, "node reference is truncated")?)
    }

    fn restore_origin(&mut self) -> Result<RestoreOrigin, CheckpointError> {
        let rev_id_length = usize::from(u16::from_be_bytes(
            self.take(2, "revision id length is truncated")?
                .try_into()
                .expect("checked width"),
        ));
        let rev_id = String::from_utf8(
            self.take(rev_id_length, "revision id is truncated")?
                .to_vec(),
        )
        .map_err(|_| CheckpointError("revision id must be UTF-8"))?;
        let source_epoch = self.u64("source epoch is truncated")?;
        let source_through_commit_ts = match self.byte("source through tag is truncated")? {
            0 => None,
            1 => Some(self.i64("source through timestamp is truncated")?),
            _ => return Err(CheckpointError("source through tag must be zero or one")),
        };
        Ok(RestoreOrigin {
            rev_id,
            source_epoch,
            source_through_commit_ts,
            source_entry_count: self.u64("source entry count is truncated")?,
            source_prefix_digest: self.array32("source prefix digest is truncated")?,
            source_context_root: self.array32("source context root is truncated")?,
            source_clock_root: self.node_ref()?,
            source_state_root: self.node_ref()?,
            source_page_directory_root: self.node_ref()?,
            source_order_directory_root: self.node_ref()?,
            source_settlement_root: self.node_ref()?,
            source_maximum_height: self.u64("source maximum height is truncated")?,
            source_retention_root: self.array32("source retention root is truncated")?,
            source_semantic_root: self.array32("source semantic root is truncated")?,
        })
    }
}

/// Folds one settled, causally closed prefix into a checkpoint.
///
/// The merge-state roots inside `feed` are opaque commitments the caller already derived; the
/// fold derives the settlement representation, the retention root, and the composed semantic
/// root. Fact order does not matter — the settlement build sorts canonically — so every
/// topological delivery order of the same prefix emits identical checkpoint bytes.
pub fn fold(
    scope: CausalScope,
    feed: FeedPrefix,
    clock_root: NodeRef,
    context_maximum_height: u64,
    settlement_facts: &[SettlementFact],
    retention: EpochRetention,
) -> Result<Fold, CheckpointError> {
    let settlement = settlement_build(&scope, settlement_facts)?;
    require_root_families(&feed, &clock_root, &settlement.root)?;
    let retention_root = retention.root(&scope);
    let mut base = FullFoldBase {
        scope,
        feed,
        clock_root,
        context_maximum_height,
        settlement_root: settlement.root,
        retention,
        retention_root,
        semantic_root: [0; 32],
    };
    base.semantic_root = Sha256::digest(base.semantic_preimage()).into();
    Ok(Fold { base, settlement })
}

/// One retained checkpoint base as the fold store keys it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BaseRecord {
    /// The store-local base identity.
    pub id: String,
    /// The inclusive feed cut the base folds through.
    pub through_commit_ts: i64,
    /// The folded entry count.
    pub entry_count: u64,
    /// The root references the base must resolve to be self-contained.
    pub root_hashes: Vec<String>,
    /// How many ahead members the publishing accumulator still holds.
    pub ahead_members: usize,
}

/// One retained feed entry as the fold store keys it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeedEntryRecord {
    /// The store-local entry identity.
    pub id: String,
    /// The entry's resolved commit timestamp.
    pub committed_at: i64,
    /// The separate durable settlements the entry's members own.
    pub settlement_ids: Vec<String>,
}

/// What one planned fold attempt may do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldPlan {
    /// The named feed entry is safely dominated: publish the base and remove the entry.
    Removable,
    /// Deletion is unsafe; the push proceeds without compaction.
    Skipped,
}

/// The writes one committed fold attempt performed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FoldCommit {
    /// Whether the base was newly written rather than already retained.
    pub checkpoint_written: bool,
}

/// The retained representation records the in-push fold reads and rewrites.
///
/// This is the group-level compaction state machine: a fold may publish one base and remove one
/// dominated feed entry, and every safety condition is re-derived from the retained records
/// rather than trusted from the caller.
#[derive(Clone, Debug)]
pub struct FoldStore {
    feed: BTreeMap<String, FeedEntryRecord>,
    checkpoints: BTreeMap<String, BaseRecord>,
    roots: BTreeSet<String>,
    settlements: BTreeSet<String>,
}

impl FoldStore {
    /// Opens a store over the retained records.
    #[must_use]
    pub fn new(
        feed: Vec<FeedEntryRecord>,
        checkpoints: Vec<BaseRecord>,
        root_hashes: impl IntoIterator<Item = String>,
        settlement_ids: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            feed: feed
                .into_iter()
                .map(|entry| (entry.id.clone(), entry))
                .collect(),
            checkpoints: checkpoints
                .into_iter()
                .map(|base| (base.id.clone(), base))
                .collect(),
            roots: root_hashes.into_iter().collect(),
            settlements: settlement_ids.into_iter().collect(),
        }
    }

    /// Whether a base resolves every root it names with no ahead members.
    #[must_use]
    pub fn is_self_contained(&self, base: &BaseRecord) -> bool {
        base.ahead_members == 0
            && base
                .root_hashes
                .iter()
                .all(|root_hash| self.roots.contains(root_hash))
    }

    /// Requires a retained base to be self-contained, as a revision restore does.
    pub fn require_self_contained(&self, base_id: &str) -> Result<(), CheckpointError> {
        if self
            .checkpoints
            .get(base_id)
            .is_some_and(|base| self.is_self_contained(base))
        {
            Ok(())
        } else {
            Err(CheckpointError(
                "retained revision base is not self-contained",
            ))
        }
    }

    /// Verifies that an exact retry reproduces its committed publication and writes nothing.
    pub fn verify_exact_retry(
        &self,
        base: &BaseRecord,
        removed_feed_id: &str,
    ) -> Result<(), CheckpointError> {
        if self.checkpoints.get(&base.id) == Some(base) && !self.feed.contains_key(removed_feed_id)
        {
            Ok(())
        } else {
            Err(CheckpointError(
                "feed-fold exact retry does not match committed publication",
            ))
        }
    }

    /// Plans one fold attempt: whether removing the named feed entry is safe under the base.
    ///
    /// Removal is safe only when the entry is retained, the base is self-contained, the entry's
    /// commit timestamp is at or before the base's cut, and every settlement the entry's members
    /// own remains durable.
    #[must_use]
    pub fn plan(&self, base: &BaseRecord, remove_feed_id: &str) -> FoldPlan {
        let safe = self.feed.get(remove_feed_id).is_some_and(|entry| {
            self.is_self_contained(base)
                && entry.committed_at <= base.through_commit_ts
                && entry
                    .settlement_ids
                    .iter()
                    .all(|settlement_id| self.settlements.contains(settlement_id))
        });
        if safe {
            FoldPlan::Removable
        } else {
            FoldPlan::Skipped
        }
    }

    /// Atomically publishes the base and removes the dominated feed entry.
    ///
    /// Callers plan first; commit is the publication half, so a crash simulated between the two
    /// exposes neither write.
    pub fn commit(&mut self, base: BaseRecord, remove_feed_id: &str) -> FoldCommit {
        let checkpoint_written = !self.checkpoints.contains_key(&base.id);
        self.checkpoints.insert(base.id.clone(), base);
        self.feed.remove(remove_feed_id);
        FoldCommit { checkpoint_written }
    }

    /// The greatest self-contained base a lagging replica installs before consuming the tail.
    pub fn lagging_install_base(&self) -> Result<&BaseRecord, CheckpointError> {
        self.checkpoints
            .values()
            .max_by(|left, right| {
                left.through_commit_ts
                    .cmp(&right.through_commit_ts)
                    .then_with(|| left.id.as_bytes().cmp(right.id.as_bytes()))
            })
            .filter(|base| self.is_self_contained(base))
            .ok_or(CheckpointError(
                "lagging replica has no self-contained base",
            ))
    }

    /// Requires every retained base to resolve, which a finished fold run must leave true.
    pub fn require_resolved(&self) -> Result<(), CheckpointError> {
        if self
            .checkpoints
            .values()
            .all(|base| self.is_self_contained(base))
        {
            Ok(())
        } else {
            Err(CheckpointError("checkpoint root is unresolved"))
        }
    }

    /// The retained feed entry ids, in id order.
    #[must_use]
    pub fn feed_ids(&self) -> Vec<String> {
        self.feed.keys().cloned().collect()
    }

    /// The retained base ids, in id order.
    #[must_use]
    pub fn checkpoint_ids(&self) -> Vec<String> {
        self.checkpoints.keys().cloned().collect()
    }

    /// The durable settlement ids, in id order.
    #[must_use]
    pub fn settlement_ids(&self) -> Vec<String> {
        self.settlements.iter().cloned().collect()
    }
}
