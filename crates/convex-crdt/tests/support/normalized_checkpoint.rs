// Exhaustive, test-only semantic subjects favor one-to-one protocol arms and local walkers.
#![allow(
    clippy::assigning_clones,
    clippy::items_after_statements,
    clippy::needless_pass_by_value,
    clippy::semicolon_if_nothing_returned,
    clippy::too_many_lines,
    clippy::unused_self
)]

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, ContainerOwner, Group, MarkBoundaryAffinity,
    Operation, Scenario, TextMarkAffinity,
};
use num_bigint::BigInt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const FIXTURE_FORMAT: &str = "convex-crdt-normalized-checkpoint-candidate/v3";
const CHECKPOINT_FORMAT: &str = "convex-crdt-normalized-checkpoint-logical/v3";
const GROUP_FINGERPRINT_DOMAIN: &[u8] = b"convex-crdt/group-fingerprint/v1\0";
const CONTEXT_DOMAIN: &[u8] = b"convex-crdt-context/v1";

mod decimal_u64 {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's with-module serializer contract passes the field by reference"
    )]
    pub(super) fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value != "0" && value.starts_with('0') {
            return Err(D::Error::custom("causal height must be a canonical u64"));
        }
        value
            .parse::<u64>()
            .map_err(|_| D::Error::custom("causal height must be a canonical u64"))
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Fixture {
    pub format: String,
    pub lineage: String,
    pub name: String,
    pub scenario: Scenario,
    pub prefix_deliveries: Vec<Vec<String>>,
    pub roots: Roots,
    pub suffixes: Vec<Suffix>,
    pub restore_flow: RestoreFlow,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Suffix {
    pub name: String,
    pub delivery: Vec<String>,
    pub expected: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreFlow {
    pub before_restore: Vec<String>,
    pub revision: String,
    pub next_epoch: String,
    pub after_restore: Vec<String>,
    pub stale: String,
    pub expected: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Roots {
    pub replicas: Vec<ReplicaRoot>,
    pub anchors: Vec<AnchorRoot>,
    pub revisions: Vec<RevisionRoot>,
    pub restore_origin: Option<RestoreOrigin>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReplicaRoot {
    replica: String,
    epoch: String,
    frontier: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnchorRoot {
    pub id: String,
    pub kind: AnchorKind,
    pub token: String,
    side: AnchorSide,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AnchorKind {
    Sequence,
    Text,
    Tree,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum AnchorSide {
    Before,
    After,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RevisionRoot {
    pub id: String,
    pub epoch: String,
    pub frontier: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreOrigin {
    revision: String,
    frontier: Vec<String>,
    #[serde(with = "decimal_u64")]
    max_height: u64,
}

fn canonical_u64(value: &str) -> bool {
    (value == "0"
        || value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_digit() && byte != b'0'))
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value.parse::<u64>().is_ok()
}

fn canonical_strings(values: &[String]) -> bool {
    values
        .windows(2)
        .all(|pair| pair[0].as_bytes() < pair[1].as_bytes())
}

fn canonical_names<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    let values = values.into_iter().collect::<Vec<_>>();
    values
        .windows(2)
        .all(|pair| pair[0].as_bytes() < pair[1].as_bytes())
}

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

fn actor_clock_key(actor_id: &str) -> [u8; 16] {
    if actor_id.len() == 32
        && actor_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && actor_id.bytes().any(|byte| byte != b'0')
    {
        return u128::from_str_radix(actor_id, 16)
            .expect("validated actor")
            .to_be_bytes();
    }
    let input = format!("convex-crdt/logical-actor/v1\0{actor_id}");
    let hash = Sha256::digest(input.as_bytes());
    hash[..16].try_into().expect("SHA-256 prefix")
}

#[derive(Clone)]
struct ContextEntry {
    actor: [u8; 16],
    counter: u64,
    height: u64,
}

fn actor_bit(actor: &[u8; 16], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

fn empty_context_hash(depth: usize) -> [u8; 32] {
    digest(&[&[2, depth as u8]])
}

fn context_trie_hash(entries: &[ContextEntry], depth: usize) -> ([u8; 32], u64) {
    if entries.is_empty() {
        return (empty_context_hash(depth), 0);
    }
    if depth == 128 {
        let entry = &entries[0];
        return (
            digest(&[
                &[0],
                &entry.actor,
                &entry.counter.to_be_bytes(),
                &entry.height.to_be_bytes(),
            ]),
            entry.height,
        );
    }
    let split = entries.partition_point(|entry| actor_bit(&entry.actor, depth) == 0);
    let (left, left_height) = context_trie_hash(&entries[..split], depth + 1);
    let (right, right_height) = context_trie_hash(&entries[split..], depth + 1);
    let maximum = left_height.max(right_height);
    (
        digest(&[&[1, depth as u8], &left, &right, &maximum.to_be_bytes()]),
        maximum,
    )
}

fn causal_context_root(
    lineage: &str,
    epoch: &str,
    actors: &[ContextActor],
) -> Result<String, String> {
    let mut entries = actors
        .iter()
        .map(|actor| {
            Ok(ContextEntry {
                actor: actor_clock_key(&actor.actor_id),
                counter: actor
                    .through_counter
                    .parse()
                    .map_err(|_| "context counter is invalid".to_owned())?,
                height: actor.terminal_height,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    entries.sort_by_key(|entry| entry.actor);
    if entries
        .windows(2)
        .any(|pair| pair[0].actor == pair[1].actor)
    {
        return Err("context actor key is duplicated".to_owned());
    }
    let (clock_root, maximum) = context_trie_hash(&entries, 0);
    let mut lineage_body = Vec::new();
    for part in ["fixture", lineage, "value"] {
        lineage_body.extend_from_slice(&(part.len() as u32).to_be_bytes());
        lineage_body.extend_from_slice(part.as_bytes());
    }
    let lineage_key = digest(&[
        b"convex-crdt/field-lineage-key/v1\0",
        &[0],
        &(lineage_body.len() as u32).to_be_bytes(),
        &lineage_body,
    ]);
    let epoch: u64 = epoch
        .parse()
        .map_err(|_| "context epoch is invalid".to_owned())?;
    let root = digest(&[
        &[3],
        CONTEXT_DOMAIN,
        &lineage_key,
        &epoch.to_be_bytes(),
        &clock_root,
        &maximum.to_be_bytes(),
    ]);
    Ok(format!("cc1_{}", hex_bytes(&root)))
}

fn derive_causal_context(
    lineage: &str,
    epoch: &str,
    settlements: impl IntoIterator<Item = Settlement>,
) -> CausalContext {
    let mut actors = BTreeMap::<[u8; 16], ContextActor>::new();
    for settlement in settlements {
        if settlement.outcome != SettlementOutcome::Applied || settlement.lineage != lineage {
            continue;
        }
        let counter = settlement
            .id
            .rsplit_once(':')
            .expect("validated settlement")
            .1;
        let key = actor_clock_key(&settlement.actor_id);
        let replace = actors.get(&key).is_none_or(|prior| {
            counter.parse::<u64>().expect("canonical counter")
                > prior
                    .through_counter
                    .parse::<u64>()
                    .expect("canonical counter")
        });
        if replace {
            actors.insert(
                key,
                ContextActor {
                    actor_id: settlement.actor_id,
                    through_counter: counter.to_owned(),
                    terminal_height: settlement.height,
                },
            );
        }
    }
    let actors = actors.into_values().collect::<Vec<_>>();
    let max_height = actors
        .iter()
        .map(|actor| actor.terminal_height)
        .max()
        .unwrap_or(0);
    let root = causal_context_root(lineage, epoch, &actors).expect("derived context");
    CausalContext {
        root,
        lineage: lineage.to_owned(),
        epoch: epoch.to_owned(),
        actors,
        max_height,
    }
}

fn normalized_digest<T: Serialize>(value: &T) -> String {
    format!(
        "nc1_{}",
        hex_bytes(&Sha256::digest(
            serde_json::to_vec(value).expect("canonical normalized value")
        ))
    )
}

fn validate_roots(roots: &Roots, initial: bool) -> Result<(), String> {
    if roots
        .replicas
        .iter()
        .any(|root| root.replica.is_empty() || !canonical_u64(&root.epoch))
        || roots
            .revisions
            .iter()
            .any(|root| root.id.is_empty() || !canonical_u64(&root.epoch))
        || roots
            .anchors
            .iter()
            .any(|root| root.id.is_empty() || root.token.is_empty())
    {
        return Err("root contains a noncanonical u64 or empty identity".to_owned());
    }
    if !canonical_names(roots.replicas.iter().map(|root| root.replica.as_str()))
        || !canonical_names(roots.anchors.iter().map(|root| root.id.as_str()))
        || !canonical_names(roots.revisions.iter().map(|root| root.id.as_str()))
        || roots
            .replicas
            .iter()
            .any(|root| !canonical_strings(&root.frontier))
        || roots
            .revisions
            .iter()
            .any(|root| !canonical_strings(&root.frontier))
        || roots
            .restore_origin
            .as_ref()
            .is_some_and(|root| root.revision.is_empty() || !canonical_strings(&root.frontier))
    {
        return Err("roots must be canonically sorted and unique".to_owned());
    }
    if initial && roots.restore_origin.is_some() {
        return Err("initial restore origin must be null".to_owned());
    }
    Ok(())
}
impl Fixture {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, String> {
        let fixture: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if fixture.format != FIXTURE_FORMAT || fixture.lineage.is_empty() || fixture.name.is_empty()
        {
            return Err("unsupported research fixture".to_owned());
        }
        fixture
            .scenario
            .validate()
            .map_err(|error| error.to_string())?;
        validate_roots(&fixture.roots, true)?;
        if fixture.prefix_deliveries.len() < 2 || !canonical_u64(&fixture.restore_flow.next_epoch) {
            return Err("fixture prefix or restore metadata is invalid".to_owned());
        }
        let known: BTreeSet<_> = fixture
            .scenario
            .groups
            .iter()
            .map(|group| group.id.as_str())
            .collect();
        for delivery in fixture
            .prefix_deliveries
            .iter()
            .chain(fixture.suffixes.iter().map(|suffix| &suffix.delivery))
            .chain(std::iter::once(&fixture.restore_flow.before_restore))
            .chain(std::iter::once(&fixture.restore_flow.after_restore))
        {
            if delivery.iter().any(|id| !known.contains(id.as_str())) {
                return Err("delivery names unknown group".to_owned());
            }
        }
        if !known.contains(fixture.restore_flow.stale.as_str())
            || !fixture
                .roots
                .revisions
                .iter()
                .any(|root| root.id == fixture.restore_flow.revision)
        {
            return Err("restore names unknown identity".to_owned());
        }
        Ok(fixture)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Priority {
    #[serde(with = "decimal_u64")]
    height: u64,
    actor_id: String,
    counter: String,
    ordinal: u8,
}
fn compare_priority(left: &Priority, right: &Priority) -> Ordering {
    left.height
        .cmp(&right.height)
        .then_with(|| left.actor_id.as_bytes().cmp(right.actor_id.as_bytes()))
        .then_with(|| {
            left.counter
                .parse::<u64>()
                .expect("decoded")
                .cmp(&right.counter.parse::<u64>().expect("decoded"))
        })
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SettlementKind {
    Ordinary,
    Visibility,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SettlementOutcome {
    Applied,
    Rejected,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RejectionCode {
    StaleEpoch,
    LimitExceeded,
}
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Settlement {
    id: String,
    lineage: String,
    actor_id: String,
    fingerprint: String,
    epoch: String,
    context_root: String,
    #[serde(skip)]
    dependency_group_ids: Vec<String>,
    #[serde(with = "decimal_u64")]
    height: u64,
    kind: SettlementKind,
    outcome: SettlementOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<RejectionCode>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContextActor {
    actor_id: String,
    through_counter: String,
    #[serde(with = "decimal_u64")]
    terminal_height: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CausalContext {
    root: String,
    lineage: String,
    epoch: String,
    actors: Vec<ContextActor>,
    #[serde(with = "decimal_u64")]
    max_height: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NormalizedReplicaRoot {
    replica: String,
    epoch: String,
    context_root: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NormalizedRevisionRoot {
    id: String,
    epoch: String,
    context_root: String,
    semantic_root: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NormalizedRestoreOrigin {
    revision: String,
    context_root: String,
    semantic_root: String,
    #[serde(with = "decimal_u64")]
    max_height: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NormalizedRoots {
    replicas: Vec<NormalizedReplicaRoot>,
    anchors: Vec<AnchorRoot>,
    revisions: Vec<NormalizedRevisionRoot>,
    restore_origin: Option<NormalizedRestoreOrigin>,
}

macro_rules! fact {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub(crate) struct $name { $( $field: $ty, )* }
    };
}
fact!(VisibilityFact {
    contributor: String,
    priority: Priority,
    operation: String,
    group_id: String,
    visible: bool
});
fact!(ContainerFact {
    contributor: String,
    operation: String,
    kind: ContainerKind,
    owner_operation: String
});
fact!(ValueFact {
    contributor: String,
    priority: Priority,
    operation: String,
    container_id: String,
    value: CanonicalValue
});
fact!(CountFact {
    contributor: String,
    operation: String,
    container_id: String,
    delta: String
});
fact!(SetAddFact {
    contributor: String,
    operation: String,
    container_id: String,
    value: CanonicalValue
});
fact!(RetractionFact { contributor:String, operation:String, container_id:String, subject:String, covers:Vec<String> });
fact!(MapAssignFact {
    contributor: String,
    priority: Priority,
    operation: String,
    container_id: String,
    key: String,
    value: CanonicalValue
});
fact!(SequenceValueFact {
    contributor: String,
    operation: String,
    container_id: String,
    element_id: String,
    value: CanonicalValue
});
fact!(SequencePlacementFact { contributor:String, priority:Priority, operation:String, container_id:String, element_id:String, after_position_id:Option<String> });
fact!(SequenceRetractFact {
    contributor: String,
    operation: String,
    container_id: String,
    element_id: String
});
fact!(ScalarFact { contributor:String, priority:Priority, operation:String, container_id:String, scalar_id:String, after_scalar_id:Option<String>, value:char });
fact!(TextRetractFact { contributor:String, operation:String, container_id:String, scalar_ids:Vec<String> });
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    tag = "side",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum TextBoundary {
    Start,
    End,
    Left { scalar_id: String },
    Right { scalar_id: String },
}
fact!(MarkFact { contributor:String, priority:Priority, operation:String, container_id:String, scalar_ids:Vec<String>, key:String, value:Option<CanonicalValue>, affinity:TextMarkAffinity, start_anchor:TextBoundary, end_anchor:TextBoundary });
fact!(TreeNodeFact {
    contributor: String,
    operation: String,
    container_id: String,
    node_id: String,
    value: CanonicalValue
});
fact!(TreePlacementFact { contributor:String, priority:Priority, operation:String, container_id:String, node_id:String, parent_node_id:Option<String>, after_position_id:Option<String> });
fact!(TreeRetractFact {
    contributor: String,
    operation: String,
    container_id: String,
    node_id: String
});

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Checkpoint {
    format: String,
    lineage: String,
    epoch: String,
    through_cursor: String,
    current_context_root: String,
    causal_contexts: Vec<CausalContext>,
    family_directory_root: String,
    root_containers: Vec<Container>,
    settled: Vec<Settlement>,
    visibility: Vec<VisibilityFact>,
    containers: Vec<ContainerFact>,
    values: Vec<ValueFact>,
    counts: Vec<CountFact>,
    set_adds: Vec<SetAddFact>,
    set_retracts: Vec<RetractionFact>,
    map_assignments: Vec<MapAssignFact>,
    map_retracts: Vec<RetractionFact>,
    sequence_values: Vec<SequenceValueFact>,
    sequence_placements: Vec<SequencePlacementFact>,
    sequence_retracts: Vec<SequenceRetractFact>,
    text_scalars: Vec<ScalarFact>,
    text_retracts: Vec<TextRetractFact>,
    text_marks: Vec<MarkFact>,
    tree_nodes: Vec<TreeNodeFact>,
    tree_placements: Vec<TreePlacementFact>,
    tree_retracts: Vec<TreeRetractFact>,
    roots: NormalizedRoots,
    semantic_root: String,
}
fn json_sorted<T: Serialize>(items: &[T]) -> bool {
    items
        .windows(2)
        .all(|pair| serde_json::to_vec(&pair[0]).unwrap() < serde_json::to_vec(&pair[1]).unwrap())
}
fn sort_facts<T: Serialize>(items: &mut [T]) {
    items.sort_by_cached_key(|item| serde_json::to_vec(item).unwrap());
}
#[cfg(any())]
impl Checkpoint {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, String> {
        let checkpoint: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if checkpoint.format != CHECKPOINT_FORMAT || !canonical_u64(&checkpoint.epoch) {
            return Err("unsupported or noncanonical checkpoint".to_owned());
        }
        validate_roots(&checkpoint.roots, false)?;
        if checkpoint
            .settled
            .iter()
            .any(|item| !canonical_u64(&item.epoch))
        {
            return Err("settlement epoch is not canonical u64".to_owned());
        }
        if !canonical_strings(&checkpoint.origin_groups)
            || !canonical_names(
                checkpoint
                    .root_containers
                    .iter()
                    .map(|container_id| container_id.id.as_str()),
            )
            || !canonical_names(checkpoint.settled.iter().map(|item| item.id.as_str()))
        {
            return Err("checkpoint skeleton is not canonically sorted and unique".to_owned());
        }
        if checkpoint.settled.iter().any(|item| {
            item.id.is_empty()
                || item.actor_id.is_empty()
                || item.fingerprint.len() != 64
                || !item
                    .fingerprint
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                || !canonical_strings(&item.dependency_group_ids)
                || !item.id.starts_with(&format!("{}:", item.actor_id))
                || !item
                    .id
                    .rsplit_once(':')
                    .is_some_and(|(_, counter)| canonical_u64(counter))
                || matches!(
                    (item.outcome, item.code),
                    (SettlementOutcome::Applied, Some(_)) | (SettlementOutcome::Rejected, None)
                )
        }) {
            return Err("checkpoint settlement is not canonical".to_owned());
        }
        let counters = checkpoint
            .visibility
            .iter()
            .map(|x| &x.priority)
            .chain(checkpoint.values.iter().map(|x| &x.priority))
            .chain(checkpoint.map_assignments.iter().map(|x| &x.priority))
            .chain(checkpoint.sequence_placements.iter().map(|x| &x.priority))
            .chain(checkpoint.text_scalars.iter().map(|x| &x.priority))
            .chain(checkpoint.text_marks.iter().map(|x| &x.priority))
            .chain(checkpoint.tree_placements.iter().map(|x| &x.priority));
        if counters
            .into_iter()
            .any(|priority| !canonical_u64(&priority.counter))
        {
            return Err("priority counter is not canonical u64".to_owned());
        }
        let sorted = json_sorted(&checkpoint.visibility)
            && json_sorted(&checkpoint.containers)
            && json_sorted(&checkpoint.values)
            && json_sorted(&checkpoint.counts)
            && json_sorted(&checkpoint.set_adds)
            && json_sorted(&checkpoint.set_retracts)
            && json_sorted(&checkpoint.map_assignments)
            && json_sorted(&checkpoint.map_retracts)
            && json_sorted(&checkpoint.sequence_values)
            && json_sorted(&checkpoint.sequence_placements)
            && json_sorted(&checkpoint.sequence_retracts)
            && json_sorted(&checkpoint.text_scalars)
            && json_sorted(&checkpoint.text_retracts)
            && json_sorted(&checkpoint.text_marks)
            && json_sorted(&checkpoint.tree_nodes)
            && json_sorted(&checkpoint.tree_placements)
            && json_sorted(&checkpoint.tree_retracts);
        if !sorted {
            return Err("checkpoint fact family is not canonically sorted".to_owned());
        }
        checkpoint.validate_integrity()?;
        Ok(checkpoint)
    }

    fn validate_integrity(&self) -> Result<(), String> {
        let settlements = self
            .settled
            .iter()
            .map(|item| (item.id.as_str(), item))
            .collect::<BTreeMap<_, _>>();
        for settlement in &self.settled {
            if settlement.outcome != SettlementOutcome::Applied {
                continue;
            }
            let maximum_dependency_height = settlement
                .dependency_group_ids
                .iter()
                .map(|id| {
                    settlements
                        .get(id.as_str())
                        .filter(|item| item.outcome == SettlementOutcome::Applied)
                        .map(|item| item.height)
                        .ok_or_else(|| format!("applied dependency {id} is absent"))
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .max();
            let dependency_height = match maximum_dependency_height {
                None => 0,
                Some(height) => height
                    .checked_add(1)
                    .ok_or_else(|| "causal height exceeds u64".to_owned())?,
            };
            if dependency_height != settlement.height {
                return Err(format!(
                    "settlement {} has inconsistent causal height",
                    settlement.id
                ));
            }
        }
        for origin in &self.origin_groups {
            if !settlements
                .get(origin.as_str())
                .is_some_and(|item| item.outcome == SettlementOutcome::Applied)
            {
                return Err(format!("origin group {origin} is absent"));
            }
        }

        let validate_fact = |contributor: &str,
                             operation: &str,
                             priority: Option<&Priority>|
         -> Result<(), String> {
            let settlement = settlements
                .get(contributor)
                .filter(|item| item.outcome == SettlementOutcome::Applied)
                .ok_or_else(|| format!("fact contributor {contributor} is absent"))?;
            let ordinal = operation
                .strip_prefix(&format!("{contributor}:"))
                .filter(|value| canonical_u64(value))
                .and_then(|value| value.parse::<u8>().ok())
                .ok_or_else(|| format!("fact operation {operation} is noncanonical"))?;
            if let Some(priority) = priority {
                let counter = contributor
                    .rsplit_once(':')
                    .map(|(_, value)| value)
                    .ok_or_else(|| format!("contributor {contributor} is malformed"))?;
                if priority.height != settlement.height
                    || priority.actor_id != settlement.actor_id
                    || priority.counter != counter
                    || priority.ordinal != ordinal
                {
                    return Err(format!(
                        "fact operation {operation} has inconsistent priority"
                    ));
                }
            }
            Ok(())
        };

        macro_rules! validate_facts {
            ($name:ident) => {
                for fact in &self.$name {
                    validate_fact(&fact.contributor, &fact.operation, None)?;
                }
            };
            ($name:ident, priority) => {
                for fact in &self.$name {
                    validate_fact(&fact.contributor, &fact.operation, Some(&fact.priority))?;
                }
            };
        }
        validate_facts!(visibility, priority);
        validate_facts!(containers);
        validate_facts!(values, priority);
        validate_facts!(counts);
        validate_facts!(set_adds);
        validate_facts!(set_retracts);
        validate_facts!(map_assignments, priority);
        validate_facts!(map_retracts);
        validate_facts!(sequence_values);
        validate_facts!(sequence_placements, priority);
        validate_facts!(sequence_retracts);
        validate_facts!(text_scalars, priority);
        validate_facts!(text_retracts);
        validate_facts!(text_marks, priority);
        validate_facts!(tree_nodes);
        validate_facts!(tree_placements, priority);
        validate_facts!(tree_retracts);

        for fact in &self.visibility {
            let contributor = settlements[&fact.contributor.as_str()];
            let target = settlements
                .get(fact.group_id.as_str())
                .filter(|item| item.outcome == SettlementOutcome::Applied)
                .ok_or_else(|| format!("visibility target {} is absent", fact.group_id))?;
            if contributor.kind != SettlementKind::Visibility
                || target.kind != SettlementKind::Ordinary
                || contributor.actor_id != target.actor_id
            {
                return Err(format!(
                    "visibility operation {} is inconsistent",
                    fact.operation
                ));
            }
        }

        let mut containers = self
            .root_containers
            .iter()
            .map(|container_id| (container_id.id.as_str(), container_id.kind))
            .collect::<BTreeMap<_, _>>();
        if containers.len() != self.root_containers.len() {
            return Err("root container identity is duplicated".to_owned());
        }
        for fact in &self.containers {
            if containers.insert(&fact.operation, fact.kind).is_some() {
                return Err(format!("container {} is duplicated", fact.operation));
            }
            let owner = self
                .values
                .iter()
                .map(|item| (&item.operation, &item.contributor, &item.value))
                .chain(
                    self.set_adds
                        .iter()
                        .map(|item| (&item.operation, &item.contributor, &item.value)),
                )
                .chain(
                    self.map_assignments
                        .iter()
                        .map(|item| (&item.operation, &item.contributor, &item.value)),
                )
                .chain(
                    self.sequence_values
                        .iter()
                        .map(|item| (&item.operation, &item.contributor, &item.value)),
                )
                .chain(
                    self.tree_nodes
                        .iter()
                        .map(|item| (&item.operation, &item.contributor, &item.value)),
                )
                .find(|(operation, _, _)| *operation == &fact.owner_operation)
                .ok_or_else(|| format!("container {} owner is absent", fact.operation))?;
            if owner.1 != &fact.contributor
                || !matches!(
                    owner.2,
                    CanonicalValue::Container { container_id: id, kind }
                        if id == &fact.operation && *kind == fact.kind
                )
            {
                return Err(format!(
                    "container {} owner is inconsistent",
                    fact.operation
                ));
            }
        }
        let require_kind = |container_id: &str, expected: ContainerKind| -> Result<(), String> {
            if containers.get(container_id).copied() == Some(expected) {
                Ok(())
            } else {
                Err(format!(
                    "container {container_id} has the wrong or unknown kind"
                ))
            }
        };
        for fact in &self.values {
            require_kind(&fact.container_id, ContainerKind::Register)?;
        }
        for fact in &self.counts {
            require_kind(&fact.container_id, ContainerKind::Count)?;
            if !canonical_integer(&fact.delta) {
                return Err(format!(
                    "count operation {} has noncanonical delta",
                    fact.operation
                ));
            }
        }
        for fact in &self.set_adds {
            require_kind(&fact.container_id, ContainerKind::Set)?;
        }
        for fact in &self.set_retracts {
            require_kind(&fact.container_id, ContainerKind::Set)?;
            if !canonical_strings(&fact.covers)
                || fact.covers.iter().any(|covered| {
                    !self.set_adds.iter().any(|add| {
                        add.operation == *covered
                            && add.container_id == fact.container_id
                            && canonical_value(&add.value) == fact.subject
                    })
                })
            {
                return Err(format!(
                    "set retraction {} has invalid coverage",
                    fact.operation
                ));
            }
        }
        for fact in &self.map_assignments {
            require_kind(&fact.container_id, ContainerKind::Map)?;
        }
        for fact in &self.map_retracts {
            require_kind(&fact.container_id, ContainerKind::Map)?;
            if !canonical_strings(&fact.covers)
                || fact.covers.iter().any(|covered| {
                    !self.map_assignments.iter().any(|assignment| {
                        assignment.operation == *covered
                            && assignment.container_id == fact.container_id
                            && assignment.key == fact.subject
                    })
                })
            {
                return Err(format!(
                    "map retraction {} has invalid coverage",
                    fact.operation
                ));
            }
        }

        let sequence_values = self
            .sequence_values
            .iter()
            .map(|fact| ((fact.container_id.as_str(), fact.element_id.as_str()), fact))
            .collect::<BTreeMap<_, _>>();
        if sequence_values.len() != self.sequence_values.len()
            || self.sequence_values.iter().any(|fact| {
                fact.element_id != fact.operation
                    || require_kind(&fact.container_id, ContainerKind::Sequence).is_err()
            })
        {
            return Err("sequence value identity is inconsistent".to_owned());
        }
        let sequence_placements = self
            .sequence_placements
            .iter()
            .map(|fact| ((fact.container_id.as_str(), fact.operation.as_str()), fact))
            .collect::<BTreeMap<_, _>>();
        for fact in &self.sequence_placements {
            require_kind(&fact.container_id, ContainerKind::Sequence)?;
            if !sequence_values
                .contains_key(&(fact.container_id.as_str(), fact.element_id.as_str()))
                || fact.after_position_id.as_ref().is_some_and(|after| {
                    !sequence_placements.contains_key(&(fact.container_id.as_str(), after.as_str()))
                })
            {
                return Err(format!("sequence placement {} is dangling", fact.operation));
            }
        }
        for fact in &self.sequence_retracts {
            require_kind(&fact.container_id, ContainerKind::Sequence)?;
            if !sequence_values
                .contains_key(&(fact.container_id.as_str(), fact.element_id.as_str()))
            {
                return Err(format!(
                    "sequence retraction {} is dangling",
                    fact.operation
                ));
            }
        }

        let text_scalars = self
            .text_scalars
            .iter()
            .map(|fact| ((fact.container_id.as_str(), fact.scalar_id.as_str()), fact))
            .collect::<BTreeMap<_, _>>();
        if text_scalars.len() != self.text_scalars.len() {
            return Err("text scalar identity is duplicated".to_owned());
        }
        for fact in &self.text_scalars {
            require_kind(&fact.container_id, ContainerKind::Text)?;
            let prefix = format!("{}/", fact.operation);
            if !fact
                .scalar_id
                .strip_prefix(&prefix)
                .is_some_and(canonical_u64)
                || fact.after_scalar_id.as_ref().is_some_and(|after| {
                    !text_scalars.contains_key(&(fact.container_id.as_str(), after.as_str()))
                })
            {
                return Err(format!("text scalar {} is inconsistent", fact.scalar_id));
            }
        }
        for fact in &self.text_retracts {
            require_kind(&fact.container_id, ContainerKind::Text)?;
            if !canonical_strings(&fact.scalar_ids)
                || fact.scalar_ids.iter().any(|scalar| {
                    !text_scalars.contains_key(&(fact.container_id.as_str(), scalar.as_str()))
                })
            {
                return Err(format!("text retraction {} is dangling", fact.operation));
            }
        }
        for fact in &self.text_marks {
            require_kind(&fact.container_id, ContainerKind::Text)?;
            if !canonical_strings(&fact.scalar_ids)
                || fact.scalar_ids.iter().any(|scalar| {
                    !text_scalars.contains_key(&(fact.container_id.as_str(), scalar.as_str()))
                })
            {
                return Err(format!("text mark {} is dangling", fact.operation));
            }
        }

        let tree_nodes = self
            .tree_nodes
            .iter()
            .map(|fact| ((fact.container_id.as_str(), fact.node_id.as_str()), fact))
            .collect::<BTreeMap<_, _>>();
        if tree_nodes.len() != self.tree_nodes.len()
            || self.tree_nodes.iter().any(|fact| {
                fact.node_id != fact.operation
                    || require_kind(&fact.container_id, ContainerKind::Tree).is_err()
            })
        {
            return Err("tree node identity is inconsistent".to_owned());
        }
        let tree_placements = self
            .tree_placements
            .iter()
            .map(|fact| ((fact.container_id.as_str(), fact.operation.as_str()), fact))
            .collect::<BTreeMap<_, _>>();
        for fact in &self.tree_placements {
            require_kind(&fact.container_id, ContainerKind::Tree)?;
            if !tree_nodes.contains_key(&(fact.container_id.as_str(), fact.node_id.as_str()))
                || fact.parent_node_id.as_ref().is_some_and(|parent_node_id| {
                    !tree_nodes.contains_key(&(fact.container_id.as_str(), parent_node_id.as_str()))
                })
                || fact.after_position_id.as_ref().is_some_and(|after| {
                    tree_placements
                        .get(&(fact.container_id.as_str(), after.as_str()))
                        .is_none_or(|placement| placement.parent_node_id != fact.parent_node_id)
                })
            {
                return Err(format!("tree placement {} is dangling", fact.operation));
            }
        }
        for fact in &self.tree_retracts {
            require_kind(&fact.container_id, ContainerKind::Tree)?;
            if !tree_nodes.contains_key(&(fact.container_id.as_str(), fact.node_id.as_str())) {
                return Err(format!("tree retraction {} is dangling", fact.operation));
            }
        }

        let applied = |id: &str| {
            settlements
                .get(id)
                .is_some_and(|item| item.outcome == SettlementOutcome::Applied)
        };
        for root in &self.roots.replicas {
            if root.frontier.iter().any(|id| !applied(id)) {
                return Err(format!("replica root {} has absent frontier", root.replica));
            }
        }
        for root in &self.roots.revisions {
            if root.frontier.iter().any(|id| !applied(id)) {
                return Err(format!("revision root {} has absent frontier", root.id));
            }
        }
        for anchor in &self.roots.anchors {
            let exists = match anchor.kind {
                AnchorKind::Sequence => self
                    .sequence_placements
                    .iter()
                    .any(|fact| fact.operation == anchor.token),
                AnchorKind::Text => self
                    .text_scalars
                    .iter()
                    .any(|fact| fact.scalar_id == anchor.token),
                AnchorKind::Tree => self
                    .tree_placements
                    .iter()
                    .any(|fact| fact.operation == anchor.token),
            };
            if !exists {
                return Err(format!("anchor {} is dangling", anchor.id));
            }
        }
        if let Some(origin) = &self.roots.restore_origin {
            let revision = self
                .roots
                .revisions
                .iter()
                .find(|revision| revision.id == origin.revision)
                .ok_or_else(|| format!("restore revision {} is absent", origin.revision))?;
            if origin.frontier != revision.frontier || origin.frontier.iter().any(|id| !applied(id))
            {
                return Err("restore origin is inconsistent".to_owned());
            }
        }
        Ok(())
    }
}

impl Checkpoint {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, String> {
        let checkpoint: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if checkpoint.format != CHECKPOINT_FORMAT
            || checkpoint.lineage.is_empty()
            || !canonical_u64(&checkpoint.epoch)
            || !canonical_u64(&checkpoint.through_cursor)
            || !valid_root(&checkpoint.current_context_root, "cc1_")
            || !valid_root(&checkpoint.family_directory_root, "nc1_")
            || !valid_root(&checkpoint.semantic_root, "nc1_")
        {
            return Err("unsupported or noncanonical checkpoint".to_owned());
        }
        if !json_sorted(&checkpoint.causal_contexts)
            || !canonical_names(
                checkpoint
                    .root_containers
                    .iter()
                    .map(|container| container.id.as_str()),
            )
            || !json_sorted(&checkpoint.settled)
            || !checkpoint.fact_families_sorted()
        {
            return Err("checkpoint arrays are not canonically sorted and unique".to_owned());
        }
        checkpoint.validate_integrity_v3()?;
        Ok(checkpoint)
    }

    fn fact_families_sorted(&self) -> bool {
        json_sorted(&self.visibility)
            && json_sorted(&self.containers)
            && json_sorted(&self.values)
            && json_sorted(&self.counts)
            && json_sorted(&self.set_adds)
            && json_sorted(&self.set_retracts)
            && json_sorted(&self.map_assignments)
            && json_sorted(&self.map_retracts)
            && json_sorted(&self.sequence_values)
            && json_sorted(&self.sequence_placements)
            && json_sorted(&self.sequence_retracts)
            && json_sorted(&self.text_scalars)
            && json_sorted(&self.text_retracts)
            && json_sorted(&self.text_marks)
            && json_sorted(&self.tree_nodes)
            && json_sorted(&self.tree_placements)
            && json_sorted(&self.tree_retracts)
    }

    fn validate_integrity_v3(&self) -> Result<(), String> {
        let contexts = self
            .causal_contexts
            .iter()
            .map(|context| (context.root.as_str(), context))
            .collect::<BTreeMap<_, _>>();
        if contexts.len() != self.causal_contexts.len() {
            return Err("causal context root is duplicated".to_owned());
        }
        for context in &self.causal_contexts {
            if context.lineage != self.lineage
                || !canonical_u64(&context.epoch)
                || context.actors.windows(2).any(|pair| {
                    actor_clock_key(&pair[0].actor_id) >= actor_clock_key(&pair[1].actor_id)
                })
                || context
                    .actors
                    .iter()
                    .any(|actor| !canonical_u64(&actor.through_counter))
                || context.max_height
                    != context
                        .actors
                        .iter()
                        .map(|actor| actor.terminal_height)
                        .max()
                        .unwrap_or(0)
                || causal_context_root(&context.lineage, &context.epoch, &context.actors)?
                    != context.root
            {
                return Err(format!("context {} is forged", context.root));
            }
        }
        let current = contexts
            .get(self.current_context_root.as_str())
            .ok_or_else(|| "current context root is absent".to_owned())?;
        if current.epoch != self.epoch {
            return Err("current context has the wrong epoch".to_owned());
        }
        let settlements = self
            .settled
            .iter()
            .map(|settlement| (settlement.id.as_str(), settlement))
            .collect::<BTreeMap<_, _>>();
        if settlements.len() != self.settled.len() {
            return Err("settlement identity is duplicated".to_owned());
        }
        for settlement in &self.settled {
            let (actor, counter) = settlement
                .id
                .rsplit_once(':')
                .ok_or_else(|| "settlement identity is malformed".to_owned())?;
            let context = contexts
                .get(settlement.context_root.as_str())
                .ok_or_else(|| format!("settlement {} context is absent", settlement.id))?;
            let expected_height = if context.actors.is_empty() {
                0
            } else {
                context
                    .max_height
                    .checked_add(1)
                    .ok_or_else(|| "causal height exceeds u64".to_owned())?
            };
            if actor != settlement.actor_id
                || !canonical_u64(counter)
                || settlement.lineage != self.lineage
                || settlement.lineage != context.lineage
                || settlement.epoch != context.epoch
                || settlement.fingerprint.len() != 64
                || !settlement
                    .fingerprint
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                || settlement.height != expected_height
                || matches!(
                    (settlement.outcome, settlement.code),
                    (SettlementOutcome::Applied, Some(_)) | (SettlementOutcome::Rejected, None)
                )
            {
                return Err(format!("settlement {} is forged", settlement.id));
            }
        }
        self.validate_fact_contributors(&settlements)?;
        self.validate_roots_v3(&contexts)?;
        if self.family_directory_digest() != self.family_directory_root {
            return Err("family directory root is forged".to_owned());
        }
        if self.semantic_digest() != self.semantic_root {
            return Err("checkpoint semantic root is forged".to_owned());
        }
        Ok(())
    }

    fn validate_fact_contributors(
        &self,
        settlements: &BTreeMap<&str, &Settlement>,
    ) -> Result<(), String> {
        let validate = |contributor: &str,
                        operation: &str,
                        priority: Option<&Priority>|
         -> Result<(), String> {
            let settlement = settlements
                .get(contributor)
                .filter(|settlement| settlement.outcome == SettlementOutcome::Applied)
                .ok_or_else(|| format!("fact contributor {contributor} is absent"))?;
            let ordinal = operation
                .strip_prefix(&format!("{contributor}:"))
                .filter(|ordinal| canonical_u64(ordinal))
                .and_then(|ordinal| ordinal.parse::<u8>().ok())
                .ok_or_else(|| format!("fact operation {operation} exceeds u8"))?;
            if priority.is_some_and(|priority| {
                priority.height != settlement.height
                    || priority.actor_id != settlement.actor_id
                    || priority.counter != settlement.id.rsplit_once(':').expect("validated").1
                    || priority.ordinal != ordinal
            }) {
                return Err(format!("fact operation {operation} has forged priority"));
            }
            Ok(())
        };
        macro_rules! facts {
            ($family:ident) => {
                for fact in &self.$family {
                    validate(&fact.contributor, &fact.operation, None)?;
                }
            };
            ($family:ident, priority) => {
                for fact in &self.$family {
                    validate(&fact.contributor, &fact.operation, Some(&fact.priority))?;
                }
            };
        }
        facts!(visibility, priority);
        facts!(containers);
        facts!(values, priority);
        facts!(counts);
        facts!(set_adds);
        facts!(set_retracts);
        facts!(map_assignments, priority);
        facts!(map_retracts);
        facts!(sequence_values);
        facts!(sequence_placements, priority);
        facts!(sequence_retracts);
        facts!(text_scalars, priority);
        facts!(text_retracts);
        facts!(text_marks, priority);
        facts!(tree_nodes);
        facts!(tree_placements, priority);
        facts!(tree_retracts);
        Ok(())
    }

    fn validate_roots_v3(&self, contexts: &BTreeMap<&str, &CausalContext>) -> Result<(), String> {
        if !canonical_names(self.roots.replicas.iter().map(|root| root.replica.as_str()))
            || !canonical_names(self.roots.anchors.iter().map(|root| root.id.as_str()))
            || !canonical_names(self.roots.revisions.iter().map(|root| root.id.as_str()))
        {
            return Err("normalized roots are not canonical".to_owned());
        }
        for root in &self.roots.replicas {
            if contexts
                .get(root.context_root.as_str())
                .is_none_or(|context| context.epoch != root.epoch)
            {
                return Err(format!("replica {} context is absent", root.replica));
            }
        }
        for root in &self.roots.revisions {
            if !valid_root(&root.semantic_root, "nc1_")
                || contexts
                    .get(root.context_root.as_str())
                    .is_none_or(|context| context.epoch != root.epoch)
            {
                return Err(format!("revision {} context is absent", root.id));
            }
        }
        if let Some(origin) = &self.roots.restore_origin {
            let revision = self
                .roots
                .revisions
                .iter()
                .find(|revision| revision.id == origin.revision)
                .ok_or_else(|| "restore revision is absent".to_owned())?;
            let context = contexts
                .get(origin.context_root.as_str())
                .ok_or_else(|| "restore context is absent".to_owned())?;
            if revision.context_root != origin.context_root
                || revision.semantic_root != origin.semantic_root
                || context.max_height != origin.max_height
            {
                return Err("restore origin is forged".to_owned());
            }
        }
        Ok(())
    }

    fn family_directory_digest(&self) -> String {
        let directory = vec![
            ("settled", normalized_digest(&self.settled)),
            ("visibility", normalized_digest(&self.visibility)),
            ("containers", normalized_digest(&self.containers)),
            ("values", normalized_digest(&self.values)),
            ("counts", normalized_digest(&self.counts)),
            ("setAdds", normalized_digest(&self.set_adds)),
            ("setRetracts", normalized_digest(&self.set_retracts)),
            ("mapAssignments", normalized_digest(&self.map_assignments)),
            ("mapRetracts", normalized_digest(&self.map_retracts)),
            ("sequenceValues", normalized_digest(&self.sequence_values)),
            (
                "sequencePlacements",
                normalized_digest(&self.sequence_placements),
            ),
            (
                "sequenceRetracts",
                normalized_digest(&self.sequence_retracts),
            ),
            ("textScalars", normalized_digest(&self.text_scalars)),
            ("textRetracts", normalized_digest(&self.text_retracts)),
            ("textMarks", normalized_digest(&self.text_marks)),
            ("treeNodes", normalized_digest(&self.tree_nodes)),
            ("treePlacements", normalized_digest(&self.tree_placements)),
            ("treeRetracts", normalized_digest(&self.tree_retracts)),
        ];
        normalized_digest(&directory)
    }

    fn semantic_digest(&self) -> String {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Base<'a> {
            format: &'a str,
            lineage: &'a str,
            epoch: &'a str,
            through_cursor: &'a str,
            current_context_root: &'a str,
            causal_contexts: &'a [CausalContext],
            family_directory_root: &'a str,
            root_containers: &'a [Container],
            settled: &'a [Settlement],
            visibility: &'a [VisibilityFact],
            containers: &'a [ContainerFact],
            values: &'a [ValueFact],
            counts: &'a [CountFact],
            set_adds: &'a [SetAddFact],
            set_retracts: &'a [RetractionFact],
            map_assignments: &'a [MapAssignFact],
            map_retracts: &'a [RetractionFact],
            sequence_values: &'a [SequenceValueFact],
            sequence_placements: &'a [SequencePlacementFact],
            sequence_retracts: &'a [SequenceRetractFact],
            text_scalars: &'a [ScalarFact],
            text_retracts: &'a [TextRetractFact],
            text_marks: &'a [MarkFact],
            tree_nodes: &'a [TreeNodeFact],
            tree_placements: &'a [TreePlacementFact],
            tree_retracts: &'a [TreeRetractFact],
            roots: &'a NormalizedRoots,
        }
        normalized_digest(&Base {
            format: &self.format,
            lineage: &self.lineage,
            epoch: &self.epoch,
            through_cursor: &self.through_cursor,
            current_context_root: &self.current_context_root,
            causal_contexts: &self.causal_contexts,
            family_directory_root: &self.family_directory_root,
            root_containers: &self.root_containers,
            settled: &self.settled,
            visibility: &self.visibility,
            containers: &self.containers,
            values: &self.values,
            counts: &self.counts,
            set_adds: &self.set_adds,
            set_retracts: &self.set_retracts,
            map_assignments: &self.map_assignments,
            map_retracts: &self.map_retracts,
            sequence_values: &self.sequence_values,
            sequence_placements: &self.sequence_placements,
            sequence_retracts: &self.sequence_retracts,
            text_scalars: &self.text_scalars,
            text_retracts: &self.text_retracts,
            text_marks: &self.text_marks,
            tree_nodes: &self.tree_nodes,
            tree_placements: &self.tree_placements,
            tree_retracts: &self.tree_retracts,
            roots: &self.roots,
        })
    }
}

fn valid_root(value: &str, prefix: &str) -> bool {
    value.len() == prefix.len() + 64
        && value.starts_with(prefix)
        && value[prefix.len()..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Delivery {
    Applied,
    Duplicate {
        outcome: SettlementOutcome,
        code: Option<RejectionCode>,
    },
    Rejected(&'static str),
    Invalid(String),
}
pub(crate) fn research_sha256(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(bytes);
    let digest = hash.finalize();
    digest.iter().fold(
        String::with_capacity(digest.len() * 2),
        |mut output, byte| {
            write!(&mut output, "{byte:02x}").unwrap();
            output
        },
    )
}

pub(crate) fn research_group_fingerprint(group: &Group) -> String {
    let canonical = serde_json::to_vec(group).unwrap();
    let length = u32::try_from(canonical.len()).expect("research group fits u32");
    let mut framed = Vec::with_capacity(GROUP_FINGERPRINT_DOMAIN.len() + 4 + canonical.len());
    framed.extend_from_slice(GROUP_FINGERPRINT_DOMAIN);
    framed.extend_from_slice(&length.to_be_bytes());
    framed.extend_from_slice(&canonical);
    research_sha256(&framed)
}

fn canonical_integer(value: &str) -> bool {
    value
        .parse::<BigInt>()
        .is_ok_and(|parsed| parsed.to_string() == value)
}

fn validate_group_framing(group: &Group) -> Result<(), String> {
    if group.actor_id.is_empty()
        || group.actor_id.contains(':')
        || !canonical_u64(&group.counter)
        || !canonical_u64(&group.epoch)
        || group.id != format!("{}:{}", group.actor_id, group.counter)
    {
        return Err(format!("group {} has noncanonical framing", group.id));
    }
    let dependency_group_ids = group.dependency_group_ids.iter().collect::<BTreeSet<_>>();
    if dependency_group_ids.len() != group.dependency_group_ids.len()
        || group.dependency_group_ids.iter().any(|id| id == &group.id)
    {
        return Err(format!(
            "group {} has invalid dependency_group_ids",
            group.id
        ));
    }
    if group.operations.is_empty() {
        return Err(format!("group {} is empty", group.id));
    }
    if group.operations.len() > usize::from(u8::MAX) + 1 {
        return Err(format!("group {} operation ordinal exceeds u8", group.id));
    }
    let controls = group
        .operations
        .iter()
        .filter(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
        .count();
    if controls != 0 && (controls != 1 || group.operations.len() != 1) {
        return Err(format!("group {} mixes visibility operations", group.id));
    }
    for (ordinal, operation) in group.operations.iter().enumerate() {
        if operation.id() != format!("{}:{ordinal}", group.id) {
            return Err(format!(
                "operation {} has noncanonical identity",
                operation.id()
            ));
        }
        match operation {
            Operation::CountAdd { delta, .. } if !canonical_integer(delta) => {
                return Err(format!(
                    "operation {} has noncanonical delta",
                    operation.id()
                ));
            }
            Operation::SequenceInsert { id, element_id, .. } if id != element_id => {
                return Err(format!("sequence insertion {id} has mismatched element"));
            }
            Operation::TreeInsert { id, node_id, .. } if id != node_id => {
                return Err(format!("tree insertion {id} has mismatched node"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn owned_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::RegisterAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn container_reference_count(value: &CanonicalValue, target: &str) -> usize {
    match value {
        CanonicalValue::Container {
            container_id: id, ..
        } => usize::from(id == target),
        CanonicalValue::Array { items } => items
            .iter()
            .map(|item| container_reference_count(item, target))
            .sum(),
        CanonicalValue::Object { entries } => entries
            .iter()
            .map(|entry| container_reference_count(&entry.value, target))
            .sum(),
        _ => 0,
    }
}

fn group_kind(group: &Group) -> SettlementKind {
    if group
        .operations
        .iter()
        .all(|op| matches!(op, Operation::GroupVisibilityAssign { .. }))
    {
        SettlementKind::Visibility
    } else {
        SettlementKind::Ordinary
    }
}
fn make_settlement(
    settled: &BTreeMap<String, Settlement>,
    lineage: &str,
    group: &Group,
    fingerprint: String,
    outcome: SettlementOutcome,
    code: Option<RejectionCode>,
) -> Settlement {
    let height = group
        .dependency_group_ids
        .iter()
        .filter_map(|id| settled.get(id).map(|item| item.height))
        .max()
        .map_or(0, |height| height + 1);
    let mut dependency_group_ids = group.dependency_group_ids.clone();
    dependency_group_ids.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let members = causal_closure(settled, &dependency_group_ids);
    let context = derive_causal_context(
        lineage,
        &group.epoch,
        members.iter().filter_map(|id| settled.get(id).cloned()),
    );
    Settlement {
        id: group.id.clone(),
        lineage: lineage.to_owned(),
        actor_id: group.actor_id.clone(),
        fingerprint,
        epoch: group.epoch.clone(),
        context_root: context.root,
        dependency_group_ids,
        height,
        kind: group_kind(group),
        outcome,
        code,
    }
}
fn duplicate(prior: &Settlement) -> Delivery {
    Delivery::Duplicate {
        outcome: prior.outcome,
        code: prior.code,
    }
}
fn semantic_scenario(template: &Scenario, groups: Vec<Group>, epoch: &str) -> Scenario {
    let mut value = template.clone();
    value.epoch = epoch.to_owned();
    value.groups = groups;
    value.deliveries.clear();
    value.prefixes.clear();
    value.expected = json!({});
    value
}
fn causal_closure(settled: &BTreeMap<String, Settlement>, frontier: &[String]) -> BTreeSet<String> {
    fn visit(id: &str, settled: &BTreeMap<String, Settlement>, result: &mut BTreeSet<String>) {
        if !result.insert(id.to_owned()) {
            return;
        }
        let item = settled.get(id).expect("causal settlement");
        assert_eq!(item.outcome, SettlementOutcome::Applied);
        for dependency in &item.dependency_group_ids {
            visit(dependency, settled, result)
        }
    }
    let mut result = BTreeSet::new();
    for id in frontier {
        visit(id, settled, &mut result)
    }
    result
}

#[derive(Clone)]
pub(crate) struct SourceBodyOracle {
    template: Scenario,
    epoch: String,
    source: BTreeMap<String, Group>,
    settled: BTreeMap<String, Settlement>,
    origins: BTreeSet<String>,
    roots: Roots,
}
impl SourceBodyOracle {
    pub(crate) fn new(scenario: &Scenario, roots: &Roots) -> Self {
        Self {
            template: scenario.clone(),
            epoch: scenario.epoch.clone(),
            source: BTreeMap::new(),
            settled: BTreeMap::new(),
            origins: BTreeSet::new(),
            roots: roots.clone(),
        }
    }
    pub(crate) fn deliver(&mut self, group: Group) -> Delivery {
        if let Err(error) = validate_group_framing(&group) {
            return Delivery::Invalid(error);
        }
        let bytes = research_group_fingerprint(&group);
        if let Some(prior) = self.settled.get(&group.id) {
            return if prior.fingerprint == bytes {
                duplicate(prior)
            } else {
                Delivery::Rejected("identityConflict")
            };
        }
        if group.epoch != self.epoch {
            let fact = make_settlement(
                &self.settled,
                "source",
                &group,
                bytes,
                SettlementOutcome::Rejected,
                Some(RejectionCode::StaleEpoch),
            );
            self.settled.insert(group.id.clone(), fact);
            return Delivery::Rejected("staleEpoch");
        }
        if !group.dependency_group_ids.iter().all(|id| {
            self.settled.get(id).is_some_and(|item| {
                item.outcome == SettlementOutcome::Applied
                    && (item.epoch == self.epoch || self.origins.contains(id))
            })
        }) {
            return Delivery::Rejected("missingDependency");
        }
        if let Err(error) = self.validate_source_references(&group) {
            return Delivery::Invalid(error);
        }
        let mut groups = self.source.values().cloned().collect::<Vec<_>>();
        groups.push(group.clone());
        if let Err(error) = semantic_scenario(&self.template, groups, &self.epoch).validate() {
            return Delivery::Invalid(error.to_string());
        }
        let fact = make_settlement(
            &self.settled,
            "source",
            &group,
            bytes,
            SettlementOutcome::Applied,
            None,
        );
        self.source.insert(group.id.clone(), group.clone());
        self.settled.insert(group.id, fact);
        Delivery::Applied
    }

    fn validate_source_references(&self, group: &Group) -> Result<(), String> {
        let causal = causal_closure(&self.settled, &group.dependency_group_ids);
        let mut containers = self
            .template
            .containers
            .iter()
            .map(|item| item.id.clone())
            .collect::<BTreeSet<_>>();
        let mut sequence_elements = BTreeSet::new();
        let mut sequence_placements = BTreeSet::new();
        let mut scalars = BTreeSet::new();
        let mut tree_nodes = BTreeSet::new();
        let mut tree_placements = BTreeSet::new();
        for source in self
            .source
            .values()
            .filter(|source| causal.contains(&source.id))
        {
            for operation in &source.operations {
                match operation {
                    Operation::ContainerCreate { id, .. } => {
                        containers.insert(id.clone());
                    }
                    Operation::SequenceInsert { id, element_id, .. } => {
                        sequence_elements.insert(element_id.clone());
                        sequence_placements.insert(id.clone());
                    }
                    Operation::SequenceMove { id, .. } => {
                        sequence_placements.insert(id.clone());
                    }
                    Operation::TextInsert { id, text, .. } => {
                        scalars.extend(
                            text.chars()
                                .enumerate()
                                .map(|(offset, _)| format!("{id}/{offset}")),
                        );
                    }
                    Operation::TreeInsert { id, node_id, .. } => {
                        tree_nodes.insert(node_id.clone());
                        tree_placements.insert(id.clone());
                    }
                    Operation::TreeMove { id, .. } => {
                        tree_placements.insert(id.clone());
                    }
                    _ => {}
                }
            }
        }
        for operation in &group.operations {
            if operation
                .container_id()
                .is_some_and(|id| !containers.contains(id))
            {
                return Err(format!(
                    "container {} is not causal",
                    operation.container_id().unwrap()
                ));
            }
            match operation {
                Operation::ContainerCreate { id, .. } => {
                    containers.insert(id.clone());
                }
                Operation::SequenceInsert {
                    id,
                    element_id,
                    after_position_id,
                    ..
                } => {
                    if after_position_id
                        .as_ref()
                        .is_some_and(|id| !sequence_placements.contains(id))
                    {
                        return Err("sequence placement is not causal".to_owned());
                    }
                    sequence_elements.insert(element_id.clone());
                    sequence_placements.insert(id.clone());
                }
                Operation::SequenceMove {
                    id,
                    element_id,
                    after_position_id,
                    ..
                } => {
                    if !sequence_elements.contains(element_id)
                        || after_position_id
                            .as_ref()
                            .is_some_and(|id| !sequence_placements.contains(id))
                    {
                        return Err("sequence reference is not causal".to_owned());
                    }
                    sequence_placements.insert(id.clone());
                }
                Operation::SequenceRetract { element_id, .. }
                    if !sequence_elements.contains(element_id) =>
                {
                    return Err("sequence element is not causal".to_owned());
                }
                Operation::TextInsert {
                    id,
                    after_scalar_id: after,
                    text,
                    ..
                } => {
                    if after.as_ref().is_some_and(|id| !scalars.contains(id)) {
                        return Err("text scalar is not causal".to_owned());
                    }
                    scalars.extend(
                        text.chars()
                            .enumerate()
                            .map(|(offset, _)| format!("{id}/{offset}")),
                    );
                }
                Operation::TextRetract {
                    scalar_ids: items, ..
                }
                | Operation::TextMarkAssign {
                    scalar_ids: items, ..
                }
                | Operation::TextMarkRetract {
                    scalar_ids: items, ..
                } if items.iter().any(|id| !scalars.contains(id)) => {
                    return Err("text scalar is not causal".to_owned());
                }
                Operation::TreeInsert {
                    id,
                    node_id,
                    parent_node_id,
                    after_position_id,
                    ..
                } => {
                    if parent_node_id
                        .as_ref()
                        .is_some_and(|id| !tree_nodes.contains(id))
                        || after_position_id
                            .as_ref()
                            .is_some_and(|id| !tree_placements.contains(id))
                    {
                        return Err("tree reference is not causal".to_owned());
                    }
                    tree_nodes.insert(node_id.clone());
                    tree_placements.insert(id.clone());
                }
                Operation::TreeMove {
                    id,
                    node_id,
                    parent_node_id,
                    after_position_id,
                    ..
                } => {
                    if !tree_nodes.contains(node_id)
                        || parent_node_id
                            .as_ref()
                            .is_some_and(|id| !tree_nodes.contains(id))
                        || after_position_id
                            .as_ref()
                            .is_some_and(|id| !tree_placements.contains(id))
                    {
                        return Err("tree reference is not causal".to_owned());
                    }
                    tree_placements.insert(id.clone());
                }
                Operation::TreeRetract { node_id, .. } if !tree_nodes.contains(node_id) => {
                    return Err("tree node is not causal".to_owned());
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub(crate) fn observe(&self) -> Value {
        let groups = self
            .source
            .values()
            .filter(|group| group.epoch == self.epoch || self.origins.contains(&group.id))
            .cloned()
            .map(|mut group| {
                group.epoch.clone_from(&self.epoch);
                group
            })
            .collect::<Vec<_>>();
        let delivery = groups
            .iter()
            .map(|group| group.id.clone())
            .collect::<Vec<_>>();
        crate::reference::evaluate(
            &semantic_scenario(&self.template, groups, &self.epoch),
            &delivery,
        )
    }
    pub(crate) fn restore(&mut self, id: &str, next: &str) {
        let revision = self
            .roots
            .revisions
            .iter()
            .find(|root| root.id == id)
            .unwrap()
            .clone();
        self.origins = causal_closure(&self.settled, &revision.frontier);
        self.epoch = next.to_owned();
        self.roots.restore_origin = Some(RestoreOrigin {
            revision: id.to_owned(),
            frontier: revision.frontier,
            max_height: self
                .origins
                .iter()
                .filter_map(|id| self.settled.get(id).map(|item| item.height))
                .max()
                .unwrap_or(0),
        })
    }
    pub(crate) fn source_body_count(&self) -> usize {
        self.source.len()
    }
}

#[derive(Clone)]
pub(crate) struct NormalizedSubject {
    state: Checkpoint,
    origin_groups: BTreeSet<String>,
    revision_frontiers: BTreeMap<String, RevisionRoot>,
}
impl NormalizedSubject {
    pub(crate) fn empty(scenario: &Scenario, roots: &Roots) -> Self {
        Self::empty_with_lineage(scenario, roots, "research")
    }
    fn empty_with_lineage(scenario: &Scenario, roots: &Roots, lineage: &str) -> Self {
        let empty_context = derive_causal_context(lineage, &scenario.epoch, std::iter::empty());
        Self {
            state: Checkpoint {
                format: CHECKPOINT_FORMAT.to_owned(),
                lineage: lineage.to_owned(),
                epoch: scenario.epoch.clone(),
                through_cursor: "0".to_owned(),
                current_context_root: empty_context.root.clone(),
                causal_contexts: vec![empty_context],
                family_directory_root: format!("nc1_{}", "0".repeat(64)),
                root_containers: scenario.containers.clone(),
                settled: vec![],
                visibility: vec![],
                containers: vec![],
                values: vec![],
                counts: vec![],
                set_adds: vec![],
                set_retracts: vec![],
                map_assignments: vec![],
                map_retracts: vec![],
                sequence_values: vec![],
                sequence_placements: vec![],
                sequence_retracts: vec![],
                text_scalars: vec![],
                text_retracts: vec![],
                text_marks: vec![],
                tree_nodes: vec![],
                tree_placements: vec![],
                tree_retracts: vec![],
                roots: NormalizedRoots {
                    replicas: vec![],
                    anchors: roots.anchors.clone(),
                    revisions: vec![],
                    restore_origin: None,
                },
                semantic_root: format!("nc1_{}", "0".repeat(64)),
            },
            origin_groups: BTreeSet::new(),
            revision_frontiers: roots
                .revisions
                .iter()
                .cloned()
                .map(|revision| (revision.id.clone(), revision))
                .collect(),
        }
    }
    pub(crate) fn reopen(state: Checkpoint) -> Self {
        let mut subject = Self {
            state,
            origin_groups: BTreeSet::new(),
            revision_frontiers: BTreeMap::new(),
        };
        if let Some(origin) = &subject.state.roots.restore_origin {
            subject.origin_groups = subject.members_of(&origin.context_root);
        }
        subject
    }
    fn settlements(&self) -> BTreeMap<String, Settlement> {
        self.state
            .settled
            .iter()
            .cloned()
            .map(|item| (item.id.clone(), item))
            .collect()
    }
    fn available(&self, id: &str) -> bool {
        self.state
            .settled
            .iter()
            .find(|item| item.id == id)
            .is_some_and(|item| {
                item.outcome == SettlementOutcome::Applied
                    && (item.epoch == self.state.epoch || self.origin_groups.contains(id))
            })
    }
    pub(crate) fn deliver(&mut self, group: Group) -> Delivery {
        let bytes = research_group_fingerprint(&group);
        if let Some(prior) = self.state.settled.iter().find(|item| item.id == group.id) {
            return if prior.fingerprint == bytes {
                duplicate(prior)
            } else {
                Delivery::Rejected("identityConflict")
            };
        }
        if let Err(error) = validate_group_framing(&group) {
            return Delivery::Invalid(error);
        }
        if group.epoch != self.state.epoch {
            let fact = self.make_settlement_v3(
                &group,
                bytes,
                SettlementOutcome::Rejected,
                Some(RejectionCode::StaleEpoch),
            );
            self.state.settled.push(fact);
            self.advance_cursor();
            self.canonicalize();
            return Delivery::Rejected("staleEpoch");
        }
        if !group
            .dependency_group_ids
            .iter()
            .all(|id| self.available(id))
        {
            return Delivery::Rejected("missingDependency");
        }
        if let Some(error) = self.actor_admission(&group) {
            return Delivery::Invalid(error);
        }
        let mut staged = self.clone();
        if let Err(error) = staged.apply(&group) {
            if error == "limitExceeded" {
                let fact = self.make_settlement_v3(
                    &group,
                    bytes,
                    SettlementOutcome::Rejected,
                    Some(RejectionCode::LimitExceeded),
                );
                self.state.settled.push(fact);
                self.advance_cursor();
                self.canonicalize();
                return Delivery::Rejected("limitExceeded");
            }
            return Delivery::Invalid(error);
        }
        let fact = staged.make_settlement_v3(&group, bytes, SettlementOutcome::Applied, None);
        staged.state.settled.push(fact);
        staged.advance_cursor();
        staged.canonicalize();
        *self = staged;
        Delivery::Applied
    }
    pub(crate) fn checkpoint(&self) -> Checkpoint {
        let mut canonical = self.clone();
        canonical.refresh_checkpoint();
        canonical.state
    }
    #[allow(
        dead_code,
        reason = "only the checkpoint-candidate integration lane drives push bounds"
    )]
    pub(crate) fn deliver_push(&mut self, groups: Vec<Group>) -> Delivery {
        let mut staged = self.clone();
        let before = staged.coverage_edge_count();
        for group in groups {
            let result = staged.deliver(group);
            if result != Delivery::Applied {
                return result;
            }
            if staged.coverage_edge_count() - before > 16_384 {
                return Delivery::Rejected("limitExceeded");
            }
        }
        *self = staged;
        Delivery::Applied
    }
    pub(crate) fn restore(&mut self, id: &str, next: &str) {
        let revision = self
            .state
            .roots
            .revisions
            .iter()
            .find(|root| root.id == id)
            .unwrap()
            .clone();
        let origins = self.members_of(&revision.context_root);
        self.origin_groups.clone_from(&origins);
        self.state.epoch = next.to_owned();
        let context = self
            .state
            .causal_contexts
            .iter()
            .find(|context| context.root == revision.context_root)
            .expect("revision context");
        self.state.roots.restore_origin = Some(NormalizedRestoreOrigin {
            revision: id.to_owned(),
            context_root: revision.context_root,
            semantic_root: revision.semantic_root,
            max_height: context.max_height,
        })
    }
    fn canonicalize(&mut self) {
        self.state
            .root_containers
            .sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        self.state
            .settled
            .sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        sort_facts(&mut self.state.visibility);
        sort_facts(&mut self.state.containers);
        sort_facts(&mut self.state.values);
        sort_facts(&mut self.state.counts);
        sort_facts(&mut self.state.set_adds);
        sort_facts(&mut self.state.set_retracts);
        sort_facts(&mut self.state.map_assignments);
        sort_facts(&mut self.state.map_retracts);
        sort_facts(&mut self.state.sequence_values);
        sort_facts(&mut self.state.sequence_placements);
        sort_facts(&mut self.state.sequence_retracts);
        sort_facts(&mut self.state.text_scalars);
        sort_facts(&mut self.state.text_retracts);
        sort_facts(&mut self.state.text_marks);
        sort_facts(&mut self.state.tree_nodes);
        sort_facts(&mut self.state.tree_placements);
        sort_facts(&mut self.state.tree_retracts)
    }

    fn advance_cursor(&mut self) {
        let cursor = self
            .state
            .through_cursor
            .parse::<u64>()
            .expect("canonical cursor")
            .checked_add(1)
            .expect("test cursor exhaustion");
        self.state.through_cursor = cursor.to_string();
    }

    fn context_for_members(
        &mut self,
        members: impl IntoIterator<Item = String>,
        epoch: &str,
    ) -> CausalContext {
        let settlements = self.settlements();
        let context = derive_causal_context(
            &self.state.lineage,
            epoch,
            members
                .into_iter()
                .filter_map(|id| settlements.get(&id).cloned()),
        );
        if !self
            .state
            .causal_contexts
            .iter()
            .any(|stored| stored.root == context.root)
        {
            self.state.causal_contexts.push(context.clone());
            sort_facts(&mut self.state.causal_contexts);
        }
        context
    }

    fn members_of(&self, context_root: &str) -> BTreeSet<String> {
        let context = self
            .state
            .causal_contexts
            .iter()
            .find(|context| context.root == context_root)
            .expect("known context");
        self.state
            .settled
            .iter()
            .filter(|settlement| {
                if settlement.outcome != SettlementOutcome::Applied
                    || settlement.lineage != self.state.lineage
                {
                    return false;
                }
                let through = context
                    .actors
                    .iter()
                    .find(|actor| actor.actor_id == settlement.actor_id)
                    .map(|actor| actor.through_counter.parse::<u64>().expect("canonical"));
                let counter = settlement
                    .id
                    .rsplit_once(':')
                    .expect("validated")
                    .1
                    .parse::<u64>()
                    .expect("canonical");
                through.is_some_and(|through| counter <= through)
            })
            .map(|settlement| settlement.id.clone())
            .collect()
    }

    fn causal_closure_v3(&self, frontier: &[String]) -> BTreeSet<String> {
        fn visit(subject: &NormalizedSubject, id: &str, result: &mut BTreeSet<String>) {
            if !result.insert(id.to_owned()) {
                return;
            }
            let settlement = subject
                .state
                .settled
                .iter()
                .find(|settlement| settlement.id == id)
                .expect("causal settlement");
            assert_eq!(settlement.outcome, SettlementOutcome::Applied);
            for dependency in subject.members_of(&settlement.context_root) {
                visit(subject, &dependency, result);
            }
        }
        let mut result = BTreeSet::new();
        for id in frontier {
            visit(self, id, &mut result);
        }
        result
    }

    fn make_settlement_v3(
        &mut self,
        group: &Group,
        fingerprint: String,
        outcome: SettlementOutcome,
        code: Option<RejectionCode>,
    ) -> Settlement {
        let height = group
            .dependency_group_ids
            .iter()
            .filter_map(|id| {
                self.state
                    .settled
                    .iter()
                    .find(|settlement| settlement.id == *id)
                    .map(|settlement| settlement.height)
            })
            .max()
            .map_or(0, |height| height + 1);
        let members = self.causal_closure_v3(&group.dependency_group_ids);
        let context = self.context_for_members(members, &group.epoch);
        Settlement {
            id: group.id.clone(),
            lineage: self.state.lineage.clone(),
            actor_id: group.actor_id.clone(),
            fingerprint,
            epoch: group.epoch.clone(),
            context_root: context.root,
            dependency_group_ids: group.dependency_group_ids.clone(),
            height,
            kind: group_kind(group),
            outcome,
            code,
        }
    }

    fn actor_admission(&mut self, group: &Group) -> Option<String> {
        let active = self
            .state
            .settled
            .iter()
            .filter(|settlement| {
                settlement.outcome == SettlementOutcome::Applied
                    && (settlement.epoch == self.state.epoch
                        || self.origin_groups.contains(&settlement.id))
            })
            .map(|settlement| settlement.id.clone())
            .collect::<Vec<_>>();
        let epoch = self.state.epoch.clone();
        let host = self.context_for_members(active, &epoch);
        let author_members = self.causal_closure_v3(&group.dependency_group_ids);
        let author = self.context_for_members(author_members, &epoch);
        let counter = |context: &CausalContext| {
            context
                .actors
                .iter()
                .find(|actor| actor.actor_id == group.actor_id)
                .map(|actor| actor.through_counter.parse::<u64>().expect("canonical"))
        };
        let host_counter = counter(&host);
        let author_counter = counter(&author);
        if host_counter
            .is_some_and(|through| group.counter.parse::<u64>().expect("canonical") <= through)
        {
            return Some("actorGapSealed".to_owned());
        }
        (author_counter != host_counter).then(|| "actorChainFork".to_owned())
    }

    fn semantic_snapshot_root(&self, context_root: &str) -> String {
        let members = self.members_of(context_root);
        let filtered = |contributor: &str| members.contains(contributor);
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Snapshot<'a> {
            context_root: &'a str,
            containers: Vec<&'a ContainerFact>,
            values: Vec<&'a ValueFact>,
            counts: Vec<&'a CountFact>,
            set_adds: Vec<&'a SetAddFact>,
            set_retracts: Vec<&'a RetractionFact>,
            map_assignments: Vec<&'a MapAssignFact>,
            map_retracts: Vec<&'a RetractionFact>,
            sequence_values: Vec<&'a SequenceValueFact>,
            sequence_placements: Vec<&'a SequencePlacementFact>,
            text_scalars: Vec<&'a ScalarFact>,
            tree_nodes: Vec<&'a TreeNodeFact>,
            tree_placements: Vec<&'a TreePlacementFact>,
        }
        let mut snapshot = Snapshot {
            context_root,
            containers: self
                .state
                .containers
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            values: self
                .state
                .values
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            counts: self
                .state
                .counts
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            set_adds: self
                .state
                .set_adds
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            set_retracts: self
                .state
                .set_retracts
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            map_assignments: self
                .state
                .map_assignments
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            map_retracts: self
                .state
                .map_retracts
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            sequence_values: self
                .state
                .sequence_values
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            sequence_placements: self
                .state
                .sequence_placements
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            text_scalars: self
                .state
                .text_scalars
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            tree_nodes: self
                .state
                .tree_nodes
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
            tree_placements: self
                .state
                .tree_placements
                .iter()
                .filter(|fact| filtered(&fact.contributor))
                .collect(),
        };
        macro_rules! sort {
            ($field:ident) => {
                snapshot
                    .$field
                    .sort_by_cached_key(|fact| serde_json::to_vec(fact).expect("fact"));
            };
        }
        sort!(containers);
        sort!(values);
        sort!(counts);
        sort!(set_adds);
        sort!(set_retracts);
        sort!(map_assignments);
        sort!(map_retracts);
        sort!(sequence_values);
        sort!(sequence_placements);
        sort!(text_scalars);
        sort!(tree_nodes);
        sort!(tree_placements);
        normalized_digest(&snapshot)
    }

    fn refresh_checkpoint(&mut self) {
        self.canonicalize();
        let active = self
            .state
            .settled
            .iter()
            .filter(|settlement| {
                settlement.outcome == SettlementOutcome::Applied
                    && (settlement.epoch == self.state.epoch
                        || self.origin_groups.contains(&settlement.id))
            })
            .map(|settlement| settlement.id.clone())
            .collect::<Vec<_>>();
        let epoch = self.state.epoch.clone();
        let current = self.context_for_members(active, &epoch);
        self.state.current_context_root.clone_from(&current.root);

        if !self.revision_frontiers.is_empty() {
            let frontiers = self.revision_frontiers.clone();
            let mut revisions = Vec::new();
            for (id, revision) in frontiers {
                if revision.frontier.iter().any(|group| {
                    !self.state.settled.iter().any(|settlement| {
                        settlement.id == *group && settlement.outcome == SettlementOutcome::Applied
                    })
                }) {
                    continue;
                }
                let members = self.causal_closure_v3(&revision.frontier);
                let context = self.context_for_members(members, &revision.epoch);
                revisions.push(NormalizedRevisionRoot {
                    id,
                    epoch: revision.epoch,
                    context_root: context.root.clone(),
                    semantic_root: self.semantic_snapshot_root(&context.root),
                });
            }
            revisions.sort_by(|left, right| left.id.as_bytes().cmp(right.id.as_bytes()));
            self.state.roots.revisions = revisions;
        }
        self.state.family_directory_root = self.state.family_directory_digest();
        let retained = std::iter::once(self.state.current_context_root.as_str())
            .chain(
                self.state
                    .settled
                    .iter()
                    .map(|settlement| settlement.context_root.as_str()),
            )
            .chain(
                self.state
                    .roots
                    .replicas
                    .iter()
                    .map(|root| root.context_root.as_str()),
            )
            .chain(
                self.state
                    .roots
                    .revisions
                    .iter()
                    .map(|root| root.context_root.as_str()),
            )
            .chain(
                self.state
                    .roots
                    .restore_origin
                    .iter()
                    .map(|root| root.context_root.as_str()),
            )
            .collect::<BTreeSet<_>>();
        self.state
            .causal_contexts
            .retain(|context| retained.contains(context.root.as_str()));
        sort_facts(&mut self.state.causal_contexts);
        self.state.semantic_root = self.state.semantic_digest();
        for settlement in &mut self.state.settled {
            settlement.dependency_group_ids.clear();
        }
    }
    fn contributor_active(&self, id: &str) -> bool {
        self.state
            .settled
            .iter()
            .find(|item| item.id == id)
            .is_some_and(|item| {
                item.outcome == SettlementOutcome::Applied
                    && (item.epoch == self.state.epoch || self.origin_groups.contains(id))
            })
    }
    fn visible_at(&self, id: &str, cut: Option<&BTreeSet<String>>) -> bool {
        self.state
            .visibility
            .iter()
            .filter(|fact| {
                fact.group_id == id
                    && self.contributor_active(&fact.contributor)
                    && cut.is_none_or(|ids| ids.contains(&fact.contributor))
            })
            .max_by(|a, b| compare_priority(&a.priority, &b.priority))
            .is_none_or(|fact| fact.visible)
    }
    fn visible(&self, id: &str) -> bool {
        self.contributor_active(id) && self.visible_at(id, None)
    }
    fn priority(&self, group: &Group, ordinal: usize) -> Result<Priority, String> {
        Ok(Priority {
            height: group
                .dependency_group_ids
                .iter()
                .filter_map(|id| {
                    self.state
                        .settled
                        .iter()
                        .find(|item| item.id == *id)
                        .map(|item| item.height)
                })
                .max()
                .map_or(0, |height| height + 1),
            actor_id: group.actor_id.clone(),
            counter: group.counter.clone(),
            ordinal: u8::try_from(ordinal)
                .map_err(|_| "operation ordinal exceeds u8".to_owned())?,
        })
    }
    fn causal_ref(
        &self,
        contributor: &str,
        operation: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> bool {
        causal.contains(contributor)
            || (contributor == group.id
                && operation_ordinal(operation).is_some_and(|value| value < ordinal))
    }
    fn require_container(
        &self,
        id: &str,
        expected: ContainerKind,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(), String> {
        let kind = self
            .state
            .root_containers
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.kind)
            .or_else(|| {
                self.state.containers.iter().find_map(|fact| {
                    (fact.operation == id
                        && self.causal_ref(
                            &fact.contributor,
                            &fact.operation,
                            causal,
                            group,
                            ordinal,
                        ))
                    .then_some(fact.kind)
                })
            })
            .ok_or_else(|| format!("container {id} is not causal"))?;
        if kind != expected {
            return Err(format!("container {id} has the wrong kind"));
        }
        Ok(())
    }
    fn require_sequence_element(
        &self,
        container_id: &str,
        id: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(), String> {
        self.state
            .sequence_values
            .iter()
            .find(|fact| {
                fact.container_id == container_id
                    && fact.element_id == id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
            })
            .map(|_| ())
            .ok_or_else(|| format!("sequence element {id} is not causal"))
    }
    fn require_sequence_placement(
        &self,
        container_id: &str,
        id: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(), String> {
        self.state
            .sequence_placements
            .iter()
            .find(|fact| {
                fact.container_id == container_id
                    && fact.operation == id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
            })
            .map(|_| ())
            .ok_or_else(|| format!("sequence placement {id} is not causal"))
    }
    fn require_scalar(
        &self,
        container_id: &str,
        id: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(), String> {
        self.state
            .text_scalars
            .iter()
            .find(|fact| {
                fact.container_id == container_id
                    && fact.scalar_id == id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
            })
            .map(|_| ())
            .ok_or_else(|| format!("text scalar {id} is not causal"))
    }
    fn require_tree_node(
        &self,
        container_id: &str,
        id: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(), String> {
        self.state
            .tree_nodes
            .iter()
            .find(|fact| {
                fact.container_id == container_id
                    && fact.node_id == id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
            })
            .map(|_| ())
            .ok_or_else(|| format!("tree node {id} is not causal"))
    }
    fn require_tree_placement(
        &self,
        container_id: &str,
        id: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(), String> {
        self.state
            .tree_placements
            .iter()
            .find(|fact| {
                fact.container_id == container_id
                    && fact.operation == id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
            })
            .map(|_| ())
            .ok_or_else(|| format!("tree placement {id} is not causal"))
    }
    fn coverage_edge_count(&self) -> usize {
        self.state
            .set_retracts
            .iter()
            .chain(&self.state.map_retracts)
            .map(|fact| fact.covers.len())
            .sum()
    }
    fn retracted_at_cut(
        &self,
        facts: &[RetractionFact],
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> BTreeSet<String> {
        facts
            .iter()
            .filter(|fact| {
                (causal.contains(&fact.contributor)
                    || (fact.contributor == group.id
                        && operation_ordinal(&fact.operation).is_some_and(|value| value < ordinal)))
                    && self.visible_at(&fact.contributor, Some(causal))
            })
            .flat_map(|fact| fact.covers.iter().cloned())
            .collect()
    }
    fn text_at_cut(
        &self,
        container_id: &str,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Vec<ScalarFact> {
        let known = self
            .state
            .text_scalars
            .iter()
            .filter(|fact| {
                fact.container_id == container_id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut children = BTreeMap::<Option<String>, Vec<ScalarFact>>::new();
        for fact in known {
            children
                .entry(fact.after_scalar_id.clone())
                .or_default()
                .push(fact);
        }
        for facts in children.values_mut() {
            facts.sort_by(|left, right| compare_priority(&right.priority, &left.priority));
        }
        fn visit(
            anchor: Option<&str>,
            children: &BTreeMap<Option<String>, Vec<ScalarFact>>,
            output: &mut Vec<ScalarFact>,
        ) {
            for fact in children
                .get(&anchor.map(str::to_owned))
                .into_iter()
                .flatten()
            {
                output.push(fact.clone());
                visit(Some(&fact.scalar_id), children, output);
            }
        }
        let mut ordered = Vec::new();
        visit(None, &children, &mut ordered);
        let removed = self
            .state
            .text_retracts
            .iter()
            .filter(|fact| {
                fact.container_id == container_id
                    && self.causal_ref(&fact.contributor, &fact.operation, causal, group, ordinal)
                    && self.visible_at(&fact.contributor, Some(causal))
            })
            .flat_map(|fact| fact.scalar_ids.iter().cloned())
            .collect::<BTreeSet<_>>();
        ordered
            .into_iter()
            .filter(|fact| {
                self.visible_at(&fact.contributor, Some(causal))
                    && !removed.contains(&fact.scalar_id)
            })
            .collect()
    }
    fn mark_anchors(
        &self,
        container_id: &str,
        scalar_ids: &[String],
        affinity: TextMarkAffinity,
        causal: &BTreeSet<String>,
        group: &Group,
        ordinal: usize,
    ) -> Result<(TextBoundary, TextBoundary), String> {
        let visible = self.text_at_cut(container_id, causal, group, ordinal);
        let first = visible
            .iter()
            .position(|fact| Some(&fact.scalar_id) == scalar_ids.first())
            .ok_or_else(|| "text mark start is not visible".to_owned())?;
        let last = visible
            .iter()
            .position(|fact| Some(&fact.scalar_id) == scalar_ids.last())
            .ok_or_else(|| "text mark end is not visible".to_owned())?;
        if last < first
            || visible[first..=last]
                .iter()
                .map(|fact| &fact.scalar_id)
                .ne(scalar_ids)
        {
            return Err("text mark range is not contiguous".to_owned());
        }
        let start = match affinity.start {
            MarkBoundaryAffinity::Fixed => TextBoundary::Right {
                scalar_id: visible[first].scalar_id.clone(),
            },
            MarkBoundaryAffinity::Expand if first == 0 => TextBoundary::Start,
            MarkBoundaryAffinity::Expand => TextBoundary::Left {
                scalar_id: visible[first - 1].scalar_id.clone(),
            },
        };
        let end = match affinity.end {
            MarkBoundaryAffinity::Fixed => TextBoundary::Left {
                scalar_id: visible[last].scalar_id.clone(),
            },
            MarkBoundaryAffinity::Expand if last + 1 == visible.len() => TextBoundary::End,
            MarkBoundaryAffinity::Expand => TextBoundary::Right {
                scalar_id: visible[last + 1].scalar_id.clone(),
            },
        };
        Ok((start, end))
    }
    fn apply(&mut self, group: &Group) -> Result<(), String> {
        let causal = self.causal_closure_v3(&group.dependency_group_ids);
        let coverage_before = self.coverage_edge_count();
        let controls = group
            .operations
            .iter()
            .filter(|op| matches!(op, Operation::GroupVisibilityAssign { .. }))
            .count();
        if controls != 0 && controls != group.operations.len() {
            return Err("mixed visibility group".to_owned());
        }
        for (ordinal, operation) in group.operations.iter().enumerate() {
            self.apply_operation(
                group,
                operation,
                self.priority(group, ordinal)?,
                &causal,
                ordinal,
            )?
        }
        if self.coverage_edge_count() - coverage_before > 8_192 {
            return Err("limitExceeded".to_owned());
        }
        Ok(())
    }
    fn apply_operation(
        &mut self,
        group: &Group,
        operation: &Operation,
        priority: Priority,
        causal: &BTreeSet<String>,
        ordinal: usize,
    ) -> Result<(), String> {
        let contributor = group.id.clone();
        match operation {
            Operation::ContainerCreate { id, kind, owner } => {
                if !owner.path.is_empty() {
                    return Err("research owner path must be empty".to_owned());
                }
                let owner_operation = group
                    .operations
                    .iter()
                    .find(|operation| operation.id() == owner.operation_id)
                    .ok_or_else(|| {
                        format!("owner operation {} is not local", owner.operation_id)
                    })?;
                if !matches!(
                    owned_value(owner_operation),
                    Some(CanonicalValue::Container { container_id: target, kind: target_kind })
                        if target == id && target_kind == kind
                ) || group
                    .operations
                    .iter()
                    .filter_map(owned_value)
                    .map(|value| container_reference_count(value, id))
                    .sum::<usize>()
                    != 1
                {
                    return Err(format!("container {id} has an invalid unique owner"));
                }
                self.state.containers.push(ContainerFact {
                    contributor,
                    operation: id.clone(),
                    kind: *kind,
                    owner_operation: owner.operation_id.clone(),
                })
            }
            Operation::RegisterAssign {
                id,
                container_id,
                value,
            } => {
                self.require_container(
                    container_id,
                    ContainerKind::Register,
                    causal,
                    group,
                    ordinal,
                )?;
                self.state.values.push(ValueFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    value: value.clone(),
                })
            }
            Operation::CountAdd {
                id,
                container_id,
                delta,
            } => {
                self.require_container(container_id, ContainerKind::Count, causal, group, ordinal)?;
                delta
                    .parse::<BigInt>()
                    .map_err(|_| "bad delta".to_owned())?;
                self.state.counts.push(CountFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    delta: delta.clone(),
                })
            }
            Operation::SetAdd {
                id,
                container_id,
                value,
            } => {
                self.require_container(container_id, ContainerKind::Set, causal, group, ordinal)?;
                self.state.set_adds.push(SetAddFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    value: value.clone(),
                })
            }
            Operation::SetRetract {
                id,
                container_id,
                value,
            } => {
                self.require_container(container_id, ContainerKind::Set, causal, group, ordinal)?;
                let removed =
                    self.retracted_at_cut(&self.state.set_retracts, causal, group, ordinal);
                let subject = canonical_value(value);
                let mut covers = self
                    .state
                    .set_adds
                    .iter()
                    .filter(|fact| {
                        fact.container_id == *container_id
                            && canonical_value(&fact.value) == subject
                            && (causal.contains(&fact.contributor)
                                || (fact.contributor == group.id
                                    && operation_ordinal(&fact.operation)
                                        .is_some_and(|value| value < ordinal)))
                            && self.visible_at(&fact.contributor, Some(causal))
                            && !removed.contains(&fact.operation)
                    })
                    .map(|fact| fact.operation.clone())
                    .collect::<Vec<_>>();
                covers.sort();
                if covers.len() > 4_096 {
                    return Err("limitExceeded".to_owned());
                }
                self.state.set_retracts.push(RetractionFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    subject,
                    covers,
                })
            }
            Operation::MapAssign {
                id,
                container_id,
                key,
                value,
            } => {
                self.require_container(container_id, ContainerKind::Map, causal, group, ordinal)?;
                self.state.map_assignments.push(MapAssignFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    key: key.clone(),
                    value: value.clone(),
                })
            }
            Operation::MapRetract {
                id,
                container_id,
                key,
            } => {
                self.require_container(container_id, ContainerKind::Map, causal, group, ordinal)?;
                let removed =
                    self.retracted_at_cut(&self.state.map_retracts, causal, group, ordinal);
                let mut covers = self
                    .state
                    .map_assignments
                    .iter()
                    .filter(|fact| {
                        fact.container_id == *container_id
                            && fact.key == *key
                            && (causal.contains(&fact.contributor)
                                || (fact.contributor == group.id
                                    && operation_ordinal(&fact.operation)
                                        .is_some_and(|value| value < ordinal)))
                            && self.visible_at(&fact.contributor, Some(causal))
                            && !removed.contains(&fact.operation)
                    })
                    .map(|fact| fact.operation.clone())
                    .collect::<Vec<_>>();
                covers.sort();
                if covers.len() > 4_096 {
                    return Err("limitExceeded".to_owned());
                }
                self.state.map_retracts.push(RetractionFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    subject: key.clone(),
                    covers,
                })
            }
            Operation::SequenceInsert {
                id,
                container_id,
                element_id,
                after_position_id,
                value,
            } => {
                self.require_container(
                    container_id,
                    ContainerKind::Sequence,
                    causal,
                    group,
                    ordinal,
                )?;
                if let Some(after) = after_position_id {
                    self.require_sequence_placement(container_id, after, causal, group, ordinal)?
                }
                if id != element_id {
                    return Err("sequence insert identity mismatch".to_owned());
                }
                self.state.sequence_values.push(SequenceValueFact {
                    contributor: contributor.clone(),
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    element_id: element_id.clone(),
                    value: value.clone(),
                });
                self.state.sequence_placements.push(SequencePlacementFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    element_id: element_id.clone(),
                    after_position_id: after_position_id.clone(),
                })
            }
            Operation::SequenceMove {
                id,
                container_id,
                element_id,
                after_position_id,
            } => {
                self.require_sequence_element(container_id, element_id, causal, group, ordinal)?;
                if let Some(after) = after_position_id {
                    self.require_sequence_placement(container_id, after, causal, group, ordinal)?
                }
                self.state.sequence_placements.push(SequencePlacementFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    element_id: element_id.clone(),
                    after_position_id: after_position_id.clone(),
                })
            }
            Operation::SequenceRetract {
                id,
                container_id,
                element_id,
            } => {
                self.require_sequence_element(container_id, element_id, causal, group, ordinal)?;
                self.state.sequence_retracts.push(SequenceRetractFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    element_id: element_id.clone(),
                })
            }
            Operation::TextInsert {
                id,
                container_id,
                after_scalar_id: after,
                text,
            } => {
                self.require_container(container_id, ContainerKind::Text, causal, group, ordinal)?;
                if let Some(anchor) = after {
                    self.require_scalar(container_id, anchor, causal, group, ordinal)?
                }
                let mut previous = after.clone();
                for (offset, value) in text.chars().enumerate() {
                    let scalar = format!("{id}/{offset}");
                    self.state.text_scalars.push(ScalarFact {
                        contributor: contributor.clone(),
                        priority: priority.clone(),
                        operation: id.clone(),
                        container_id: container_id.clone(),
                        scalar_id: scalar.clone(),
                        after_scalar_id: previous,
                        value,
                    });
                    previous = Some(scalar)
                }
            }
            Operation::TextRetract {
                id,
                container_id,
                scalar_ids: items,
            } => {
                for item in items {
                    self.require_scalar(container_id, item, causal, group, ordinal)?
                }
                let mut scalars = items.clone();
                scalars.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
                self.state.text_retracts.push(TextRetractFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    scalar_ids: scalars,
                })
            }
            Operation::TextMarkAssign {
                id,
                container_id,
                scalar_ids: items,
                key,
                value,
                affinity,
            } => {
                for item in items {
                    self.require_scalar(container_id, item, causal, group, ordinal)?
                }
                let mut scalars = items.clone();
                scalars.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
                let affinity =
                    affinity.ok_or_else(|| "text mark affinity is required".to_owned())?;
                let (start_anchor, end_anchor) =
                    self.mark_anchors(container_id, items, affinity, causal, group, ordinal)?;
                self.state.text_marks.push(MarkFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    scalar_ids: scalars,
                    key: key.clone(),
                    value: Some(value.clone()),
                    affinity,
                    start_anchor,
                    end_anchor,
                })
            }
            Operation::TextMarkRetract {
                id,
                container_id,
                scalar_ids: items,
                key,
                affinity,
            } => {
                for item in items {
                    self.require_scalar(container_id, item, causal, group, ordinal)?
                }
                let mut scalars = items.clone();
                scalars.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
                let affinity =
                    affinity.ok_or_else(|| "text mark affinity is required".to_owned())?;
                let (start_anchor, end_anchor) =
                    self.mark_anchors(container_id, items, affinity, causal, group, ordinal)?;
                self.state.text_marks.push(MarkFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    scalar_ids: scalars,
                    key: key.clone(),
                    value: None,
                    affinity,
                    start_anchor,
                    end_anchor,
                })
            }
            Operation::TreeInsert {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                value,
            } => {
                self.require_container(container_id, ContainerKind::Tree, causal, group, ordinal)?;
                if id != node_id {
                    return Err("tree insert identity mismatch".to_owned());
                }
                if let Some(parent_node_id) = parent_node_id {
                    self.require_tree_node(container_id, parent_node_id, causal, group, ordinal)?
                }
                if let Some(after) = after_position_id {
                    self.require_tree_placement(container_id, after, causal, group, ordinal)?
                }
                self.state.tree_nodes.push(TreeNodeFact {
                    contributor: contributor.clone(),
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    node_id: node_id.clone(),
                    value: value.clone(),
                });
                self.state.tree_placements.push(TreePlacementFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    node_id: node_id.clone(),
                    parent_node_id: parent_node_id.clone(),
                    after_position_id: after_position_id.clone(),
                })
            }
            Operation::TreeMove {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
            } => {
                self.require_tree_node(container_id, node_id, causal, group, ordinal)?;
                if let Some(parent_node_id) = parent_node_id {
                    self.require_tree_node(container_id, parent_node_id, causal, group, ordinal)?
                }
                if let Some(after) = after_position_id {
                    self.require_tree_placement(container_id, after, causal, group, ordinal)?
                }
                self.state.tree_placements.push(TreePlacementFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    node_id: node_id.clone(),
                    parent_node_id: parent_node_id.clone(),
                    after_position_id: after_position_id.clone(),
                })
            }
            Operation::TreeRetract {
                id,
                container_id,
                node_id,
            } => {
                self.require_tree_node(container_id, node_id, causal, group, ordinal)?;
                self.state.tree_retracts.push(TreeRetractFact {
                    contributor,
                    operation: id.clone(),
                    container_id: container_id.clone(),
                    node_id: node_id.clone(),
                })
            }
            Operation::GroupVisibilityAssign {
                id,
                group_id: target,
                visible,
            } => {
                let target_fact = self
                    .state
                    .settled
                    .iter()
                    .find(|item| item.id == *target)
                    .ok_or_else(|| format!("visibility target {target} absent"))?;
                if target_fact.kind != SettlementKind::Ordinary
                    || target_fact.actor_id != group.actor_id
                    || !causal.contains(target)
                {
                    return Err(
                        "visibility target must be ordinary, same actor, and causally prior"
                            .to_owned(),
                    );
                }
                self.state.visibility.push(VisibilityFact {
                    contributor,
                    priority,
                    operation: id.clone(),
                    group_id: target.clone(),
                    visible: *visible,
                })
            }
        }
        Ok(())
    }
}

impl NormalizedSubject {
    fn map_winners(&self, container_id: &str) -> BTreeMap<String, MapAssignFact> {
        let removed = self
            .state
            .map_retracts
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .flat_map(|fact| fact.covers.iter().cloned())
            .collect::<BTreeSet<_>>();
        let mut winners = BTreeMap::<String, MapAssignFact>::new();
        for fact in self.state.map_assignments.iter().filter(|fact| {
            fact.container_id == container_id
                && self.visible(&fact.contributor)
                && !removed.contains(&fact.operation)
        }) {
            if winners
                .get(&fact.key)
                .is_none_or(|prior| compare_priority(&prior.priority, &fact.priority).is_lt())
            {
                winners.insert(fact.key.clone(), fact.clone());
            }
        }
        winners
    }
    fn sequence_winners(&self, container_id: &str) -> BTreeMap<String, SequencePlacementFact> {
        let visible_elements = self
            .state
            .sequence_values
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .map(|fact| fact.element_id.as_str())
            .collect::<BTreeSet<_>>();
        let mut winners = BTreeMap::<String, SequencePlacementFact>::new();
        for fact in self.state.sequence_placements.iter().filter(|fact| {
            fact.container_id == container_id
                && visible_elements.contains(fact.element_id.as_str())
                && self.visible(&fact.contributor)
        }) {
            if winners
                .get(&fact.element_id)
                .is_none_or(|prior| compare_priority(&prior.priority, &fact.priority).is_lt())
            {
                winners.insert(fact.element_id.clone(), fact.clone());
            }
        }
        winners
    }
    fn active_containers(&self) -> BTreeSet<String> {
        let mut active = self
            .state
            .root_containers
            .iter()
            .map(|item| item.id.clone())
            .collect::<BTreeSet<_>>();
        loop {
            let mut changed = false;
            for created in &self.state.containers {
                if active.contains(&created.operation) {
                    continue;
                }
                if let Some(owner) = self
                    .state
                    .map_assignments
                    .iter()
                    .find(|fact| fact.operation == created.owner_operation)
                {
                    if active.contains(&owner.container_id)
                        && self
                            .map_winners(&owner.container_id)
                            .get(&owner.key)
                            .is_some_and(|winner| winner.operation == owner.operation)
                    {
                        changed |= active.insert(created.operation.clone())
                    }
                }
            }
            if !changed {
                return active;
            }
        }
    }
    fn selected_tree(&self, container_id: &str) -> BTreeMap<String, TreePlacementFact> {
        let visible_nodes = self
            .state
            .tree_nodes
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .map(|fact| fact.node_id.as_str())
            .collect::<BTreeSet<_>>();
        let mut candidates = BTreeMap::<String, Vec<TreePlacementFact>>::new();
        for fact in self.state.tree_placements.iter().filter(|fact| {
            fact.container_id == container_id
                && visible_nodes.contains(fact.node_id.as_str())
                && self.visible(&fact.contributor)
        }) {
            candidates
                .entry(fact.node_id.clone())
                .or_default()
                .push(fact.clone())
        }
        for facts in candidates.values_mut() {
            facts.sort_by(|a, b| compare_priority(&b.priority, &a.priority))
        }
        let mut indexes = candidates
            .keys()
            .map(|node_id| (node_id.clone(), 0_usize))
            .collect::<BTreeMap<_, _>>();
        loop {
            let mut cycle = None;
            for start in candidates.keys() {
                let mut path = Vec::new();
                let mut positions = BTreeMap::new();
                let mut cursor = Some(start.clone());
                while let Some(node_id) = cursor {
                    if !candidates.contains_key(&node_id) {
                        break;
                    }
                    if let Some(position) = positions.get(&node_id) {
                        cycle = Some(path[*position..].to_vec());
                        break;
                    }
                    positions.insert(node_id.clone(), path.len());
                    path.push(node_id.clone());
                    cursor = candidates
                        .get(&node_id)
                        .and_then(|facts| facts.get(indexes[&node_id]))
                        .and_then(|fact| fact.parent_node_id.clone())
                }
                if cycle.is_some() {
                    break;
                }
            }
            let Some(cycle) = cycle else { break };
            let loser = cycle
                .into_iter()
                .min_by(|a, b| {
                    let left = &candidates[a][indexes[a]];
                    let right = &candidates[b][indexes[b]];
                    compare_priority(&left.priority, &right.priority)
                })
                .unwrap();
            *indexes.get_mut(&loser).unwrap() += 1;
        }
        candidates
            .into_iter()
            .filter_map(|(node_id, facts)| {
                facts
                    .get(indexes[&node_id])
                    .cloned()
                    .map(|fact| (node_id, fact))
            })
            .collect()
    }
    pub(crate) fn observe(&self) -> Value {
        let active = self.active_containers();
        let mut output = serde_json::Map::new();
        for container_id in &active {
            output.insert(
                container_id.clone(),
                self.observe_container(container_id, &active),
            );
        }
        Value::Object(output)
    }
    fn observe_container(&self, container_id: &str, active: &BTreeSet<String>) -> Value {
        let kind = self
            .state
            .root_containers
            .iter()
            .find(|item| item.id == container_id)
            .map(|item| item.kind)
            .or_else(|| {
                self.state
                    .containers
                    .iter()
                    .find(|item| item.operation == container_id)
                    .map(|item| item.kind)
            })
            .unwrap();
        match kind {
            ContainerKind::Register => self.observe_value(container_id),
            ContainerKind::Count => self.observe_count(container_id),
            ContainerKind::Set => self.observe_set(container_id),
            ContainerKind::Map => self.observe_map(container_id, active),
            ContainerKind::Sequence => self.observe_sequence(container_id),
            ContainerKind::Text => self.observe_text(container_id),
            ContainerKind::Tree => self.observe_tree(container_id),
        }
    }
    fn observe_value(&self, container_id: &str) -> Value {
        self.state
            .values
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .max_by(|a, b| compare_priority(&a.priority, &b.priority))
            .map_or_else(
                || json!({"kind":"register","assigned":false}),
                |fact| json!({"kind":"register","assigned":true,"value":fact.value}),
            )
    }
    fn observe_count(&self, container_id: &str) -> Value {
        let value = self
            .state
            .counts
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .fold(BigInt::from(0), |sum, fact| {
                sum + fact.delta.parse::<BigInt>().unwrap()
            });
        json!({"kind":"count","value":value.to_string()})
    }
    fn observe_set(&self, container_id: &str) -> Value {
        let removed = self
            .state
            .set_retracts
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .flat_map(|fact| fact.covers.iter().cloned())
            .collect::<BTreeSet<_>>();
        let mut values = BTreeMap::new();
        for fact in self.state.set_adds.iter().filter(|fact| {
            fact.container_id == container_id
                && self.visible(&fact.contributor)
                && !removed.contains(&fact.operation)
        }) {
            values.insert(canonical_value(&fact.value), fact.value.clone());
        }
        json!({"kind":"set","values":values.into_values().collect::<Vec<_>>()})
    }
    fn observe_map(&self, container_id: &str, active: &BTreeSet<String>) -> Value {
        let entries = self
            .map_winners(container_id)
            .into_iter()
            .filter(|(_, fact)| value_references_active(&fact.value, active))
            .map(|(key, fact)| json!({"key":key,"value":fact.value}))
            .collect::<Vec<_>>();
        json!({"kind":"map","entries":entries})
    }
    fn observe_sequence(&self, container_id: &str) -> Value {
        let values = self
            .state
            .sequence_values
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .map(|fact| (fact.element_id.clone(), fact.value.clone()))
            .collect::<BTreeMap<_, _>>();
        let removed = self
            .state
            .sequence_retracts
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .map(|fact| fact.element_id.clone())
            .collect::<BTreeSet<_>>();
        let winners = self.sequence_winners(container_id);
        let mut children = BTreeMap::<Option<String>, Vec<SequencePlacementFact>>::new();
        for fact in self
            .state
            .sequence_placements
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
        {
            children
                .entry(fact.after_position_id.clone())
                .or_default()
                .push(fact.clone())
        }
        for facts in children.values_mut() {
            facts.sort_by(|a, b| compare_priority(&b.priority, &a.priority))
        }
        fn visit(
            anchor: Option<&str>,
            children: &BTreeMap<Option<String>, Vec<SequencePlacementFact>>,
            winners: &BTreeMap<String, SequencePlacementFact>,
            removed: &BTreeSet<String>,
            output: &mut Vec<String>,
        ) {
            for fact in children
                .get(&anchor.map(str::to_owned))
                .into_iter()
                .flatten()
            {
                if winners
                    .get(&fact.element_id)
                    .is_some_and(|winner| winner.operation == fact.operation)
                    && !removed.contains(&fact.element_id)
                {
                    output.push(fact.element_id.clone())
                }
                visit(Some(&fact.operation), children, winners, removed, output)
            }
        }
        let mut ordered = Vec::new();
        visit(None, &children, &winners, &removed, &mut ordered);
        json!({"kind":"sequence","elements":ordered.into_iter().map(|id|json!({"id":id,"value":values[&id]})).collect::<Vec<_>>()})
    }
    fn text_retracted(&self, container_id: &str) -> BTreeSet<String> {
        self.state
            .text_retracts
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .flat_map(|fact| fact.scalar_ids.iter().cloned())
            .collect()
    }
    fn text_mark_covers(
        &self,
        mark: &MarkFact,
        scalar: &ScalarFact,
        topology: &[ScalarFact],
    ) -> bool {
        if mark.scalar_ids.contains(&scalar.scalar_id) {
            return true;
        }
        let settlement = self
            .state
            .settled
            .iter()
            .find(|item| item.id == mark.contributor)
            .expect("mark contributor is settled");
        let known = self
            .members_of(&settlement.context_root)
            .contains(&scalar.contributor)
            || (scalar.contributor == mark.contributor
                && operation_ordinal(&scalar.operation) < operation_ordinal(&mark.operation));
        if known {
            return false;
        }
        let boundary_index = |boundary: &TextBoundary| match boundary {
            TextBoundary::Start => 0,
            TextBoundary::End => topology.len(),
            TextBoundary::Left { scalar_id } => {
                topology
                    .iter()
                    .position(|fact| fact.scalar_id == *scalar_id)
                    .expect("left mark anchor is retained")
                    + 1
            }
            TextBoundary::Right { scalar_id } => topology
                .iter()
                .position(|fact| fact.scalar_id == *scalar_id)
                .expect("right mark anchor is retained"),
        };
        let scalar_index = topology
            .iter()
            .position(|fact| fact.scalar_id == scalar.scalar_id)
            .expect("scalar belongs to retained topology");
        (boundary_index(&mark.start_anchor)..boundary_index(&mark.end_anchor))
            .contains(&scalar_index)
    }
    fn observe_text(&self, container_id: &str) -> Value {
        let retracted = self.text_retracted(container_id);
        let mut children = BTreeMap::<Option<String>, Vec<ScalarFact>>::new();
        for fact in self.state.text_scalars.iter().filter(|fact| {
            fact.container_id == container_id && self.contributor_active(&fact.contributor)
        }) {
            children
                .entry(fact.after_scalar_id.clone())
                .or_default()
                .push(fact.clone())
        }
        for facts in children.values_mut() {
            facts.sort_by(|a, b| compare_priority(&b.priority, &a.priority))
        }
        fn visit(
            anchor: Option<&str>,
            children: &BTreeMap<Option<String>, Vec<ScalarFact>>,
            output: &mut Vec<ScalarFact>,
        ) {
            for fact in children
                .get(&anchor.map(str::to_owned))
                .into_iter()
                .flatten()
            {
                output.push(fact.clone());
                visit(Some(&fact.scalar_id), children, output)
            }
        }
        let mut topology = Vec::new();
        visit(None, &children, &mut topology);
        let visible = topology
            .iter()
            .filter(|fact| self.visible(&fact.contributor) && !retracted.contains(&fact.scalar_id))
            .cloned()
            .collect::<Vec<_>>();
        let mut marks = Vec::new();
        for scalar in &visible {
            let keys = self
                .state
                .text_marks
                .iter()
                .filter(|fact| {
                    fact.container_id == container_id
                        && self.text_mark_covers(fact, scalar, &topology)
                        && self.visible(&fact.contributor)
                })
                .map(|fact| fact.key.clone())
                .collect::<BTreeSet<_>>();
            for key in keys {
                if let Some(winner) = self
                    .state
                    .text_marks
                    .iter()
                    .filter(|fact| {
                        fact.container_id == container_id
                            && fact.key == key
                            && self.text_mark_covers(fact, scalar, &topology)
                            && self.visible(&fact.contributor)
                    })
                    .max_by(|a, b| compare_priority(&a.priority, &b.priority))
                {
                    if let Some(value) = &winner.value {
                        marks.push(json!({"item":scalar.scalar_id,"key":key,"value":value}))
                    }
                }
            }
        }
        let text = visible.iter().map(|fact| fact.value).collect::<String>();
        let scalars = visible
            .iter()
            .map(|fact| fact.scalar_id.clone())
            .collect::<Vec<_>>();
        json!({"kind":"text","text":text,"scalars":scalars,"marks":marks})
    }
    fn observe_tree(&self, container_id: &str) -> Value {
        let values = self
            .state
            .tree_nodes
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .map(|fact| (fact.node_id.clone(), fact.value.clone()))
            .collect::<BTreeMap<_, _>>();
        let removed = self
            .state
            .tree_retracts
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
            .map(|fact| fact.node_id.clone())
            .collect::<BTreeSet<_>>();
        let selected = self.selected_tree(container_id);
        let mut gaps = BTreeMap::<(Option<String>, Option<String>), Vec<TreePlacementFact>>::new();
        for fact in self
            .state
            .tree_placements
            .iter()
            .filter(|fact| fact.container_id == container_id && self.visible(&fact.contributor))
        {
            gaps.entry((fact.parent_node_id.clone(), fact.after_position_id.clone()))
                .or_default()
                .push(fact.clone())
        }
        for facts in gaps.values_mut() {
            facts.sort_by(|a, b| compare_priority(&b.priority, &a.priority))
        }
        fn order(
            parent_node_id: Option<&str>,
            gaps: &BTreeMap<(Option<String>, Option<String>), Vec<TreePlacementFact>>,
            selected: &BTreeMap<String, TreePlacementFact>,
            removed: &BTreeSet<String>,
        ) -> Vec<String> {
            fn visit(
                parent_node_id: Option<&str>,
                after: Option<&str>,
                gaps: &BTreeMap<(Option<String>, Option<String>), Vec<TreePlacementFact>>,
                selected: &BTreeMap<String, TreePlacementFact>,
                removed: &BTreeSet<String>,
                output: &mut Vec<String>,
            ) {
                let key = (parent_node_id.map(str::to_owned), after.map(str::to_owned));
                for fact in gaps.get(&key).into_iter().flatten() {
                    if selected
                        .get(&fact.node_id)
                        .is_some_and(|winner| winner.operation == fact.operation)
                        && !removed.contains(&fact.node_id)
                    {
                        output.push(fact.node_id.clone())
                    }
                    visit(
                        parent_node_id,
                        Some(&fact.operation),
                        gaps,
                        selected,
                        removed,
                        output,
                    )
                }
            }
            let mut result = Vec::new();
            visit(parent_node_id, None, gaps, selected, removed, &mut result);
            result
        }
        fn node_id(
            id: &str,
            values: &BTreeMap<String, CanonicalValue>,
            gaps: &BTreeMap<(Option<String>, Option<String>), Vec<TreePlacementFact>>,
            selected: &BTreeMap<String, TreePlacementFact>,
            removed: &BTreeSet<String>,
        ) -> Value {
            let children = order(Some(id), gaps, selected, removed)
                .iter()
                .map(|child| node_id(child, values, gaps, selected, removed))
                .collect::<Vec<_>>();
            json!({"id":id,"value":values[id],"children":children})
        }
        let roots = order(None, &gaps, &selected, &removed)
            .iter()
            .map(|id| node_id(id, &values, &gaps, &selected, &removed))
            .collect::<Vec<_>>();
        json!({"kind":"tree","roots":roots})
    }
    pub(crate) fn coverage(&self) -> Value {
        json!({"set":self.state.set_retracts.iter().map(|fact|fact.covers.clone()).collect::<Vec<_>>(),"map":self.state.map_retracts.iter().map(|fact|fact.covers.clone()).collect::<Vec<_>>()})
    }
    pub(crate) fn anchor_resolution(&self) -> Value {
        let sequence = self.sequence_winners("setup:1:6");
        let tree = self.selected_tree("setup:1:10");
        let retracted = self.text_retracted("setup:1:2");
        Value::Array(self.state.roots.anchors.iter().map(|anchor|match anchor.kind{AnchorKind::Sequence=>json!({"id":anchor.id,"kind":"sequence","token":anchor.token,"available":self.state.sequence_placements.iter().any(|fact|fact.operation==anchor.token),"active":sequence.values().any(|fact|fact.operation==anchor.token)}),AnchorKind::Text=>json!({"id":anchor.id,"kind":"text","token":anchor.token,"available":self.state.text_scalars.iter().any(|fact|fact.scalar_id==anchor.token),"retracted":retracted.contains(&anchor.token)}),AnchorKind::Tree=>json!({"id":anchor.id,"kind":"tree","token":anchor.token,"available":self.state.tree_placements.iter().any(|fact|fact.operation==anchor.token),"active":tree.values().any(|fact|fact.operation==anchor.token)})}).collect())
    }
}

fn operation_ordinal(id: &str) -> Option<usize> {
    id.rsplit_once(':')?.1.parse().ok()
}
fn canonical_value(value: &CanonicalValue) -> String {
    serde_json::to_string(value).unwrap()
}
fn value_references_active(value: &CanonicalValue, active: &BTreeSet<String>) -> bool {
    match value {
        CanonicalValue::Container {
            container_id: id, ..
        } => active.contains(id),
        CanonicalValue::Array { items } => items
            .iter()
            .all(|item| value_references_active(item, active)),
        CanonicalValue::Object { entries } => entries
            .iter()
            .all(|entry| value_references_active(&entry.value, active)),
        _ => true,
    }
}
pub(crate) fn find_group(fixture: &Fixture, id: &str) -> Group {
    fixture
        .scenario
        .groups
        .iter()
        .find(|group| group.id == id)
        .unwrap()
        .clone()
}
pub(crate) fn prefix_oracle(fixture: &Fixture, delivery: &[String]) -> SourceBodyOracle {
    let mut oracle = SourceBodyOracle::new(&fixture.scenario, &fixture.roots);
    for id in delivery {
        assert_eq!(oracle.deliver(find_group(fixture, id)), Delivery::Applied)
    }
    oracle
}
pub(crate) fn prefix_subject(fixture: &Fixture, delivery: &[String]) -> NormalizedSubject {
    let mut subject =
        NormalizedSubject::empty_with_lineage(&fixture.scenario, &fixture.roots, &fixture.lineage);
    for id in delivery {
        assert_eq!(subject.deliver(find_group(fixture, id)), Delivery::Applied)
    }
    subject
}
pub(crate) fn late_invalid_group() -> Group {
    Group {
        id: "zoe:1".to_owned(),
        actor_id: "zoe".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: vec!["alice:1".to_owned(), "peter:1".to_owned()],
        operations: vec![
            Operation::CountAdd {
                id: "zoe:1:0".to_owned(),
                container_id: "setup:1:4".to_owned(),
                delta: "7".to_owned(),
            },
            Operation::TextMarkAssign {
                id: "zoe:1:1".to_owned(),
                container_id: "setup:1:2".to_owned(),
                scalar_ids: vec!["missing:1:0/0".to_owned()],
                key: "bad".to_owned(),
                value: CanonicalValue::Boolean { value: true },
                affinity: Some(TextMarkAffinity {
                    start: MarkBoundaryAffinity::Fixed,
                    end: MarkBoundaryAffinity::Fixed,
                }),
            },
        ],
    }
}
pub(crate) fn corrected_late_group() -> Group {
    let mut group = late_invalid_group();
    group.operations[1] = Operation::TextMarkAssign {
        id: "zoe:1:1".to_owned(),
        container_id: "setup:1:2".to_owned(),
        scalar_ids: vec!["seed:1:6/0".to_owned()],
        key: "good".to_owned(),
        value: CanonicalValue::Boolean { value: true },
        affinity: Some(TextMarkAffinity {
            start: MarkBoundaryAffinity::Fixed,
            end: MarkBoundaryAffinity::Fixed,
        }),
    };
    group
}
pub(crate) struct SourceLookupMutant;
impl SourceLookupMutant {
    pub(crate) fn new(_checkpoint: Checkpoint) -> Self {
        Self
    }
    pub(crate) fn deliver(&mut self, group: Group) -> Result<Delivery, String> {
        if let Some(id) = group.dependency_group_ids.first() {
            return Err(format!("covered source body {id} is absent"));
        }
        Ok(Delivery::Applied)
    }
}

pub(crate) fn empty_research_roots() -> Roots {
    Roots {
        replicas: vec![],
        anchors: vec![],
        revisions: vec![],
        restore_origin: None,
    }
}

fn research_scenario(name: &str, containers: Vec<Container>, groups: Vec<Group>) -> Scenario {
    Scenario {
        format: "convex-crdt-scenario/v1".to_owned(),
        law: "research-normalized-checkpoint".to_owned(),
        name: name.to_owned(),
        epoch: "1".to_owned(),
        containers,
        groups,
        deliveries: vec![],
        prefixes: vec![],
        expected: json!({}),
    }
}

pub(crate) fn creator_hide_scenario() -> (Scenario, Roots) {
    let groups = vec![
        Group {
            id: "setup:1".to_owned(),
            actor_id: "setup".to_owned(),
            counter: "1".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: vec![],
            operations: vec![
                Operation::ContainerCreate {
                    id: "setup:1:0".to_owned(),
                    kind: ContainerKind::Sequence,
                    owner: ContainerOwner {
                        operation_id: "setup:1:1".to_owned(),
                        path: vec![],
                    },
                },
                Operation::MapAssign {
                    id: "setup:1:1".to_owned(),
                    container_id: "page".to_owned(),
                    key: "items".to_owned(),
                    value: CanonicalValue::Container {
                        container_id: "setup:1:0".to_owned(),
                        kind: ContainerKind::Sequence,
                    },
                },
                Operation::ContainerCreate {
                    id: "setup:1:2".to_owned(),
                    kind: ContainerKind::Tree,
                    owner: ContainerOwner {
                        operation_id: "setup:1:3".to_owned(),
                        path: vec![],
                    },
                },
                Operation::MapAssign {
                    id: "setup:1:3".to_owned(),
                    container_id: "page".to_owned(),
                    key: "outline".to_owned(),
                    value: CanonicalValue::Container {
                        container_id: "setup:1:2".to_owned(),
                        kind: ContainerKind::Tree,
                    },
                },
            ],
        },
        Group {
            id: "alice:1".to_owned(),
            actor_id: "alice".to_owned(),
            counter: "1".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: vec!["setup:1".to_owned()],
            operations: vec![
                Operation::SequenceInsert {
                    id: "alice:1:0".to_owned(),
                    container_id: "setup:1:0".to_owned(),
                    element_id: "alice:1:0".to_owned(),
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: "item".to_owned(),
                    },
                },
                Operation::TreeInsert {
                    id: "alice:1:1".to_owned(),
                    container_id: "setup:1:2".to_owned(),
                    node_id: "alice:1:1".to_owned(),
                    parent_node_id: None,
                    after_position_id: None,
                    value: CanonicalValue::String {
                        value: "node".to_owned(),
                    },
                },
            ],
        },
        Group {
            id: "alice:2".to_owned(),
            actor_id: "alice".to_owned(),
            counter: "2".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: vec!["alice:1".to_owned()],
            operations: vec![
                Operation::SequenceMove {
                    id: "alice:2:0".to_owned(),
                    container_id: "setup:1:0".to_owned(),
                    element_id: "alice:1:0".to_owned(),
                    after_position_id: None,
                },
                Operation::TreeMove {
                    id: "alice:2:1".to_owned(),
                    container_id: "setup:1:2".to_owned(),
                    node_id: "alice:1:1".to_owned(),
                    parent_node_id: None,
                    after_position_id: None,
                },
            ],
        },
        Group {
            id: "alice:3".to_owned(),
            actor_id: "alice".to_owned(),
            counter: "3".to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: vec!["alice:2".to_owned()],
            operations: vec![Operation::GroupVisibilityAssign {
                id: "alice:3:0".to_owned(),
                group_id: "alice:1".to_owned(),
                visible: false,
            }],
        },
    ];
    (
        research_scenario(
            "creator-hide",
            vec![Container {
                id: "page".to_owned(),
                kind: ContainerKind::Map,
            }],
            groups,
        ),
        empty_research_roots(),
    )
}

fn visible_json_history(color: &str) -> Scenario {
    let value = CanonicalValue::String {
        value: color.to_owned(),
    };
    research_scenario(
        &format!("visible-json-{color}"),
        vec![Container {
            id: "tags".to_owned(),
            kind: ContainerKind::Set,
        }],
        vec![
            Group {
                id: "seed:1".to_owned(),
                actor_id: "seed".to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec![],
                operations: vec![Operation::SetAdd {
                    id: "seed:1:0".to_owned(),
                    container_id: "tags".to_owned(),
                    value: value.clone(),
                }],
            },
            Group {
                id: "alice:1".to_owned(),
                actor_id: "alice".to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec!["seed:1".to_owned()],
                operations: vec![Operation::SetRetract {
                    id: "alice:1:0".to_owned(),
                    container_id: "tags".to_owned(),
                    value,
                }],
            },
            Group {
                id: "carol:1".to_owned(),
                actor_id: "carol".to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec!["seed:1".to_owned()],
                operations: vec![Operation::SetRetract {
                    id: "carol:1:0".to_owned(),
                    container_id: "tags".to_owned(),
                    value: CanonicalValue::String {
                        value: "red".to_owned(),
                    },
                }],
            },
            Group {
                id: "alice:2".to_owned(),
                actor_id: "alice".to_owned(),
                counter: "2".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: vec!["alice:1".to_owned()],
                operations: vec![Operation::GroupVisibilityAssign {
                    id: "alice:2:0".to_owned(),
                    group_id: "alice:1".to_owned(),
                    visible: false,
                }],
            },
        ],
    )
}

pub(crate) fn visible_json_collision_scenarios() -> (Scenario, Scenario, Roots) {
    (
        visible_json_history("red"),
        visible_json_history("blue"),
        empty_research_roots(),
    )
}
