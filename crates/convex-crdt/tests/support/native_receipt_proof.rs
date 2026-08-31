#![expect(
    unreachable_pub,
    reason = "integration-test support is public only within this test crate"
)]
#![allow(
    clippy::assigning_clones,
    clippy::format_collect,
    clippy::manual_is_multiple_of,
    clippy::struct_field_names,
    clippy::too_many_lines,
    reason = "the independent receipt oracle mirrors exact fixture fields and keeps the atomic transition in one auditable function"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::native_page_codec::{
    derive_register_state, Fact as RegisterFact, FieldLineage as PageFieldLineage,
};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReceiptProof {
    pub limits: ReceiptLimits,
    pub cases: Vec<ReceiptCase>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReceiptLimits {
    pub feed_entries_per_receipt: usize,
    pub feed_members_per_receipt: usize,
    pub applied_actors_per_receipt: usize,
    pub decoded_capsule_bytes_per_receipt: usize,
    pub clock_patricia_nodes_per_receipt: usize,
    pub clock_semantic_hash_work_per_receipt: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReceiptCase {
    pub name: String,
    pub lineage: FieldLineage,
    pub epoch: String,
    pub initial: Prefix,
    pub initial_register_facts: Vec<RegisterFact>,
    pub feed: Vec<FeedEntry>,
    pub claims: BTreeMap<String, Claim>,
    pub attempts: Vec<Attempt>,
    pub expected_final: FinalPrefix,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FieldLineage {
    Final {
        table: String,
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        digest_hex: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Prefix {
    pub through_commit_ts: Option<String>,
    pub entry_count: String,
    pub prefix_digest: String,
    pub clock_leaves: Vec<ClockLeaf>,
    pub context_root: String,
    pub state_root: NodeRef,
    pub page_directory_root: NodeRef,
    pub order_directory_root: NodeRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FinalPrefix {
    pub through_commit_ts: String,
    pub entry_count: String,
    pub prefix_digest: String,
    pub context_root: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClockLeaf {
    pub actor: String,
    pub counter: String,
    pub height: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeRef {
    pub family: String,
    pub codec: u16,
    pub canonical_length: usize,
    pub root_hash: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Capsule {
    pub family: String,
    pub codec: u16,
    pub canonical_length: usize,
    pub root_hash: String,
    pub bytes_hex: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Disposition {
    Applied,
    InvalidGroup,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settlement {
    pub outer_owner_hex: String,
    pub causal_height: String,
    pub author_context_root_hex: String,
    pub canonical_group_length: u32,
    pub group_fingerprint_hex: String,
    pub disposition: Disposition,
    pub applied_kind: Option<String>,
    pub fact_payload_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Member {
    pub group_id_hex: String,
    pub settlement: Settlement,
    pub capsule: Capsule,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedEntry {
    pub committed_at: String,
    pub outer_owner_hex: String,
    pub entry_digest: String,
    pub members: Vec<Member>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimEntry {
    pub entry_digest: String,
    pub capsule_digests: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimResult {
    pub entry_count: String,
    pub prefix_digest: String,
    pub context_root: String,
    pub state_root: NodeRef,
    pub page_directory_root: NodeRef,
    pub order_directory_root: NodeRef,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Claim {
    pub upper_commit_ts: String,
    pub page_entry_count: usize,
    pub entries: Vec<ClaimEntry>,
    pub result: ClaimResult,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Fault {
    None,
    BeforePublication,
    AfterPublicationResponseLost,
    ClaimCount,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Advanced,
    ClaimMismatch,
    CrashedBeforePublication,
    Duplicate,
    LostResponse,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    pub claim: String,
    pub fault: Fault,
    pub expected_outcome: Outcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AttemptTrace {
    pub outcome: Outcome,
    pub documents_read: usize,
    pub documents_written: usize,
    pub canonical_bytes_decoded: usize,
    pub records_decoded: usize,
    pub immutable_clock_nodes_read: usize,
    pub immutable_clock_nodes_written: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptClockMutant {
    SyntheticClockWriteLabels,
    SemanticHashWorkAsPhysicalWrites,
    FullClockRebuild,
    CorruptClockPath,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OccCases {
    pub clock_node_hash_work_per_applied_member_upper_bound: usize,
    pub maximum_receipt_applied_actors: usize,
    pub maximum_clock_node_hash_work_per_receipt: usize,
    pub transactions: Vec<OccTransaction>,
    pub comparisons: Vec<OccComparison>,
    pub expected_multi_field_feed_writes: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OccTransaction {
    pub id: String,
    pub initial_clocks: Vec<OccClock>,
    pub calls: Vec<OccCall>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OccClock {
    pub field: FieldAddress,
    pub epoch: String,
    pub leaves: Vec<ClockLeaf>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldAddress {
    pub table: String,
    pub row_id: String,
    pub field: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum OccCall {
    Admission {
        field: FieldAddress,
        epoch: String,
        actor: String,
        counter: String,
        height: String,
        replica: String,
        group: String,
        plain_row_write: bool,
    },
    Restore {
        field: FieldAddress,
        from_epoch: String,
        to_epoch: String,
    },
    Checkpoint {
        field: FieldAddress,
        epoch: String,
        replica: String,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OccComparison {
    pub left: String,
    pub right: String,
    pub expected_conflicts: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OccTrace {
    pub id: String,
    pub read_keys: Vec<String>,
    pub write_keys: Vec<String>,
    pub feed_writes: Vec<String>,
    pub immutable_clock_node_read_keys: Vec<String>,
    pub immutable_clock_node_write_keys: Vec<String>,
    pub immutable_clock_nodes_read: usize,
    pub immutable_clock_nodes_written: usize,
    pub documents_written: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OccClockMutant {
    SyntheticClockWriteFormula,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitTsWitness {
    pub status: String,
    pub convex_version: String,
    pub waves: [usize; 2],
    pub namespaces: [String; 2],
    pub baton: String,
    pub row_fields: Vec<String>,
    pub assertions: Vec<String>,
    pub forbidden_clocks: Vec<String>,
}

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.len() % 2 != 0 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("noncanonical hex".to_owned());
    }
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).map_err(|e| e.to_string()))
        .collect()
}

fn u16_bytes(value: usize) -> [u8; 2] {
    u16::try_from(value)
        .expect("u16 fixture value")
        .to_be_bytes()
}

fn u32_bytes(value: usize) -> [u8; 4] {
    u32::try_from(value)
        .expect("u32 fixture value")
        .to_be_bytes()
}

fn u64_value(value: &str) -> Result<u64, String> {
    if value.is_empty() || (value.len() > 1 && value.starts_with('0')) {
        return Err("noncanonical u64".to_owned());
    }
    value.parse::<u64>().map_err(|error| error.to_string())
}

fn commit_ts_value(value: &str) -> Result<i64, String> {
    let parsed = u64_value(value)?;
    i64::try_from(parsed).map_err(|_| "commit timestamp exceeds positive i64".to_owned())
}

fn scope(lineage: &FieldLineage, epoch: &str) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let kind = match lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => {
            for part in [table, hosted_row_id, field] {
                body.extend_from_slice(&u32_bytes(part.len()));
                body.extend_from_slice(part.as_bytes());
            }
            0
        }
        FieldLineage::Provisional { digest_hex } => {
            let digest = decode_hex(digest_hex)?;
            if digest.len() != 32 {
                return Err("provisional lineage digest length".to_owned());
            }
            body.extend_from_slice(&digest);
            1
        }
    };
    let lineage_key = hash(&[
        b"convex-crdt/field-lineage-key/v1\0",
        &[kind],
        &u32_bytes(body.len()),
        &body,
    ]);
    let mut output = lineage_key.to_vec();
    output.extend_from_slice(&u64_value(epoch)?.to_be_bytes());
    Ok(output)
}

#[derive(Clone)]
struct Tree {
    hash: [u8; 32],
    height: u64,
}

#[derive(Clone)]
struct ClockNode {
    bytes: Vec<u8>,
}

struct ClockSnapshot {
    root: Tree,
    root_ref: Option<String>,
    nodes: BTreeMap<String, ClockNode>,
}

struct ClockTransition {
    after: ClockSnapshot,
    reads: BTreeSet<String>,
    writes: BTreeMap<String, usize>,
}

const CLOCK_PATRICIA_LEAF_DOMAIN: &[u8] = b"convex-crdt/clock-patricia-leaf/v1\0";
const CLOCK_PATRICIA_BRANCH_DOMAIN: &[u8] = b"convex-crdt/clock-patricia-branch/v1\0";

fn empty_clock_hash(depth: usize) -> [u8; 32] {
    hash(&[&[0x02], &[u8::try_from(depth).expect("depth")]])
}

fn actor_bytes(value: &str) -> Result<[u8; 16], String> {
    decode_hex(value)?
        .try_into()
        .map_err(|_| "clock actor length".to_owned())
}

fn actor_bit(actor: &[u8], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

fn clock_node_ref(bytes: &[u8]) -> String {
    hex(&hash(&[
        b"convex-crdt/clock-patricia-node-ref/v1\0",
        &u32_bytes(bytes.len()),
        bytes,
    ]))
}

fn singleton_clock_hash(
    leaf: &ClockLeaf,
    start_depth: usize,
) -> Result<([u8; 32], [u8; 16], u64, u64), String> {
    let actor = actor_bytes(&leaf.actor)?;
    let counter = u64_value(&leaf.counter)?;
    let height = u64_value(&leaf.height)?;
    let mut value = hash(&[&[0], &actor, &counter.to_be_bytes(), &height.to_be_bytes()]);
    for depth in (start_depth..128).rev() {
        value = if actor_bit(&actor, depth) == 0 {
            hash(&[
                &[1, u8::try_from(depth).expect("depth")],
                &value,
                &empty_clock_hash(depth + 1),
                &height.to_be_bytes(),
            ])
        } else {
            hash(&[
                &[1, u8::try_from(depth).expect("depth")],
                &empty_clock_hash(depth + 1),
                &value,
                &height.to_be_bytes(),
            ])
        };
    }
    Ok((value, actor, counter, height))
}

fn clock_snapshot(leaves: &[ClockLeaf]) -> Result<ClockSnapshot, String> {
    struct Built {
        tree: Tree,
        node_ref: String,
    }
    fn walk(
        leaves: &[ClockLeaf],
        start_depth: usize,
        nodes: &mut BTreeMap<String, ClockNode>,
    ) -> Result<Built, String> {
        if leaves.len() == 1 {
            let leaf = &leaves[0];
            let (semantic_hash, actor, counter, height) = singleton_clock_hash(leaf, start_depth)?;
            let mut bytes = b"convex-crdt/clock-patricia-leaf/v1\0".to_vec();
            bytes.extend_from_slice(&actor);
            bytes.extend_from_slice(&counter.to_be_bytes());
            bytes.extend_from_slice(&height.to_be_bytes());
            let node_ref = clock_node_ref(&bytes);
            nodes.insert(node_ref.clone(), ClockNode { bytes });
            return Ok(Built {
                tree: Tree {
                    hash: semantic_hash,
                    height,
                },
                node_ref,
            });
        }
        let first_actor = actor_bytes(&leaves[0].actor)?;
        let mut divergence = start_depth;
        while divergence < 128
            && leaves.iter().all(|leaf| {
                actor_bytes(&leaf.actor).is_ok_and(|actor| {
                    actor_bit(&actor, divergence) == actor_bit(&first_actor, divergence)
                })
            })
        {
            divergence += 1;
        }
        if divergence == 128 {
            return Err("duplicate actor leaf".to_owned());
        }
        let split = leaves.partition_point(|leaf| {
            actor_bytes(&leaf.actor).is_ok_and(|actor| actor_bit(&actor, divergence) == 0)
        });
        if split == 0 || split == leaves.len() {
            return Err("invalid Patricia split".to_owned());
        }
        let left = walk(&leaves[..split], divergence + 1, nodes)?;
        let right = walk(&leaves[split..], divergence + 1, nodes)?;
        let height = left.tree.height.max(right.tree.height);
        let prefix_len = divergence.div_ceil(8);
        let mut prefix = first_actor[..prefix_len].to_vec();
        if divergence % 8 != 0 {
            *prefix.last_mut().expect("prefix") &= 0xff << (8 - divergence % 8);
        }
        let mut bytes = b"convex-crdt/clock-patricia-branch/v1\0".to_vec();
        bytes.push(u8::try_from(divergence).expect("depth"));
        bytes.push(u8::try_from(prefix_len).expect("prefix length"));
        bytes.extend_from_slice(&prefix);
        bytes.extend_from_slice(&decode_hex(&left.node_ref)?);
        bytes.extend_from_slice(&left.tree.hash);
        bytes.extend_from_slice(&left.tree.height.to_be_bytes());
        bytes.extend_from_slice(&decode_hex(&right.node_ref)?);
        bytes.extend_from_slice(&right.tree.hash);
        bytes.extend_from_slice(&right.tree.height.to_be_bytes());
        let node_ref = clock_node_ref(&bytes);
        let mut semantic_hash = hash(&[
            &[1, u8::try_from(divergence).expect("depth")],
            &left.tree.hash,
            &right.tree.hash,
            &height.to_be_bytes(),
        ]);
        for depth in (start_depth..divergence).rev() {
            semantic_hash = if actor_bit(&first_actor, depth) == 0 {
                hash(&[
                    &[1, u8::try_from(depth).expect("depth")],
                    &semantic_hash,
                    &empty_clock_hash(depth + 1),
                    &height.to_be_bytes(),
                ])
            } else {
                hash(&[
                    &[1, u8::try_from(depth).expect("depth")],
                    &empty_clock_hash(depth + 1),
                    &semantic_hash,
                    &height.to_be_bytes(),
                ])
            };
        }
        nodes.insert(node_ref.clone(), ClockNode { bytes });
        Ok(Built {
            tree: Tree {
                hash: semantic_hash,
                height,
            },
            node_ref,
        })
    }

    let mut nodes = BTreeMap::new();
    if leaves.is_empty() {
        return Ok(ClockSnapshot {
            root: Tree {
                hash: empty_clock_hash(0),
                height: 0,
            },
            root_ref: None,
            nodes,
        });
    }
    let mut sorted = leaves.to_vec();
    sorted.sort_by_key(|leaf| actor_bytes(&leaf.actor).expect("validated actor"));
    let root = walk(&sorted, 0, &mut nodes)?;
    Ok(ClockSnapshot {
        root: root.tree,
        root_ref: Some(root.node_ref),
        nodes,
    })
}

fn clock_transition(
    before_leaves: &[ClockLeaf],
    after_leaves: &[ClockLeaf],
    changed_actors: &BTreeSet<String>,
    corrupt_path: bool,
) -> Result<ClockTransition, String> {
    let mut before = clock_snapshot(before_leaves)?;
    let after = clock_snapshot(after_leaves)?;
    if corrupt_path {
        let root_ref = before.root_ref.as_ref().ok_or("clock root missing")?;
        let root = before
            .nodes
            .get_mut(root_ref)
            .ok_or("clock root node missing")?;
        let last = root.bytes.len() - 1;
        root.bytes[last] ^= 1;
    }
    let mut reads = BTreeSet::new();
    for actor in changed_actors {
        let query_actor = actor_bytes(actor)?;
        let mut current = before.root_ref.clone();
        let mut start_depth = 0;
        let mut expected = before.root.clone();
        while let Some(node_ref) = current {
            let node = before.nodes.get(&node_ref).ok_or("clock node missing")?;
            if clock_node_ref(&node.bytes) != node_ref {
                return Err("clock node hash mismatch".to_owned());
            }
            reads.insert(node_ref);
            if node.bytes.starts_with(CLOCK_PATRICIA_LEAF_DOMAIN) {
                if node.bytes.len() != CLOCK_PATRICIA_LEAF_DOMAIN.len() + 32 {
                    return Err("clock Patricia leaf framing mismatch".into());
                }
                let leaf_offset = CLOCK_PATRICIA_LEAF_DOMAIN.len();
                let stored_actor: [u8; 16] = node.bytes[leaf_offset..leaf_offset + 16]
                    .try_into()
                    .expect("actor bytes");
                let counter = u64::from_be_bytes(
                    node.bytes[leaf_offset + 16..leaf_offset + 24]
                        .try_into()
                        .expect("counter bytes"),
                );
                let height = u64::from_be_bytes(
                    node.bytes[leaf_offset + 24..leaf_offset + 32]
                        .try_into()
                        .expect("height bytes"),
                );
                let mut semantic_hash = hash(&[
                    &[0],
                    &stored_actor,
                    &counter.to_be_bytes(),
                    &height.to_be_bytes(),
                ]);
                for depth in (start_depth..128).rev() {
                    semantic_hash = if actor_bit(&stored_actor, depth) == 0 {
                        hash(&[
                            &[1, u8::try_from(depth).expect("depth")],
                            &semantic_hash,
                            &empty_clock_hash(depth + 1),
                            &height.to_be_bytes(),
                        ])
                    } else {
                        hash(&[
                            &[1, u8::try_from(depth).expect("depth")],
                            &empty_clock_hash(depth + 1),
                            &semantic_hash,
                            &height.to_be_bytes(),
                        ])
                    };
                }
                if semantic_hash != expected.hash || height != expected.height {
                    return Err("clock Patricia leaf summary mismatch".into());
                }
                // A different terminal actor is the canonical non-membership
                // proof for a new actor on this compressed Patricia path.
                break;
            }
            if !node.bytes.starts_with(CLOCK_PATRICIA_BRANCH_DOMAIN)
                || node.bytes.len() < CLOCK_PATRICIA_BRANCH_DOMAIN.len() + 2
            {
                return Err("clock Patricia branch domain mismatch".into());
            }
            let divergence = usize::from(node.bytes[CLOCK_PATRICIA_BRANCH_DOMAIN.len()]);
            let prefix_len = usize::from(node.bytes[CLOCK_PATRICIA_BRANCH_DOMAIN.len() + 1]);
            let header_len = CLOCK_PATRICIA_BRANCH_DOMAIN.len() + 2 + prefix_len;
            if divergence < start_depth
                || divergence >= 128
                || prefix_len != divergence.div_ceil(8)
                || node.bytes.len() != header_len + 144
            {
                return Err("clock Patricia branch framing mismatch".into());
            }
            let stored_prefix = &node.bytes[CLOCK_PATRICIA_BRANCH_DOMAIN.len() + 2..header_len];
            if divergence % 8 != 0
                && stored_prefix
                    .last()
                    .is_some_and(|byte| byte & ((1_u8 << (8 - divergence % 8)) - 1) != 0)
            {
                return Err("clock Patricia branch prefix is not canonically masked".into());
            }
            let left_ref = hex(&node.bytes[header_len..header_len + 32]);
            let left_hash: [u8; 32] = node.bytes[header_len + 32..header_len + 64]
                .try_into()
                .expect("left hash");
            let left_height = u64::from_be_bytes(
                node.bytes[header_len + 64..header_len + 72]
                    .try_into()
                    .expect("left height"),
            );
            let right_offset = header_len + 72;
            let right_ref = hex(&node.bytes[right_offset..right_offset + 32]);
            let right_hash: [u8; 32] = node.bytes[right_offset + 32..right_offset + 64]
                .try_into()
                .expect("right hash");
            let right_height = u64::from_be_bytes(
                node.bytes[right_offset + 64..right_offset + 72]
                    .try_into()
                    .expect("right height"),
            );
            let height = left_height.max(right_height);
            let mut semantic_hash = hash(&[
                &[1, u8::try_from(divergence).expect("depth")],
                &left_hash,
                &right_hash,
                &height.to_be_bytes(),
            ]);
            for depth in (start_depth..divergence).rev() {
                semantic_hash = if actor_bit(stored_prefix, depth) == 0 {
                    hash(&[
                        &[1, u8::try_from(depth).expect("depth")],
                        &semantic_hash,
                        &empty_clock_hash(depth + 1),
                        &height.to_be_bytes(),
                    ])
                } else {
                    hash(&[
                        &[1, u8::try_from(depth).expect("depth")],
                        &empty_clock_hash(depth + 1),
                        &semantic_hash,
                        &height.to_be_bytes(),
                    ])
                };
            }
            if semantic_hash != expected.hash || height != expected.height {
                return Err("clock Patricia branch summary mismatch".into());
            }
            let mut expected_prefix = query_actor[..prefix_len].to_vec();
            if divergence % 8 != 0 {
                *expected_prefix.last_mut().expect("prefix") &= 0xff << (8 - divergence % 8);
            }
            // A mismatch inside the compressed prefix proves absence after the
            // subtree summary has been verified; no child read is required.
            if stored_prefix != expected_prefix {
                break;
            }
            let take_right = actor_bit(&query_actor, divergence) == 1;
            current = Some(if take_right { right_ref } else { left_ref });
            expected = Tree {
                hash: if take_right { right_hash } else { left_hash },
                height: if take_right {
                    right_height
                } else {
                    left_height
                },
            };
            start_depth = divergence + 1;
        }
    }
    let writes = after
        .nodes
        .iter()
        .filter(|(root_hash, _)| !before.nodes.contains_key(*root_hash))
        .map(|(root_hash, node)| (root_hash.clone(), node.bytes.len()))
        .collect();
    Ok(ClockTransition {
        after,
        reads,
        writes,
    })
}

pub fn context_root(
    lineage: &FieldLineage,
    epoch: &str,
    leaves: &[ClockLeaf],
) -> Result<String, String> {
    let tree = clock_snapshot(leaves)?.root;
    Ok(format!(
        "cc1_{}",
        hex(&hash(&[
            &[3],
            b"convex-crdt-context/v1",
            &scope(lineage, epoch)?,
            &tree.hash,
            &tree.height.to_be_bytes(),
        ]))
    ))
}

fn decode_varint(input: &[u8], offset: &mut usize) -> Result<usize, String> {
    let mut result = 0usize;
    for index in 0..5 {
        let byte = *input.get(*offset).ok_or("truncated varint")?;
        *offset += 1;
        result |= usize::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            if index > 0 && byte == 0 {
                return Err("noncanonical varint".to_owned());
            }
            return Ok(result);
        }
    }
    Err("varint overflow".to_owned())
}

fn settlement_payload(settlement: &Settlement) -> Result<Vec<u8>, String> {
    let mut output = decode_hex(&settlement.outer_owner_hex)?;
    output.extend_from_slice(&u64_value(&settlement.causal_height)?.to_be_bytes());
    output.extend_from_slice(&decode_hex(&settlement.author_context_root_hex)?);
    output.extend_from_slice(&settlement.canonical_group_length.to_be_bytes());
    output.extend_from_slice(&decode_hex(&settlement.group_fingerprint_hex)?);
    output.push(if settlement.disposition == Disposition::Applied {
        0
    } else {
        5
    });
    match (&settlement.disposition, settlement.applied_kind.as_deref()) {
        (Disposition::Applied, Some("ordinary")) => output.push(0),
        (Disposition::InvalidGroup, None) => {}
        _ => return Err("settlement applied-kind mismatch".to_owned()),
    }
    if hex(&output) != settlement.fact_payload_hex {
        return Err("settlement fact payload mismatch".to_owned());
    }
    Ok(output)
}

fn priority_key(group_id_hex: &str, causal_height: &str) -> Result<String, String> {
    let mut output = u64_value(causal_height)?.to_be_bytes().to_vec();
    output.extend_from_slice(&decode_hex(group_id_hex)?);
    output.push(0);
    Ok(hex(&output))
}

fn decode_capsule(
    lineage: &FieldLineage,
    epoch: &str,
    member: &Member,
) -> Result<(usize, usize, Vec<RegisterFact>), String> {
    let input = decode_hex(&member.capsule.bytes_hex)?;
    if member.capsule.family != "capsule"
        || member.capsule.codec != 1
        || member.capsule.canonical_length != input.len()
    {
        return Err("capsule reference mismatch".to_owned());
    }
    let length = u32_bytes(input.len());
    let computed = hash(&[
        b"convex-crdt/node-content/v1\0",
        &[5],
        &1u16.to_be_bytes(),
        &length,
        &input,
    ]);
    if hex(&computed) != member.capsule.root_hash {
        return Err("capsule digest mismatch".to_owned());
    }
    let mut prefix = b"convex-crdt/normalized-capsule/v1\0".to_vec();
    prefix.extend_from_slice(&scope(lineage, epoch)?);
    prefix.extend_from_slice(&decode_hex(&member.group_id_hex)?);
    if !input.starts_with(&prefix) {
        return Err("capsule scope mismatch".to_owned());
    }
    let mut offset = prefix.len();
    let delta = *input.get(offset).ok_or("missing delta")?;
    offset += 1;
    settlement_payload(&member.settlement)?;
    if member.settlement.disposition == Disposition::InvalidGroup {
        if delta != 0 || offset != input.len() {
            return Err("rejected capsule is not empty".to_owned());
        }
        return Ok((0, input.len(), Vec::new()));
    }
    if delta != 1 {
        return Err("applied proof capsule is not ordinary".to_owned());
    }
    let count = decode_varint(&input, &mut offset)?;
    if count == 0 || count > 256 {
        return Err("capsule frame count".to_owned());
    }
    let mut register_facts = Vec::new();
    for _ in 0..count {
        let length = decode_varint(&input, &mut offset)?;
        let end = offset.checked_add(length).ok_or("record overflow")?;
        if end > input.len() {
            return Err("truncated capsule record".to_owned());
        }
        let tag = *input.get(offset).ok_or("missing record tag")?;
        offset += 1;
        if tag == 0x80 {
            if offset != end {
                return Err("noEffect trailing bytes".to_owned());
            }
            continue;
        }
        if tag != 0x82 || input.get(offset) != Some(&0) {
            return Err("proof capsule record unsupported".to_owned());
        }
        offset += 1;
        let value_start = offset;
        if input.get(offset) != Some(&3) {
            return Err("register value must be string".to_owned());
        }
        offset += 1;
        let string_length = decode_varint(&input, &mut offset)?;
        offset = offset
            .checked_add(string_length)
            .filter(|value| *value <= end)
            .ok_or("truncated registerCandidate string")?;
        if offset != end {
            return Err("register record length mismatch".to_owned());
        }
        register_facts.push(RegisterFact {
            semantic_key_hex: "00".to_owned(),
            priority_key_hex: priority_key(&member.group_id_hex, &member.settlement.causal_height)?,
            flags: 0,
            payload_hex: hex(&input[value_start..end]),
        });
    }
    if offset != input.len() {
        return Err("capsule trailing bytes".to_owned());
    }
    Ok((count, input.len(), register_facts))
}

fn entry_digest(lineage: &FieldLineage, epoch: &str, entry: &FeedEntry) -> Result<String, String> {
    let mut bytes = b"convex-crdt/feed-entry/v1\0".to_vec();
    bytes.extend_from_slice(&scope(lineage, epoch)?);
    bytes.extend_from_slice(&commit_ts_value(&entry.committed_at)?.to_be_bytes());
    bytes.extend_from_slice(&decode_hex(&entry.outer_owner_hex)?);
    bytes.extend_from_slice(&u16_bytes(entry.members.len()));
    for member in &entry.members {
        bytes.extend_from_slice(&decode_hex(&member.group_id_hex)?);
        bytes.push(if member.settlement.disposition == Disposition::Applied {
            0
        } else {
            5
        });
        bytes.extend_from_slice(&decode_hex(&member.capsule.root_hash)?);
    }
    Ok(hex(&hash(&[&bytes])))
}

pub fn execute_receipt_case(
    case: &ReceiptCase,
    limits: ReceiptLimits,
) -> Result<(Vec<AttemptTrace>, FinalPrefix), String> {
    execute_receipt_case_with_mutant(case, limits, None)
}

pub fn execute_receipt_case_with_mutant(
    case: &ReceiptCase,
    limits: ReceiptLimits,
    mutant: Option<ReceiptClockMutant>,
) -> Result<(Vec<AttemptTrace>, FinalPrefix), String> {
    if context_root(&case.lineage, &case.epoch, &case.initial.clock_leaves)?
        != case.initial.context_root
    {
        return Err("initial context mismatch".to_owned());
    }
    if let Some(through) = &case.initial.through_commit_ts {
        commit_ts_value(through)?;
    }
    for entry in &case.feed {
        commit_ts_value(&entry.committed_at)?;
    }
    let mut confirmed = case.initial.clone();
    let mut confirmed_facts = case.initial_register_facts.clone();
    let mut traces = Vec::new();
    for attempt in &case.attempts {
        let claim = case.claims.get(&attempt.claim).ok_or("unknown claim")?;
        if confirmed.through_commit_ts.as_ref().is_some_and(|through| {
            commit_ts_value(&claim.upper_commit_ts) <= commit_ts_value(through)
        }) {
            traces.push(AttemptTrace {
                outcome: Outcome::Duplicate,
                documents_read: 1,
                documents_written: 0,
                canonical_bytes_decoded: 0,
                records_decoded: 0,
                immutable_clock_nodes_read: 0,
                immutable_clock_nodes_written: 0,
            });
            continue;
        }
        let upper = commit_ts_value(&claim.upper_commit_ts)?;
        let lower = confirmed
            .through_commit_ts
            .as_ref()
            .map(|value| commit_ts_value(value))
            .transpose()?;
        let entries = case
            .feed
            .iter()
            .filter(|entry| {
                let commit = commit_ts_value(&entry.committed_at).expect("validated fixture");
                lower.is_none_or(|value| commit > value) && commit <= upper
            })
            .collect::<Vec<_>>();
        let member_count = entries
            .iter()
            .map(|entry| entry.members.len())
            .sum::<usize>();
        if entries.len() > limits.feed_entries_per_receipt
            || member_count > limits.feed_members_per_receipt
        {
            return Err("receipt bound".to_owned());
        }
        let mut valid = attempt.fault != Fault::ClaimCount;
        let mut decoded_bytes = 0;
        let mut records = 0;
        let mut applied_actors = BTreeSet::new();
        let before_leaves = confirmed.clock_leaves.clone();
        let mut leaves = before_leaves.clone();
        let mut attempt_facts = confirmed_facts.clone();
        let mut read_accesses = vec!["prefix".to_owned()];
        let mut state_artifacts_written = 0;
        let mut folded_state_root = confirmed.state_root.clone();
        let mut folded_directory_root = confirmed.page_directory_root.clone();
        let folded_order_directory_root = confirmed.order_directory_root.clone();
        let mut prefix_digest = decode_hex(&confirmed.prefix_digest)?;
        for (entry_index, entry) in entries.iter().enumerate() {
            read_accesses.push(format!("feed:{}", entry.committed_at));
            valid &= entry_digest(&case.lineage, &case.epoch, entry)? == entry.entry_digest;
            valid &= claim
                .entries
                .get(entry_index)
                .is_some_and(|value| value.entry_digest == entry.entry_digest);
            for (member_index, member) in entry.members.iter().enumerate() {
                read_accesses.push(format!("settlement:{}", member.group_id_hex));
                read_accesses.push(format!("capsule:{}", member.capsule.root_hash));
                valid &= member.settlement.outer_owner_hex == entry.outer_owner_hex;
                let (member_records, member_bytes, register_facts) =
                    decode_capsule(&case.lineage, &case.epoch, member)?;
                records += member_records;
                decoded_bytes += member_bytes;
                valid &= claim.entries.get(entry_index).is_some_and(|claim_entry| {
                    claim_entry.capsule_digests.get(member_index) == Some(&member.capsule.root_hash)
                });
                if member.settlement.disposition == Disposition::Applied {
                    let group = decode_hex(&member.group_id_hex)?;
                    let actor = hex(&group[..16]);
                    applied_actors.insert(actor.clone());
                    let counter = u64::from_be_bytes(group[16..24].try_into().unwrap());
                    if let Some(leaf) = leaves.iter_mut().find(|leaf| leaf.actor == actor) {
                        leaf.counter = counter.to_string();
                        leaf.height = member.settlement.causal_height.clone();
                    } else {
                        leaves.push(ClockLeaf {
                            actor,
                            counter: counter.to_string(),
                            height: member.settlement.causal_height.clone(),
                        });
                    }
                    attempt_facts.extend(register_facts);
                }
            }
            prefix_digest = hash(&[
                b"convex-crdt/feed-prefix/step/v1\0",
                &prefix_digest,
                &decode_hex(&entry.entry_digest)?,
            ])
            .to_vec();
        }
        let ClockTransition {
            after: mut clock,
            reads: clock_reads,
            writes: mut clock_writes,
        } = clock_transition(
            &before_leaves,
            &leaves,
            &applied_actors,
            mutant == Some(ReceiptClockMutant::CorruptClockPath),
        )?;
        if mutant == Some(ReceiptClockMutant::CorruptClockPath) {
            if let Some(root_hash) = clock_writes.keys().next() {
                let node = clock
                    .nodes
                    .get_mut(root_hash)
                    .ok_or("clock write node missing")?;
                let last = node.bytes.len() - 1;
                node.bytes[last] ^= 1;
            }
        }
        if mutant == Some(ReceiptClockMutant::FullClockRebuild) {
            clock_writes = clock
                .nodes
                .iter()
                .map(|(root_hash, node)| (root_hash.clone(), node.bytes.len()))
                .collect();
        } else if matches!(
            mutant,
            Some(
                ReceiptClockMutant::SyntheticClockWriteLabels
                    | ReceiptClockMutant::SemanticHashWorkAsPhysicalWrites
            )
        ) {
            let count = if mutant == Some(ReceiptClockMutant::SemanticHashWorkAsPhysicalWrites) {
                129
            } else {
                clock_writes.len()
            };
            let lengths = clock_writes.into_values().collect::<Vec<_>>();
            clock_writes = lengths
                .iter()
                .copied()
                .cycle()
                .take(count)
                .enumerate()
                .map(|(index, length)| (format!("synthetic-{index}"), length))
                .collect();
        }
        for root_hash in clock_writes.keys() {
            let node = clock.nodes.get(root_hash).ok_or_else(|| {
                "clock writes must be content-addressed canonical nodes".to_owned()
            })?;
            if clock_node_ref(&node.bytes) != *root_hash {
                return Err("clock writes must be content-addressed canonical nodes".to_owned());
            }
        }
        let context = format!(
            "cc1_{}",
            hex(&hash(&[
                &[3],
                b"convex-crdt-context/v1",
                &scope(&case.lineage, &case.epoch)?,
                &clock.root.hash,
                &clock.root.height.to_be_bytes(),
            ]))
        );
        if attempt_facts.len() != confirmed_facts.len() {
            read_accesses.extend(
                [
                    "state-root",
                    "directory-root",
                    "register-history-tree",
                    "register-history-leaf",
                ]
                .into_iter()
                .map(str::to_owned),
            );
            let page_lineage = match &case.lineage {
                FieldLineage::Final {
                    table,
                    hosted_row_id,
                    field,
                } => PageFieldLineage::Final {
                    table: table.clone(),
                    hosted_row_id: hosted_row_id.clone(),
                    field: field.clone(),
                },
                FieldLineage::Provisional { digest_hex } => PageFieldLineage::Provisional {
                    digest_hex: digest_hex.clone(),
                },
            };
            let folded =
                derive_register_state(page_lineage, case.epoch.clone(), attempt_facts.clone())?;
            folded_state_root = NodeRef {
                family: folded.state_root.family,
                codec: folded.state_root.codec,
                canonical_length: folded.state_root.canonical_length,
                root_hash: folded.state_root.root_hash,
            };
            folded_directory_root = NodeRef {
                family: folded.directory_root.family,
                codec: folded.directory_root.codec,
                canonical_length: folded.directory_root.canonical_length,
                root_hash: folded.directory_root.root_hash,
            };
            state_artifacts_written =
                folded.history.len() + folded.projection.len() + folded.directory_nodes.len() + 2;
        }
        valid &= claim.page_entry_count == entries.len();
        valid &= claim.entries.len() == entries.len();
        valid &= u64_value(&claim.result.entry_count)?
            == u64_value(&confirmed.entry_count)? + u64::try_from(entries.len()).unwrap();
        valid &= claim.result.prefix_digest == hex(&prefix_digest);
        valid &= claim.result.context_root == context;
        valid &= claim.result.state_root == folded_state_root;
        valid &= claim.result.page_directory_root == folded_directory_root;
        valid &= claim.result.order_directory_root == folded_order_directory_root;
        valid &= decoded_bytes <= limits.decoded_capsule_bytes_per_receipt;
        valid &= applied_actors.len() <= limits.applied_actors_per_receipt;
        valid &= clock_writes.len() <= limits.clock_patricia_nodes_per_receipt;
        valid &= applied_actors
            .len()
            .checked_mul(129)
            .ok_or("clock hash work overflow")?
            <= limits.clock_semantic_hash_work_per_receipt;
        let base = AttemptTrace {
            outcome: Outcome::ClaimMismatch,
            documents_read: read_accesses.len() + clock_reads.len(),
            documents_written: 0,
            canonical_bytes_decoded: decoded_bytes,
            records_decoded: records,
            immutable_clock_nodes_read: clock_reads.len(),
            immutable_clock_nodes_written: clock_writes.len(),
        };
        let publication_writes = std::iter::once("confirmed-prefix".to_owned())
            .chain(
                clock_writes
                    .keys()
                    .map(|root_hash| format!("clock-node:{root_hash}")),
            )
            .chain((0..state_artifacts_written).map(|index| format!("state-artifact:{index}")))
            .collect::<Vec<_>>();
        if !valid {
            traces.push(base);
            continue;
        }
        if attempt.fault == Fault::BeforePublication {
            traces.push(AttemptTrace {
                outcome: Outcome::CrashedBeforePublication,
                ..base
            });
            continue;
        }
        confirmed = Prefix {
            through_commit_ts: Some(claim.upper_commit_ts.clone()),
            entry_count: claim.result.entry_count.clone(),
            prefix_digest: claim.result.prefix_digest.clone(),
            clock_leaves: leaves,
            context_root: context,
            state_root: folded_state_root,
            page_directory_root: folded_directory_root,
            order_directory_root: folded_order_directory_root,
        };
        confirmed_facts = attempt_facts;
        traces.push(AttemptTrace {
            outcome: if attempt.fault == Fault::AfterPublicationResponseLost {
                Outcome::LostResponse
            } else {
                Outcome::Advanced
            },
            documents_written: publication_writes.len(),
            ..base
        });
    }
    let final_prefix = FinalPrefix {
        through_commit_ts: confirmed.through_commit_ts.ok_or("missing final commit")?,
        entry_count: confirmed.entry_count,
        prefix_digest: confirmed.prefix_digest,
        context_root: confirmed.context_root,
    };
    Ok((traces, final_prefix))
}

fn field_label(field: &FieldAddress) -> String {
    format!("{}/{}/{}", field.table, field.row_id, field.field)
}

fn app_row(field: &FieldAddress) -> String {
    format!("appRow:{}/{}", field.table, field.row_id)
}

fn clock_label(field: &FieldAddress, epoch: &str) -> String {
    format!("{}:{epoch}", field_label(field))
}

fn occ_trace(
    transaction: &OccTransaction,
    mutant: Option<OccClockMutant>,
) -> Result<OccTrace, String> {
    let mut reads = BTreeSet::new();
    let mut writes = BTreeSet::new();
    let mut feeds = BTreeSet::new();
    let mut clock_reads = BTreeSet::new();
    let mut clock_writes = BTreeMap::new();
    let mut clocks = BTreeMap::new();
    let mut persisted_clock_nodes = BTreeMap::new();
    for clock in &transaction.initial_clocks {
        let label = clock_label(&clock.field, &clock.epoch);
        if clocks.insert(label, clock.leaves.clone()).is_some() {
            return Err("duplicate initial OCC clock".to_owned());
        }
        persisted_clock_nodes.extend(clock_snapshot(&clock.leaves)?.nodes);
    }
    for (index, call) in transaction.calls.iter().enumerate() {
        let field = match call {
            OccCall::Admission { field, .. }
            | OccCall::Restore { field, .. }
            | OccCall::Checkpoint { field, .. } => field,
        };
        let label = field_label(field);
        reads.insert(app_row(field));
        reads.insert(format!("fieldLifecycle:{label}"));
        match call {
            OccCall::Admission {
                epoch,
                actor,
                counter,
                height,
                replica,
                group,
                plain_row_write,
                ..
            } => {
                if decode_hex(actor)?.len() != 16 {
                    return Err("OCC actor must be 16 bytes".to_owned());
                }
                let clock_key = clock_label(field, epoch);
                let before = clocks.get(&clock_key).cloned().unwrap_or_default();
                let existing = before.iter().find(|leaf| leaf.actor == *actor);
                let expected_counter = existing.map_or(1, |leaf| {
                    u64_value(&leaf.counter)
                        .expect("parsed OCC counter")
                        .checked_add(1)
                        .expect("OCC counter overflow")
                });
                let maximum_height = before
                    .iter()
                    .map(|leaf| u64_value(&leaf.height))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .max()
                    .unwrap_or(0);
                if u64_value(counter)? != expected_counter
                    || u64_value(height)?
                        != maximum_height.checked_add(1).ok_or("height overflow")?
                {
                    return Err(
                        "OCC admission clock transition is not literal and contiguous".to_owned(),
                    );
                }
                let mut after = before.clone();
                if let Some(target) = after.iter_mut().find(|leaf| leaf.actor == *actor) {
                    target.counter.clone_from(counter);
                    target.height.clone_from(height);
                } else {
                    after.push(ClockLeaf {
                        actor: actor.clone(),
                        counter: counter.clone(),
                        height: height.clone(),
                    });
                }
                let transition =
                    clock_transition(&before, &after, &BTreeSet::from([actor.clone()]), false)?;
                clock_reads.extend(transition.reads);
                let candidate_writes = if mutant == Some(OccClockMutant::SyntheticClockWriteFormula)
                {
                    (0..129)
                        .map(|depth| {
                            (
                                format!("synthetic-{}-{index}-{depth}", transaction.id),
                                ClockNode { bytes: Vec::new() },
                            )
                        })
                        .collect::<Vec<_>>()
                } else {
                    transition
                        .after
                        .nodes
                        .into_iter()
                        .filter(|(root_hash, _)| !persisted_clock_nodes.contains_key(root_hash))
                        .collect::<Vec<_>>()
                };
                for (root_hash, node) in candidate_writes {
                    if root_hash.len() != 64 || clock_node_ref(&node.bytes) != root_hash {
                        return Err(
                            "OCC clock writes must be content-addressed canonical nodes".to_owned()
                        );
                    }
                    clock_writes.insert(root_hash.clone(), node.clone());
                    persisted_clock_nodes.insert(root_hash, node);
                }
                clocks.insert(clock_key, after);
                reads.insert(format!("actorGuard:{label}:{epoch}:{actor}"));
                reads.insert(format!("settlement:{label}:{group}"));
                reads.insert(format!("contextPublication:{label}:{epoch}:{group}:author"));
                writes.insert(format!("actorGuard:{label}:{epoch}:{actor}"));
                writes.insert(format!("settlement:{label}:{group}"));
                writes.insert(format!("capsule:{}:{index}", transaction.id));
                writes.insert(format!("contextPublication:{label}:{epoch}:{group}:result"));
                writes.insert(format!("replicaField:{label}:{epoch}:{replica}"));
                writes.insert(format!("replicaAhead:{label}:{epoch}:{replica}:{group}"));
                let feed = format!("feed:{}:{label}:{epoch}", transaction.id);
                writes.insert(feed.clone());
                feeds.insert(feed);
                if *plain_row_write {
                    writes.insert(app_row(field));
                }
            }
            OccCall::Restore {
                from_epoch,
                to_epoch,
                ..
            } => {
                reads.insert(format!("epochOwner:{label}:{from_epoch}"));
                writes.insert(app_row(field));
                writes.insert(format!("fieldLifecycle:{label}"));
                writes.insert(format!("originOwner:{label}:{to_epoch}"));
            }
            OccCall::Checkpoint { epoch, replica, .. } => {
                reads.insert(format!("replicaField:{label}:{epoch}:{replica}"));
                writes.insert(format!("replicaField:{label}:{epoch}:{replica}"));
                writes.insert(format!("checkpoint:{}:{label}:{epoch}", transaction.id));
            }
        }
    }
    Ok(OccTrace {
        id: transaction.id.clone(),
        read_keys: reads.into_iter().collect(),
        write_keys: writes.iter().cloned().collect(),
        feed_writes: feeds.into_iter().collect(),
        immutable_clock_node_read_keys: clock_reads.iter().cloned().collect(),
        immutable_clock_node_write_keys: clock_writes.keys().cloned().collect(),
        immutable_clock_nodes_read: clock_reads.len(),
        immutable_clock_nodes_written: clock_writes.len(),
        documents_written: writes.len() + clock_writes.len(),
    })
}

pub fn execute_occ_cases(
    cases: &OccCases,
    mutant: Option<OccClockMutant>,
) -> Result<(Vec<OccTrace>, Vec<Vec<String>>), String> {
    if cases.clock_node_hash_work_per_applied_member_upper_bound != 129
        || cases.maximum_clock_node_hash_work_per_receipt
            != cases.clock_node_hash_work_per_applied_member_upper_bound
                * cases.maximum_receipt_applied_actors
    {
        return Err("clock hash-work bound mismatch".to_owned());
    }
    let traces = cases
        .transactions
        .iter()
        .map(|transaction| occ_trace(transaction, mutant))
        .collect::<Result<Vec<_>, _>>()?;
    let by_id = traces
        .iter()
        .map(|trace| (trace.id.as_str(), trace))
        .collect::<BTreeMap<_, _>>();
    let conflicts = cases
        .comparisons
        .iter()
        .map(|comparison| {
            let left = by_id.get(comparison.left.as_str()).ok_or("unknown left")?;
            let right = by_id
                .get(comparison.right.as_str())
                .ok_or("unknown right")?;
            let left_reads = left.read_keys.iter().collect::<BTreeSet<_>>();
            let left_writes = left.write_keys.iter().collect::<BTreeSet<_>>();
            let right_reads = right.read_keys.iter().collect::<BTreeSet<_>>();
            let right_writes = right.write_keys.iter().collect::<BTreeSet<_>>();
            Ok(left_writes
                .union(&right_writes)
                .filter(|key| {
                    (left_writes.contains(*key)
                        && (right_reads.contains(*key) || right_writes.contains(*key)))
                        || (right_writes.contains(*key)
                            && (left_reads.contains(*key) || left_writes.contains(*key)))
                })
                .map(|key| (*key).clone())
                .collect())
        })
        .collect::<Result<Vec<Vec<String>>, String>>()?;
    Ok((traces, conflicts))
}
