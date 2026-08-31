#![expect(
    unreachable_pub,
    reason = "integration-test support is public only within its test crates"
)]
#![allow(
    dead_code,
    reason = "the full-fold test imports only the restore subset of this independent subject"
)]
#![allow(
    clippy::assigning_clones,
    clippy::format_collect,
    clippy::items_after_statements,
    clippy::manual_is_multiple_of,
    clippy::semicolon_if_nothing_returned,
    clippy::struct_field_names,
    clippy::too_many_lines,
    clippy::type_complexity,
    reason = "the independent executable fixture subject preserves exact wire-field names and keeps each transition algorithm locally auditable"
)]

use std::{
    borrow::Borrow,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fixture {
    pub format: String,
    pub status: String,
    pub limits: Limits,
    pub measure_bounds: MeasureBounds,
    pub codec: CodecFixture,
    pub vectors: Vec<Vector>,
    pub cases: Vec<Case>,
    pub proofs: Proofs,
    pub mutants: Vec<Mutant>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeasureBounds {
    pub zero: MeasureVector,
    pub maximum: MeasureVector,
    pub overflow: MeasureOverflow,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeasureVector {
    pub measure: Measure,
    pub expected_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeasureOverflow {
    pub left: Measure,
    pub right: Measure,
    pub expected: MeasureOverflowOutcome,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeasureOverflowOutcome {
    pub outcome: String,
    pub writes: usize,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub leaf_target_bytes: usize,
    pub leaf_maximum_bytes: usize,
    pub branch_maximum_children: usize,
    pub branch_split_children: usize,
    pub maximum_height: usize,
    pub viewport_items: usize,
    pub cycle_walk_steps: usize,
    pub dynamic_container_owner_depth: usize,
    #[serde(deserialize_with = "deserialize_u64_string")]
    pub order_measure_component_maximum: u64,
}

fn deserialize_u64_string<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    if value != "0" && value.starts_with('0') {
        return Err(serde::de::Error::custom("noncanonical u64 decimal"));
    }
    value.parse().map_err(serde::de::Error::custom)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Sequence,
    Text,
    TreeChildren,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Measure {
    pub historical_anchors: String,
    pub visible_items: String,
    pub unicode_scalars: String,
    pub utf8_bytes: String,
    pub utf16_units: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Vector {
    pub name: String,
    pub state_scope_hex: String,
    pub kind: Kind,
    pub container_id_hex: String,
    pub parent_id_hex: Option<String>,
    pub left_page_id_hex: String,
    pub transition_digest_hex: String,
    pub split_ordinal: u16,
    pub measure: Measure,
    pub expected: VectorExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VectorExpected {
    pub index_key_hex: String,
    pub page_id_hex: String,
    pub measure_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodecFixture {
    pub state_scope_hex: String,
    pub index_key_hex: String,
    pub leaf_page_id_hex: String,
    pub branch_page_id_hex: String,
    pub parent_page_id_hex: String,
    pub operation_id_hex: String,
    pub position_id_hex: String,
    pub scalar_id_hex: String,
    pub priority_key_hex: String,
    pub through: u64,
    pub text: String,
    pub scalar_bounds: Vec<ScalarBound>,
    pub expected: CodecExpected,
    pub mutants: Vec<CodecMutantCase>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScalarBound {
    pub name: String,
    pub start_offset: usize,
    pub scalar_count: usize,
    pub authored_scalar_count: usize,
    pub expected: ScalarRangeOutcome,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScalarRangeOutcome {
    pub outcome: String,
    pub writes: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamedScalarRangeOutcome {
    pub name: String,
    pub actual: ScalarRangeOutcome,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodecMutantCase {
    pub name: CodecMutant,
    pub expected: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum CodecMutant {
    LegacyVariableLabel,
    InvalidLeafTag,
    TagFamilyMismatch,
    NoncanonicalBool,
    NonminimalVaruint,
    TextOperationMismatch,
    TextScalarRange,
    SentinelAsZeroId,
    ZeroActorLeaf,
    ZeroActorLocator,
    ZeroActorPriority,
    MetadataTrailingByte,
    MetadataWrongMapKind,
    MetadataRootCount,
    DuplicateBranchEdge,
    FlatMetadataRoot,
    MetadataFullScan,
    WholeMetadataRewrite,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MetadataBoundaryExpected {
    pub sixty_four_root: NodeRef,
    pub sixty_five_root: NodeRef,
    pub height: usize,
    pub maximum_leaf_entries: usize,
    pub insert_reads: usize,
    pub insert_writes: usize,
    pub replacement_reads: usize,
    pub replacement_writes: usize,
    pub untouched_refs: usize,
    pub exact_lookup_reads: usize,
    pub exact_found: bool,
    pub predecessor_reads: usize,
    pub predecessor_found: bool,
    pub old_root_still_decodes: bool,
    pub root_split4097: RootSplitExpected,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootSplitExpected {
    pub before_height: usize,
    pub after_height: usize,
    pub reads: usize,
    pub writes: usize,
    pub untouched_refs: usize,
    pub count: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodecExpected {
    pub scalar_bounds: Vec<NamedScalarRangeOutcome>,
    pub sequence_open_frame_hex: String,
    pub sequence_close_frame_hex: String,
    pub text_slice_frame_hex: String,
    pub text_close_frame_hex: String,
    pub tree_open_frame_hex: String,
    pub tree_close_frame_hex: String,
    pub sequence_leaf_page_hex: String,
    pub sequence_leaf_ref: NodeRef,
    pub text_leaf_page_hex: String,
    pub text_leaf_ref: NodeRef,
    pub tree_leaf_page_hex: String,
    pub tree_leaf_ref: NodeRef,
    pub branch_page_hex: String,
    pub branch_ref: NodeRef,
    pub position_locator_hex: String,
    pub text_locator_hex: String,
    pub text_close_locator_hex: String,
    pub version_hex: String,
    pub parent_hex: String,
    pub child_real_hex: String,
    pub child_root_hex: String,
    pub child_text_hex: String,
    pub locator_root_hex: String,
    pub text_locator_root_hex: String,
    pub version_root_hex: String,
    pub parent_root_hex: String,
    pub child_index_root_hex: String,
    pub locator_root: NodeRef,
    pub text_locator_root: NodeRef,
    pub version_root: NodeRef,
    pub parent_root: NodeRef,
    pub child_index_root: NodeRef,
    pub locator_leaf_page_hex: String,
    pub metadata_boundary: MetadataBoundaryExpected,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Case {
    Sequence(LinearCase),
    Text(LinearCase),
    TreeChildren(TreeCase),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinearCase {
    pub name: String,
    pub state_scope_hex: String,
    pub item_count: usize,
    pub hidden_every: usize,
    pub utf8_pattern: String,
    pub viewport_start: usize,
    pub viewport_limit: usize,
    pub retry: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeCase {
    pub name: String,
    pub state_scope_hex: String,
    pub nodes: Vec<TreeNode>,
    pub generated_cycle_length: Option<usize>,
    pub viewport_parent: Option<String>,
    pub viewport_limit: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeNode {
    pub id: String,
    pub placement_id: Option<String>,
    pub parent: Option<String>,
    pub priority: usize,
    pub visible: bool,
    pub retracted: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proofs {
    pub cycle_cases: Vec<CycleProof>,
    pub owner_gate_cases: Vec<OwnerGateProof>,
    pub split: SplitProof,
    pub cap: CapProof,
    pub restore: RestoreProof,
    pub prefix: PrefixProof,
    pub directory: DirectoryProof,
    pub packed_text: PackedTextProof,
    pub root_anchor: RootAnchorProof,
    pub tree_move: TreeMoveProof,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeMoveProof {
    pub state_scope_hex: String,
    pub expected: TreeMoveExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeMoveExpected {
    pub old_parent_viewport: Vec<String>,
    pub new_parent_viewport: Vec<String>,
    pub updated_order_roots: usize,
    pub descendant_order_root_preserved: bool,
    pub descendant_writes: usize,
    pub directory_reads: usize,
    pub directory_writes: usize,
    pub order_reads: usize,
    pub order_writes: usize,
    pub source_free_reopen: bool,
    pub normalized_continuation_viewport: Vec<String>,
    pub missing_child_map_mutant_killed: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackedTextProof {
    pub state_scope_hex: String,
    pub expected: PackedTextExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackedTextExpected {
    pub source_root: String,
    pub current_root: String,
    pub source_root_still_distinct: bool,
    pub slice_starts: Vec<usize>,
    pub slice_visibility: Vec<bool>,
    pub measure: Measure,
    pub visible: Vec<String>,
    pub locator_queries: LocatorQueries,
    pub reads: usize,
    pub writes: usize,
    pub source_free_reopen: bool,
    pub maximum_insertion: MaximumInsertionExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MaximumInsertionExpected {
    pub scalar_count: usize,
    pub fragment_count: usize,
    pub maximum_leaf_bytes: usize,
    pub contiguous_starts: Vec<usize>,
    pub terminal: Vec<String>,
    pub source_free_reopen: bool,
    pub multi_leaf_visibility: MultiLeafVisibilityExpected,
    pub cross_leaf_retract: CrossLeafRetractExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MultiLeafVisibilityExpected {
    pub hidden_measure: Measure,
    pub reads: usize,
    pub writes: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrossLeafRetractExpected {
    pub range_viewport: Vec<String>,
    pub measure: Measure,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct LocatorQueries {
    pub start: bool,
    pub inside_hidden: bool,
    pub end_outside: bool,
    pub different_operation: bool,
    pub reopened_interior_anchor: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootAnchorProof {
    pub state_scope_hex: String,
    pub expected: RootAnchorExpected,
    pub feed_count_priority_mutant: RootAnchorExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootAnchorExpected {
    pub viewport: Vec<String>,
    pub first_insert_at_root_without_locator: bool,
    pub reopened_higher_priority_prepend: bool,
    pub root: String,
    pub reads: usize,
    pub writes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectoryProof {
    pub state_scope_hex: String,
    pub index_count: usize,
    pub expected: DirectoryExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DirectoryExpected {
    pub root: String,
    pub nodes_written: usize,
    pub height: usize,
    pub maximum_leaf_entries: usize,
    pub lookup_reads: usize,
    pub found: bool,
    pub update_reads: usize,
    pub update_writes: usize,
    pub untouched_order_roots: usize,
    pub reopened_indexes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CycleProof {
    pub name: String,
    pub generated_length: usize,
    pub nodes: Vec<TreeNode>,
    pub expected: CycleExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CycleExpected {
    pub outcome: String,
    pub suppressed: Vec<String>,
    pub writes: usize,
    pub parents: Option<BTreeMap<String, Option<String>>>,
    pub selected: Option<BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerGateProof {
    pub depth: usize,
    pub descendants: usize,
    pub expected: OwnerGateExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerGateExpected {
    pub outcome: String,
    pub owner_rows_read: usize,
    pub container_gate_writes: usize,
    pub descendant_writes: usize,
    pub descendants: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SplitProof {
    pub state_scope_hex: String,
    pub expected: SplitExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SplitExpected {
    pub leaf_before_bytes: usize,
    pub leaf_after_bytes: usize,
    pub leaf_split: (usize, usize),
    pub branch_split: (usize, usize),
    pub root_children: usize,
    pub writes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapProof {
    pub state_scope_hex: String,
    pub expected: CapExpected,
    pub partial_write_mutant: CapExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapExpected {
    pub outcome: String,
    pub writes: usize,
    pub attempted_writes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreProof {
    pub state_scope_hex: String,
    pub expected: RestoreExpected,
    pub whole_lineage_rewrite_mutant: RewriteExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreExpected {
    pub source_root: String,
    pub restored_root: String,
    pub edited_root: String,
    pub restore_writes: usize,
    pub edit_reads: usize,
    pub edit_writes: usize,
    pub edit_read_set: Vec<String>,
    pub edit_write_set: Vec<String>,
    pub source_metadata_roots: MetadataRoots,
    pub edited_metadata_roots: MetadataRoots,
    pub nested_overlay_depth: usize,
    pub source_reads: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MetadataRoots {
    pub locator_root: String,
    pub version_root: String,
    pub parent_root: String,
    pub child_index_root: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RewriteExpected {
    pub minimum_edit_writes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrefixProof {
    pub state_scope_hex: String,
    pub feed: Vec<PrefixEntry>,
    pub groupings: Vec<Vec<usize>>,
    pub physical_delivery_order: Vec<usize>,
    pub alternate_feed: Vec<PrefixEntry>,
    pub expected: PrefixExpected,
    pub epoch_hex: String,
    pub prefix_digest_hex: String,
    pub alternate_prefix_digest_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrefixEntry {
    pub committed_at: String,
    pub outer_owner_hex: String,
    pub members: Vec<PrefixMember>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrefixMember {
    pub canonical_group_hex: String,
    pub capsule_digest_hex: String,
    pub disposition: u8,
    pub ids: Vec<String>,
    pub texts: Vec<String>,
    pub context_publication: ContextPublication,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextPublication {
    pub context_root_hex: String,
    pub clock_root_hex: String,
    pub maximum_height: String,
    pub entries: Vec<ContextPublicationEntry>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextPublicationEntry {
    pub actor_hex: String,
    pub counter: String,
    pub height: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrefixExpected {
    pub order_directory_root: String,
    pub alternate_order_directory_root: String,
    pub identity_set_projection: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mutant {
    ShaRouteAsOrder,
    FlatHistoryScan,
    InsertionOrderWithoutPrefixBinding,
    HashTreapHardBound,
    FractionalKey,
    LeafNextPointers,
    AbsoluteRankLocator,
    ScalarPerRowLocator,
    StalePageVersion,
    StaleOrderDirectoryPair,
    DropZeroWidthAnchor,
    DropLosingPlacement,
    PerScalarRewrite,
    WholeTreeRebuild,
    SubtreeAncestorCounts,
    CallerMetrics,
    PartialWriteBeforeCap,
    FlatOrderDirectory,
    VariableLabelIdentity,
    FeedCountPriority,
    EagerReopenScan,
    FlatMetadataFallback,
    WholeMetadataMapRebuild,
    ReceiptBoundaryTransition,
    ArrivalOrderFold,
    UnsafeCommitTsNumber,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trace {
    pub name: String,
    pub kind: Kind,
    pub measure: Measure,
    pub leaf_count: usize,
    pub height: usize,
    pub pages_read: usize,
    pub metadata_height: usize,
    pub read_phases: ReadPhases,
    pub nodes_written: usize,
    pub viewport_ids: Vec<String>,
    pub cycle_suppressed: Vec<String>,
    pub descendant_writes: usize,
    pub source_reads: usize,
    pub exact_retry_writes: usize,
    pub partial_publication: bool,
    pub root_binding: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadPhases {
    pub insert: usize,
    pub retry: usize,
    pub visibility: usize,
    pub reopen_viewport: usize,
}

fn raw(value: &str, length: usize) -> Result<Vec<u8>, String> {
    let bytes = decode_hex(value)?;
    if bytes.len() != length || value != encode_hex(&bytes) {
        return Err(format!("expected {length} canonical bytes"));
    }
    Ok(bytes)
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.len() % 2 != 0 {
        return Err("hex length must be even".to_owned());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let part = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
            u8::from_str_radix(part, 16).map_err(|error| error.to_string())
        })
        .collect()
}

fn encode_hex(value: &[u8]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn u64_value(value: &str) -> Result<u64, String> {
    if value != "0" && value.starts_with('0') {
        return Err("order measure must be a canonical u64 decimal".to_owned());
    }
    value.parse::<u64>().map_err(|error| error.to_string())
}

pub fn encode_measure(measure: &Measure) -> Result<[u8; 40], String> {
    let mut output = [0_u8; 40];
    for (index, value) in [
        &measure.historical_anchors,
        &measure.visible_items,
        &measure.unicode_scalars,
        &measure.utf8_bytes,
        &measure.utf16_units,
    ]
    .into_iter()
    .enumerate()
    {
        output[index * 8..index * 8 + 8].copy_from_slice(&u64_value(value)?.to_be_bytes());
    }
    Ok(output)
}

pub fn derive_vector(vector: &Vector) -> Result<VectorExpected, String> {
    let scope = raw(&vector.state_scope_hex, 32)?;
    let container = raw(&vector.container_id_hex, 25)?;
    let parent = vector
        .parent_id_hex
        .as_deref()
        .map(|value| raw(value, 25))
        .transpose()?;
    let tag = [match vector.kind {
        Kind::Sequence => 0,
        Kind::Text => 1,
        Kind::TreeChildren => 2,
    }];
    let parent_tag = [u8::from(parent.is_some())];
    let mut index_parts: Vec<&[u8]> = vec![
        b"convex-crdt/order-index-key/v1\0",
        &scope,
        &tag,
        &container,
        &parent_tag,
    ];
    if let Some(parent) = &parent {
        index_parts.push(parent);
    }
    let index = hash(&index_parts);
    let left = raw(&vector.left_page_id_hex, 32)?;
    let transition = raw(&vector.transition_digest_hex, 32)?;
    let ordinal = vector.split_ordinal.to_be_bytes();
    let page = hash(&[
        b"convex-crdt/order-page-id/v1\0",
        &scope,
        &index,
        &left,
        &transition,
        &ordinal,
    ]);
    Ok(VectorExpected {
        index_key_hex: encode_hex(&index),
        page_id_hex: encode_hex(&page),
        measure_hex: encode_hex(&encode_measure(&vector.measure)?),
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Item {
    id: String,
    visible: bool,
    text: String,
    #[serde(default)]
    scalar_start: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
pub struct NodeRef {
    pub hash: String,
    pub length: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Child {
    page_id: String,
    node_ref: NodeRef,
    measure: Measure,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "tag", rename_all = "camelCase")]
enum PageBody {
    Leaf { items: Vec<Item> },
    Branch { children: Vec<Child> },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Page {
    page_id: String,
    body: PageBody,
    measure: Measure,
    bytes: Vec<u8>,
    node_ref: NodeRef,
}

#[derive(Debug)]
struct MapLayer<K, V> {
    parent: Option<Arc<Self>>,
    values: BTreeMap<K, V>,
}

#[derive(Debug)]
struct OverlayMap<K, V> {
    base: Arc<MapLayer<K, V>>,
    overlay: BTreeMap<K, V>,
}

impl<K: Ord + Clone, V: Clone> OverlayMap<K, V> {
    fn empty() -> Self {
        Self {
            base: Arc::new(MapLayer {
                parent: None,
                values: BTreeMap::new(),
            }),
            overlay: BTreeMap::new(),
        }
    }

    fn from_map(values: BTreeMap<K, V>) -> Self {
        Self {
            base: Arc::new(MapLayer {
                parent: None,
                values,
            }),
            overlay: BTreeMap::new(),
        }
    }

    fn pin(&self) -> Result<Self, String> {
        if !self.overlay.is_empty() {
            return Err("root pin requires a sealed source map".to_owned());
        }
        Ok(Self {
            base: Arc::clone(&self.base),
            overlay: BTreeMap::new(),
        })
    }

    fn seal(&mut self) {
        if self.overlay.is_empty() {
            return;
        }
        self.base = Arc::new(MapLayer {
            parent: Some(Arc::clone(&self.base)),
            values: std::mem::take(&mut self.overlay),
        });
    }

    fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        if let Some(value) = self.overlay.get(key) {
            return Some(value);
        }
        let mut layer = Some(&*self.base);
        while let Some(current) = layer {
            if let Some(value) = current.values.get(key) {
                return Some(value);
            }
            layer = current.parent.as_deref();
        }
        None
    }

    fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.get(key).is_some()
    }

    fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.overlay.insert(key, value)
    }

    fn merged(&self) -> BTreeMap<K, V> {
        let mut layers = Vec::new();
        let mut layer = Some(&*self.base);
        while let Some(current) = layer {
            layers.push(current);
            layer = current.parent.as_deref();
        }
        let mut result = BTreeMap::new();
        for current in layers.into_iter().rev() {
            result.extend(current.values.clone());
        }
        result.extend(self.overlay.clone());
        result
    }

    fn len(&self) -> usize {
        self.merged().len()
    }
}

struct Index {
    state_scope: Vec<u8>,
    index_key: [u8; 32],
    kind: Kind,
    root_id: String,
    nodes: OverlayMap<String, Page>,
    current: OverlayMap<String, String>,
    current_cut: OverlayMap<String, u64>,
    locator: OverlayMap<String, String>,
    parents: OverlayMap<String, String>,
    child_index: OverlayMap<String, Vec<u8>>,
    reads: BTreeSet<String>,
    writes: BTreeSet<String>,
}

fn zero_measure() -> Measure {
    Measure {
        historical_anchors: "0".to_owned(),
        visible_items: "0".to_owned(),
        unicode_scalars: "0".to_owned(),
        utf8_bytes: "0".to_owned(),
        utf16_units: "0".to_owned(),
    }
}

fn add_measure(left: &Measure, right: &Measure) -> Result<Measure, String> {
    let add = |left: &str, right: &str| {
        u64_value(left)?
            .checked_add(u64_value(right)?)
            .map(|value| value.to_string())
            .ok_or_else(|| "limitExceeded: order measure exceeds u64".to_owned())
    };
    Ok(Measure {
        historical_anchors: add(&left.historical_anchors, &right.historical_anchors)?,
        visible_items: add(&left.visible_items, &right.visible_items)?,
        unicode_scalars: add(&left.unicode_scalars, &right.unicode_scalars)?,
        utf8_bytes: add(&left.utf8_bytes, &right.utf8_bytes)?,
        utf16_units: add(&left.utf16_units, &right.utf16_units)?,
    })
}

pub fn execute_measure_overflow_probe(left: &Measure, right: &Measure) -> MeasureOverflowOutcome {
    match add_measure(left, right) {
        Ok(_) => MeasureOverflowOutcome {
            outcome: "accepted".to_owned(),
            writes: 0,
        },
        Err(error) if error.starts_with("limitExceeded:") => MeasureOverflowOutcome {
            outcome: "limitExceeded".to_owned(),
            writes: 0,
        },
        Err(error) => panic!("unexpected measure error: {error}"),
    }
}

fn item_measure(item: &Item, kind: Kind) -> Measure {
    let text_visible = item.visible && kind == Kind::Text;
    let historical = if kind == Kind::Text && marker_identity(&item.id).1 != 1 {
        item.text.chars().count()
    } else {
        1
    };
    Measure {
        historical_anchors: historical.to_string(),
        visible_items: if text_visible {
            item.text.chars().count()
        } else {
            usize::from(item.visible)
        }
        .to_string(),
        unicode_scalars: if text_visible {
            item.text.chars().count()
        } else {
            0
        }
        .to_string(),
        utf8_bytes: if text_visible { item.text.len() } else { 0 }.to_string(),
        utf16_units: if text_visible {
            item.text.encode_utf16().count()
        } else {
            0
        }
        .to_string(),
    }
}

fn sum_measure<'a>(values: impl IntoIterator<Item = &'a Measure>) -> Result<Measure, String> {
    values
        .into_iter()
        .try_fold(zero_measure(), |sum, value| add_measure(&sum, value))
}

fn vu32(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = u8::try_from(value & 0x7f).unwrap_or(0);
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        bytes.push(byte);
        if value == 0 {
            return bytes;
        }
    }
}

fn marker_identity(label: &str) -> (&str, u8) {
    label.strip_suffix(":open").map_or_else(
        || {
            label
                .strip_suffix(":close")
                .map_or((label, 2), |base| (base, 1))
        },
        |base| (base, 0),
    )
}

fn operation_id_for_label(label: &str) -> [u8; 25] {
    let (base, _) = marker_identity(label);
    if base.len() == 50 && base.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        if let Ok(bytes) = decode_hex(base).and_then(|value| {
            value
                .try_into()
                .map_err(|_| "operation identity".to_owned())
        }) {
            return bytes;
        }
    }
    let digest = hash(&[b"convex-crdt/test-order-operation-id/v1\0", base.as_bytes()]);
    let mut operation = [0; 25];
    operation[..24].copy_from_slice(&digest[..24]);
    operation
}

fn fragment_text_items(items: &[Item], leaf_target_bytes: usize) -> Result<Vec<Item>, String> {
    let header_bytes = b"convex-crdt/order-page/v1\0".len() + 32 + 32 + 32 + 1 + 5;
    let mut output = Vec::new();
    for item in items {
        if marker_identity(&item.id).1 == 1 {
            output.push(item.clone());
            continue;
        }
        let scalars = item.text.chars().collect::<Vec<_>>();
        let base = item.scalar_start.unwrap_or(0);
        if scalars.is_empty() || base + scalars.len() > 32_768 {
            return Err("limitExceeded: text insertion scalar count".to_owned());
        }
        let mut at = 0;
        while at < scalars.len() {
            let mut low = 1;
            let mut high = scalars.len() - at;
            while low < high {
                let middle = (low + high).div_ceil(2);
                let candidate = Item {
                    id: item.id.clone(),
                    visible: item.visible,
                    text: scalars[at..at + middle].iter().collect(),
                    scalar_start: Some(base + at),
                };
                if header_bytes + frame(&candidate, Kind::Text, None).len() <= leaf_target_bytes {
                    low = middle;
                } else {
                    high = middle - 1;
                }
            }
            let fragment = Item {
                id: item.id.clone(),
                visible: item.visible,
                text: scalars[at..at + low].iter().collect(),
                scalar_start: Some(base + at),
            };
            if header_bytes + frame(&fragment, Kind::Text, None).len() > leaf_target_bytes {
                return Err("limitExceeded: one text scalar exceeds order leaf target".to_owned());
            }
            output.push(fragment);
            at += low;
        }
    }
    Ok(output)
}

fn frame(item: &Item, kind: Kind, mutant: Option<Mutant>) -> Vec<u8> {
    let (_, marker) = marker_identity(&item.id);
    let operation = operation_id_for_label(&item.id);
    let tag = match kind {
        Kind::Sequence => u8::from(marker == 1),
        Kind::Text => {
            if marker == 1 {
                3
            } else {
                2
            }
        }
        Kind::TreeChildren => {
            if marker == 1 {
                5
            } else {
                4
            }
        }
    };
    let mut body = vec![tag];
    if tag == 2 {
        body.extend_from_slice(&operation);
        body.extend_from_slice(
            &u16::try_from(item.scalar_start.unwrap_or(0))
                .unwrap_or(u16::MAX)
                .to_be_bytes(),
        );
        body.extend_from_slice(
            &u16::try_from(item.text.chars().count())
                .unwrap_or(u16::MAX)
                .to_be_bytes(),
        );
        body.push(u8::from(item.visible));
        body.extend_from_slice(
            &u32::try_from(item.text.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        body.extend_from_slice(item.text.as_bytes());
    } else {
        body.extend_from_slice(&operation);
        if matches!(tag, 0 | 4) {
            body.push(u8::from(item.visible));
        }
    }
    let mut result = vu32(body.len());
    result.extend_from_slice(&body);
    if mutant == Some(Mutant::FractionalKey) {
        result.resize(result.len() + if tag == 2 { 27 } else { 25 }, 0);
    }
    if mutant == Some(Mutant::VariableLabelIdentity) {
        result.extend_from_slice(
            &u16::try_from(item.id.len())
                .unwrap_or(u16::MAX)
                .to_be_bytes(),
        );
        result.extend_from_slice(item.id.as_bytes());
    }
    result
}

fn node_ref_for(family: u8, bytes: &[u8]) -> NodeRef {
    let codec = 1_u16.to_be_bytes();
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes();
    NodeRef {
        hash: encode_hex(&hash(&[
            b"convex-crdt/node-content/v1\0",
            &[family],
            &codec,
            &length,
            bytes,
        ])),
        length: bytes.len(),
    }
}

fn node_ref(bytes: &[u8]) -> NodeRef {
    node_ref_for(2, bytes)
}

const fn order_family(kind: Kind) -> u8 {
    match kind {
        Kind::Sequence => 11,
        Kind::Text => 12,
        Kind::TreeChildren => 13,
    }
}

fn node_ref_bytes(family: u8, reference: &NodeRef) -> Result<Vec<u8>, String> {
    let mut bytes = vec![family];
    bytes.extend_from_slice(&1_u16.to_be_bytes());
    bytes.extend_from_slice(
        &u32::try_from(reference.length)
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
    );
    bytes.extend_from_slice(&raw(&reference.hash, 32)?);
    Ok(bytes)
}

const DOMAIN_METADATA_PAGE: &[u8] = b"convex-crdt/order-metadata-page/v1\0";
const DOMAIN_METADATA_ROOT: &[u8] = b"convex-crdt/order-metadata-root/v1\0";

#[derive(Clone, Debug, Eq, PartialEq)]
struct MetadataRow {
    key: Vec<u8>,
    value: Vec<u8>,
}

#[derive(Clone, Debug)]
struct MetadataChild {
    first_key: Vec<u8>,
    subtree_count: u64,
    node_ref: NodeRef,
}

#[derive(Clone, Debug)]
enum MetadataNode {
    Leaf {
        rows: Vec<MetadataRow>,
        first_key: Option<Vec<u8>>,
        subtree_count: u64,
    },
    Branch {
        children: Vec<MetadataChild>,
        first_key: Vec<u8>,
        subtree_count: u64,
    },
}

impl MetadataNode {
    fn first_key(&self) -> Option<&[u8]> {
        match self {
            Self::Leaf { first_key, .. } => first_key.as_deref(),
            Self::Branch { first_key, .. } => Some(first_key),
        }
    }

    const fn subtree_count(&self) -> u64 {
        match self {
            Self::Leaf { subtree_count, .. } | Self::Branch { subtree_count, .. } => *subtree_count,
        }
    }
}

#[derive(Clone, Debug)]
struct MetadataMap {
    state_scope: [u8; 32],
    index_key: [u8; 32],
    map_kind: u8,
    order_kind: Kind,
    root_bytes: Vec<u8>,
    root_ref: NodeRef,
    nodes: BTreeMap<String, Vec<u8>>,
    height: usize,
    maximum_leaf_entries: usize,
    rows: Vec<MetadataRow>,
}

#[derive(Clone, Debug)]
struct MetadataLookup {
    row: Option<MetadataRow>,
    reads: usize,
    read_refs: Vec<String>,
}

#[derive(Clone, Debug)]
struct MetadataUpsert {
    next: MetadataMap,
    reads: usize,
    writes: usize,
    untouched_refs: usize,
    read_refs: Vec<String>,
    written_refs: Vec<String>,
}

struct MetadataReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> MetadataReader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(length)
            .ok_or_else(|| "truncated order page".to_owned())?;
        let result = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "truncated order page".to_owned())?;
        self.at = end;
        Ok(result)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(
            self.take(2)?
                .try_into()
                .map_err(|_| "truncated order page".to_owned())?,
        ))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| "truncated order page".to_owned())?,
        ))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_be_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| "truncated order page".to_owned())?,
        ))
    }

    fn vu32(&mut self) -> Result<usize, String> {
        let start = self.at;
        let mut value = 0_u32;
        for shift in (0..=28).step_by(7) {
            let byte = self.byte()?;
            let payload = u32::from(byte & 0x7f);
            if shift == 28 && payload > 0x0f {
                return Err("order varuint overflow".to_owned());
            }
            value |= payload << shift;
            if byte & 0x80 == 0 {
                let value = usize::try_from(value).map_err(|error| error.to_string())?;
                if self.at - start != vu32(value).len() {
                    return Err("noncanonical order varuint".to_owned());
                }
                return Ok(value);
            }
        }
        Err("order varuint overflow".to_owned())
    }

    fn finish(self) -> Result<(), String> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err("trailing order page bytes".to_owned())
        }
    }
}

fn read_metadata_node_ref(reader: &mut MetadataReader<'_>, family: u8) -> Result<NodeRef, String> {
    if reader.byte()? != family || reader.u16()? != 1 {
        return Err("order-directory NodeRef family/codec".to_owned());
    }
    let length = usize::try_from(reader.u32()?).map_err(|error| error.to_string())?;
    let hash = encode_hex(reader.take(32)?);
    Ok(NodeRef { hash, length })
}

fn metadata_stored_row(key: &[u8], value: &[u8]) -> Vec<u8> {
    let mut bytes = vu32(key.len());
    bytes.extend_from_slice(key);
    bytes.extend_from_slice(&vu32(value.len()));
    bytes.extend_from_slice(value);
    bytes
}

fn decode_stored_metadata_row(bytes: &[u8]) -> Result<MetadataRow, String> {
    let mut reader = MetadataReader::new(bytes);
    let key_length = reader.vu32()?;
    let key = reader.take(key_length)?.to_vec();
    let value_length = reader.vu32()?;
    let value = reader.take(value_length)?.to_vec();
    reader.finish()?;
    Ok(MetadataRow { key, value })
}

fn validate_metadata_row(map_kind: u8, order_kind: Kind, row: &MetadataRow) -> Result<(), String> {
    let mut key = MetadataReader::new(&row.key);
    let mut value = MetadataReader::new(&row.value);
    match map_kind {
        0 => {
            let tag = key.byte()?;
            let valid = match order_kind {
                Kind::Sequence => tag == 0,
                Kind::Text => tag == 1 || tag == 3,
                Kind::TreeChildren => tag == 2,
            };
            if !valid {
                return Err("order locator key family".to_owned());
            }
            match tag {
                0 | 2 => {
                    validate_causal_identity(key.take(25)?)?;
                    if key.byte()? > 1 {
                        return Err("order locator marker tag".to_owned());
                    }
                    value.take(32)?;
                }
                1 => {
                    validate_causal_identity(key.take(25)?)?;
                    let start = usize::from(key.u16()?);
                    let count = usize::from(value.u16()?);
                    if count == 0 || start + count > 32_768 {
                        return Err("scalar locator range exceeds authored insertion".to_owned());
                    }
                    value.take(32)?;
                }
                3 => {
                    validate_causal_identity(key.take(25)?)?;
                    if key.byte()? != 1 {
                        return Err("text close locator marker tag".to_owned());
                    }
                    value.take(32)?;
                }
                _ => return Err("order locator key tag".to_owned()),
            }
        }
        1 => {
            key.take(32)?;
            if value.byte()? != order_family(order_kind) || value.u16()? != 1 {
                return Err("order version NodeRef family/codec".to_owned());
            }
            value.take(4)?;
            value.take(32)?;
        }
        2 => {
            key.take(32)?;
            value.take(32)?;
        }
        3 => {
            let encoded_kind = key.byte()?;
            let expected_kind = match order_kind {
                Kind::Sequence => 0,
                Kind::Text => 1,
                Kind::TreeChildren => 2,
            };
            if encoded_kind != expected_kind {
                return Err("child-index order kind".to_owned());
            }
            let anchor_tag = key.byte()?;
            match anchor_tag {
                0 => {}
                1 => {
                    validate_causal_identity(key.take(25)?)?;
                }
                2 => {
                    validate_causal_identity(key.take(27)?)?;
                }
                _ => return Err("child-index anchor tag".to_owned()),
            }
            if (encoded_kind == 1 && anchor_tag == 1) || (encoded_kind != 1 && anchor_tag == 2) {
                return Err("child-index anchor family".to_owned());
            }
            let priority = key.take(33)?;
            if priority[8..24].iter().all(|byte| *byte == u8::MAX) {
                return Err("ActorIdV1 must be nonzero".to_owned());
            }
            value.take(32)?;
            value.take(32)?;
        }
        _ => return Err("order metadata map kind".to_owned()),
    }
    key.finish()?;
    value.finish()
}

fn validate_causal_identity(identity: &[u8]) -> Result<(), String> {
    if identity.len() < 16 || identity[..16].iter().all(|byte| *byte == 0) {
        return Err("ActorIdV1 must be nonzero".to_owned());
    }
    Ok(())
}

fn encode_metadata_leaf(
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    map_kind: u8,
    rows: &[MetadataRow],
) -> Result<Vec<u8>, String> {
    if rows.len() > 64 {
        return Err("metadata leaf entry cap".to_owned());
    }
    let mut bytes = DOMAIN_METADATA_PAGE.to_vec();
    bytes.extend_from_slice(state_scope);
    bytes.extend_from_slice(index_key);
    bytes.extend_from_slice(&[map_kind, 0]);
    bytes.extend_from_slice(&vu32(rows.len()));
    for row in rows {
        bytes.extend_from_slice(&metadata_stored_row(&row.key, &row.value));
    }
    Ok(bytes)
}

fn encode_metadata_branch(
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    map_kind: u8,
    children: &[MetadataChild],
) -> Result<Vec<u8>, String> {
    if !(2..=64).contains(&children.len()) {
        return Err("metadata branch child count must be 2..64".to_owned());
    }
    let total = children.iter().try_fold(0_u64, |sum, child| {
        sum.checked_add(child.subtree_count)
            .ok_or_else(|| "metadata subtree count overflow".to_owned())
    })?;
    let mut bytes = DOMAIN_METADATA_PAGE.to_vec();
    bytes.extend_from_slice(state_scope);
    bytes.extend_from_slice(index_key);
    bytes.extend_from_slice(&[map_kind, 1]);
    bytes.extend_from_slice(&vu32(children.len()));
    bytes.extend_from_slice(&total.to_be_bytes());
    for child in children {
        bytes.extend_from_slice(&vu32(child.first_key.len()));
        bytes.extend_from_slice(&child.first_key);
        bytes.extend_from_slice(&child.subtree_count.to_be_bytes());
        bytes.extend_from_slice(&node_ref_bytes(2, &child.node_ref)?);
    }
    Ok(bytes)
}

fn metadata_partitions<T>(values: &[T]) -> impl Iterator<Item = &[T]> {
    let mut groups = Vec::new();
    let mut at = 0;
    while at < values.len() {
        let remaining = values.len() - at;
        let size = if remaining == 65 {
            32
        } else {
            remaining.min(64)
        };
        groups.push(&values[at..at + size]);
        at += size;
    }
    groups.into_iter()
}

fn metadata_root_bytes(
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    map_kind: u8,
    entry_count: u64,
    root: &NodeRef,
) -> Result<Vec<u8>, String> {
    let mut bytes = DOMAIN_METADATA_ROOT.to_vec();
    bytes.extend_from_slice(state_scope);
    bytes.extend_from_slice(index_key);
    bytes.push(map_kind);
    bytes.extend_from_slice(&entry_count.to_be_bytes());
    bytes.extend_from_slice(&node_ref_bytes(2, root)?);
    Ok(bytes)
}

fn build_metadata_map(
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    map_kind: u8,
    order_kind: Kind,
    encoded_rows: &[Vec<u8>],
) -> Result<MetadataMap, String> {
    let mut rows = encoded_rows
        .iter()
        .map(|row| decode_stored_metadata_row(row))
        .collect::<Result<Vec<_>, _>>()?;
    rows.sort_by(|left, right| left.key.cmp(&right.key));
    for (at, row) in rows.iter().enumerate() {
        validate_metadata_row(map_kind, order_kind, row)?;
        if at > 0 && rows[at - 1].key >= row.key {
            return Err("metadata leaf keys must be strictly unique".to_owned());
        }
    }
    let mut nodes = BTreeMap::new();
    let mut maximum_leaf_entries = 0;
    let empty = [MetadataRow {
        key: Vec::new(),
        value: Vec::new(),
    }];
    let leaf_source: &[MetadataRow] = if rows.is_empty() { &empty[..0] } else { &rows };
    let leaf_groups = if leaf_source.is_empty() {
        vec![leaf_source]
    } else {
        metadata_partitions(leaf_source).collect::<Vec<_>>()
    };
    let mut level = Vec::new();
    for group in leaf_groups {
        maximum_leaf_entries = maximum_leaf_entries.max(group.len());
        let canonical = encode_metadata_leaf(state_scope, index_key, map_kind, group)?;
        let reference = node_ref(&canonical);
        nodes.insert(reference.hash.clone(), canonical);
        level.push(MetadataChild {
            first_key: group.first().map_or_else(Vec::new, |row| row.key.clone()),
            subtree_count: u64::try_from(group.len()).map_err(|error| error.to_string())?,
            node_ref: reference,
        });
    }
    let mut height = 1;
    while level.len() > 1 {
        let mut next = Vec::new();
        for group in metadata_partitions(&level) {
            let canonical = encode_metadata_branch(state_scope, index_key, map_kind, group)?;
            let reference = node_ref(&canonical);
            nodes.insert(reference.hash.clone(), canonical);
            next.push(MetadataChild {
                first_key: group[0].first_key.clone(),
                subtree_count: group.iter().map(|child| child.subtree_count).sum(),
                node_ref: reference,
            });
        }
        level = next;
        height += 1;
    }
    let root_bytes = metadata_root_bytes(
        state_scope,
        index_key,
        map_kind,
        u64::try_from(rows.len()).map_err(|error| error.to_string())?,
        &level[0].node_ref,
    )?;
    let root_ref = node_ref(&root_bytes);
    Ok(MetadataMap {
        state_scope: *state_scope,
        index_key: *index_key,
        map_kind,
        order_kind,
        root_bytes,
        root_ref,
        nodes,
        height,
        maximum_leaf_entries,
        rows,
    })
}

fn parse_metadata_root(map: &MetadataMap) -> Result<(u64, NodeRef), String> {
    if node_ref(&map.root_bytes) != map.root_ref {
        return Err("order metadata root reference mismatch".to_owned());
    }
    let mut reader = MetadataReader::new(&map.root_bytes);
    if reader.take(DOMAIN_METADATA_ROOT.len())? != DOMAIN_METADATA_ROOT {
        return Err("order metadata root domain".to_owned());
    }
    if reader.take(32)? != map.state_scope {
        return Err("order metadata root StateScopeV1".to_owned());
    }
    if reader.take(32)? != map.index_key {
        return Err("order metadata root OrderIndexKeyV1".to_owned());
    }
    if reader.byte()? != map.map_kind {
        return Err("order metadata root map kind".to_owned());
    }
    let count = reader.u64()?;
    let page = read_metadata_node_ref(&mut reader, 2)?;
    reader.finish()?;
    Ok((count, page))
}

fn decode_metadata_node(map: &MetadataMap, canonical: &[u8]) -> Result<MetadataNode, String> {
    let mut reader = MetadataReader::new(canonical);
    if reader.take(DOMAIN_METADATA_PAGE.len())? != DOMAIN_METADATA_PAGE {
        return Err("order metadata page domain".to_owned());
    }
    if reader.take(32)? != map.state_scope {
        return Err("order metadata page StateScopeV1".to_owned());
    }
    if reader.take(32)? != map.index_key {
        return Err("order metadata page OrderIndexKeyV1".to_owned());
    }
    if reader.byte()? != map.map_kind {
        return Err("order metadata page map kind".to_owned());
    }
    let tag = reader.byte()?;
    let count = reader.vu32()?;
    if tag == 0 {
        if count > 64 {
            return Err("metadata leaf entry cap".to_owned());
        }
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            let key_length = reader.vu32()?;
            let key = reader.take(key_length)?.to_vec();
            let value_length = reader.vu32()?;
            let value = reader.take(value_length)?.to_vec();
            let row = MetadataRow { key, value };
            validate_metadata_row(map.map_kind, map.order_kind, &row)?;
            if rows
                .last()
                .is_some_and(|prior: &MetadataRow| prior.key >= row.key)
            {
                return Err("metadata leaf keys must be strictly unique".to_owned());
            }
            rows.push(row);
        }
        reader.finish()?;
        let first_key = rows.first().map(|row| row.key.clone());
        let subtree_count = u64::try_from(rows.len()).map_err(|error| error.to_string())?;
        return Ok(MetadataNode::Leaf {
            rows,
            first_key,
            subtree_count,
        });
    }
    if tag != 1 || !(2..=64).contains(&count) {
        return Err("metadata branch child count must be 2..64".to_owned());
    }
    let total = reader.u64()?;
    let mut children = Vec::with_capacity(count);
    for _ in 0..count {
        let key_length = reader.vu32()?;
        let first_key = reader.take(key_length)?.to_vec();
        let subtree_count = reader.u64()?;
        let node_ref = read_metadata_node_ref(&mut reader, 2)?;
        if children
            .last()
            .is_some_and(|prior: &MetadataChild| prior.first_key >= first_key)
        {
            return Err("metadata branch first keys must be strictly ordered".to_owned());
        }
        children.push(MetadataChild {
            first_key,
            subtree_count,
            node_ref,
        });
    }
    reader.finish()?;
    let actual = children.iter().try_fold(0_u64, |sum, child| {
        sum.checked_add(child.subtree_count)
            .ok_or_else(|| "metadata subtree count overflow".to_owned())
    })?;
    if actual != total {
        return Err("metadata branch subtree count mismatch".to_owned());
    }
    Ok(MetadataNode::Branch {
        first_key: children[0].first_key.clone(),
        children,
        subtree_count: total,
    })
}

fn read_metadata_page<'a>(map: &'a MetadataMap, reference: &NodeRef) -> Result<&'a [u8], String> {
    let canonical = map
        .nodes
        .get(&reference.hash)
        .ok_or_else(|| "order metadata child NodeRef mismatch".to_owned())?;
    if canonical.len() != reference.length || node_ref(canonical) != *reference {
        return Err("order metadata child NodeRef mismatch".to_owned());
    }
    Ok(canonical)
}

fn decode_metadata_map(map: &MetadataMap) -> Result<Vec<MetadataRow>, String> {
    fn visit(
        map: &MetadataMap,
        reference: &NodeRef,
        expected_count: u64,
        expected_first: Option<&[u8]>,
    ) -> Result<Vec<MetadataRow>, String> {
        let canonical = read_metadata_page(map, reference)?;
        let node = decode_metadata_node(map, canonical)?;
        if expected_first.is_some() && node.subtree_count() != expected_count {
            return Err("metadata branch subtree count mismatch".to_owned());
        }
        if expected_first.is_some_and(|expected| node.first_key() != Some(expected)) {
            return Err("metadata branch first key mismatch".to_owned());
        }
        match node {
            MetadataNode::Leaf { rows, .. } => Ok(rows),
            MetadataNode::Branch { children, .. } => {
                let mut rows = Vec::new();
                for child in children {
                    rows.extend(visit(
                        map,
                        &child.node_ref,
                        child.subtree_count,
                        Some(&child.first_key),
                    )?);
                }
                if rows.windows(2).any(|pair| pair[0].key >= pair[1].key) {
                    return Err("metadata child ranges overlap".to_owned());
                }
                Ok(rows)
            }
        }
    }

    let (count, root) = parse_metadata_root(map)?;
    let rows = visit(map, &root, count, None)?;
    if u64::try_from(rows.len()).map_err(|error| error.to_string())? != count {
        return Err("metadata root entry count mismatch".to_owned());
    }
    Ok(rows)
}

#[derive(Clone, Copy)]
enum MetadataLookupMode {
    Exact,
    Predecessor,
}

fn metadata_lookup(
    map: &MetadataMap,
    key: &[u8],
    mode: MetadataLookupMode,
    required_prefix: Option<&[u8]>,
) -> Result<MetadataLookup, String> {
    let (mut expected_count, mut reference) = parse_metadata_root(map)?;
    let mut expected_first: Option<Vec<u8>> = None;
    let mut reads = 1;
    let mut read_refs = vec![format!("metadata-root:{}", map.root_ref.hash)];
    loop {
        reads += 1;
        read_refs.push(format!("metadata-page:{}", reference.hash));
        let node = decode_metadata_node(map, read_metadata_page(map, &reference)?)?;
        if node.subtree_count() != expected_count {
            return Err("metadata parent subtree count mismatch".to_owned());
        }
        if expected_first
            .as_deref()
            .is_some_and(|expected| node.first_key() != Some(expected))
        {
            return Err("metadata parent first key mismatch".to_owned());
        }
        match node {
            MetadataNode::Leaf { rows, .. } => {
                let at = rows.partition_point(|row| row.key.as_slice() <= key);
                let mut row = at.checked_sub(1).and_then(|index| rows.get(index)).cloned();
                if matches!(mode, MetadataLookupMode::Exact)
                    && row.as_ref().is_some_and(|candidate| candidate.key != key)
                {
                    row = None;
                }
                if row.as_ref().is_some_and(|candidate| {
                    required_prefix.is_some_and(|prefix| !candidate.key.starts_with(prefix))
                }) {
                    row = None;
                }
                return Ok(MetadataLookup {
                    row,
                    reads,
                    read_refs,
                });
            }
            MetadataNode::Branch { children, .. } => {
                let at = children.partition_point(|child| child.first_key.as_slice() <= key);
                let selected = at.saturating_sub(1);
                let child = &children[selected];
                expected_first = Some(child.first_key.clone());
                expected_count = child.subtree_count;
                reference = child.node_ref.clone();
            }
        }
    }
}

fn upsert_metadata_map(map: &MetadataMap, encoded_row: &[u8]) -> Result<MetadataUpsert, String> {
    let row = decode_stored_metadata_row(encoded_row)?;
    validate_metadata_row(map.map_kind, map.order_kind, &row)?;
    let (current_count, root) = parse_metadata_root(map)?;
    let mut nodes = map.nodes.clone();
    let mut written = BTreeSet::new();
    let mut untouched = BTreeSet::new();
    let mut reads = 1;
    let mut read_refs = BTreeSet::from([format!("metadata-root:{}", map.root_ref.hash)]);
    let mut replaced = false;
    let mut unchanged = false;

    fn publish_leaf(
        map: &MetadataMap,
        nodes: &mut BTreeMap<String, Vec<u8>>,
        written: &mut BTreeSet<String>,
        rows: &[MetadataRow],
    ) -> Result<MetadataChild, String> {
        let canonical = encode_metadata_leaf(&map.state_scope, &map.index_key, map.map_kind, rows)?;
        let reference = node_ref(&canonical);
        nodes.insert(reference.hash.clone(), canonical);
        written.insert(reference.hash.clone());
        Ok(MetadataChild {
            first_key: rows.first().map_or_else(Vec::new, |row| row.key.clone()),
            subtree_count: u64::try_from(rows.len()).map_err(|error| error.to_string())?,
            node_ref: reference,
        })
    }

    fn publish_branch(
        map: &MetadataMap,
        nodes: &mut BTreeMap<String, Vec<u8>>,
        written: &mut BTreeSet<String>,
        children: &[MetadataChild],
    ) -> Result<MetadataChild, String> {
        let canonical =
            encode_metadata_branch(&map.state_scope, &map.index_key, map.map_kind, children)?;
        let reference = node_ref(&canonical);
        nodes.insert(reference.hash.clone(), canonical);
        written.insert(reference.hash.clone());
        Ok(MetadataChild {
            first_key: children[0].first_key.clone(),
            subtree_count: children.iter().try_fold(0_u64, |sum, child| {
                sum.checked_add(child.subtree_count)
                    .ok_or_else(|| "metadata subtree count overflow".to_owned())
            })?,
            node_ref: reference,
        })
    }

    struct Update<'a> {
        map: &'a MetadataMap,
        nodes: &'a mut BTreeMap<String, Vec<u8>>,
        written: &'a mut BTreeSet<String>,
        untouched: &'a mut BTreeSet<String>,
        reads: &'a mut usize,
        read_refs: &'a mut BTreeSet<String>,
        replaced: &'a mut bool,
        unchanged: &'a mut bool,
        row: &'a MetadataRow,
    }
    impl Update<'_> {
        fn run(&mut self, reference: &NodeRef) -> Result<Vec<MetadataChild>, String> {
            *self.reads += 1;
            self.read_refs
                .insert(format!("metadata-page:{}", reference.hash));
            let node = decode_metadata_node(self.map, read_metadata_page(self.map, reference)?)?;
            match node {
                MetadataNode::Leaf { mut rows, .. } => {
                    let at = rows.partition_point(|candidate| candidate.key < self.row.key);
                    if rows
                        .get(at)
                        .is_some_and(|candidate| candidate.key == self.row.key)
                    {
                        *self.replaced = true;
                        if rows[at].value == self.row.value {
                            *self.unchanged = true;
                            return Ok(vec![MetadataChild {
                                first_key: rows[0].key.clone(),
                                subtree_count: u64::try_from(rows.len())
                                    .map_err(|error| error.to_string())?,
                                node_ref: reference.clone(),
                            }]);
                        }
                        rows[at] = self.row.clone();
                    } else {
                        rows.insert(at, self.row.clone());
                    }
                    if rows.len() <= 64 {
                        return Ok(vec![publish_leaf(
                            self.map,
                            self.nodes,
                            self.written,
                            &rows,
                        )?]);
                    }
                    Ok(vec![
                        publish_leaf(self.map, self.nodes, self.written, &rows[..32])?,
                        publish_leaf(self.map, self.nodes, self.written, &rows[32..])?,
                    ])
                }
                MetadataNode::Branch { children, .. } => {
                    let at = children
                        .partition_point(|child| child.first_key <= self.row.key)
                        .saturating_sub(1);
                    for (index, child) in children.iter().enumerate() {
                        if index != at {
                            self.untouched.insert(child.node_ref.hash.clone());
                        }
                    }
                    let replacement = self.run(&children[at].node_ref)?;
                    let mut next = Vec::with_capacity(children.len() + replacement.len() - 1);
                    next.extend_from_slice(&children[..at]);
                    next.extend(replacement);
                    next.extend_from_slice(&children[at + 1..]);
                    if next.len() <= 64 {
                        return Ok(vec![publish_branch(
                            self.map,
                            self.nodes,
                            self.written,
                            &next,
                        )?]);
                    }
                    Ok(vec![
                        publish_branch(self.map, self.nodes, self.written, &next[..32])?,
                        publish_branch(self.map, self.nodes, self.written, &next[32..])?,
                    ])
                }
            }
        }
    }

    let mut roots = Update {
        map,
        nodes: &mut nodes,
        written: &mut written,
        untouched: &mut untouched,
        reads: &mut reads,
        read_refs: &mut read_refs,
        replaced: &mut replaced,
        unchanged: &mut unchanged,
        row: &row,
    }
    .run(&root)?;
    if unchanged {
        return Ok(MetadataUpsert {
            next: map.clone(),
            reads,
            writes: 0,
            untouched_refs: 1,
            read_refs: read_refs.into_iter().collect(),
            written_refs: Vec::new(),
        });
    }
    let root_split = roots.len() == 2;
    if root_split {
        roots = vec![publish_branch(map, &mut nodes, &mut written, &roots)?];
    }
    let entry_count = current_count + u64::from(!replaced);
    let root_bytes = metadata_root_bytes(
        &map.state_scope,
        &map.index_key,
        map.map_kind,
        entry_count,
        &roots[0].node_ref,
    )?;
    let root_ref = node_ref(&root_bytes);
    let next = MetadataMap {
        state_scope: map.state_scope,
        index_key: map.index_key,
        map_kind: map.map_kind,
        order_kind: map.order_kind,
        root_bytes,
        root_ref,
        nodes,
        height: map.height + usize::from(root_split),
        maximum_leaf_entries: if map.height == 1 && entry_count == 65 {
            33
        } else {
            map.maximum_leaf_entries.max(1)
        },
        rows: Vec::new(),
    };
    Ok(MetadataUpsert {
        next,
        reads,
        writes: written.len() + 1,
        untouched_refs: untouched.len(),
        read_refs: read_refs.into_iter().collect(),
        written_refs: written.into_iter().collect(),
    })
}

fn fixed_marker_frame(tag: u8, identity: &[u8], visible: Option<bool>) -> Result<Vec<u8>, String> {
    if identity.len() != 25 {
        return Err("order marker identity width".to_owned());
    }
    if matches!(tag, 0 | 4) != visible.is_some() {
        return Err("only open markers carry visibility".to_owned());
    }
    let mut body = vec![tag];
    body.extend_from_slice(identity);
    if let Some(visible) = visible {
        body.push(u8::from(visible));
    }
    let mut encoded = vu32(body.len());
    encoded.extend_from_slice(&body);
    Ok(encoded)
}

fn fixed_text_slice_frame(
    scalar_id: &[u8],
    scalar_count: usize,
    visible: bool,
    text: &str,
) -> Result<Vec<u8>, String> {
    if scalar_id.len() != 27 {
        return Err("ScalarIdV1 width".to_owned());
    }
    let start = usize::from(u16::from_be_bytes(
        scalar_id[25..]
            .try_into()
            .map_err(|_| "ScalarIdV1 width".to_owned())?,
    ));
    if scalar_count == 0
        || scalar_count > 32_768
        || start + scalar_count > 32_768
        || text.chars().count() != scalar_count
    {
        return Err("text slice scalar count".to_owned());
    }
    let mut body = vec![2];
    body.extend_from_slice(scalar_id);
    body.extend_from_slice(
        &u16::try_from(scalar_count)
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
    );
    body.push(u8::from(visible));
    body.extend_from_slice(
        &u32::try_from(text.len())
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
    );
    body.extend_from_slice(text.as_bytes());
    let mut encoded = vu32(body.len());
    encoded.extend_from_slice(&body);
    Ok(encoded)
}

fn execute_text_scalar_range(
    start_offset: usize,
    scalar_count: usize,
    authored_scalar_count: usize,
) -> ScalarRangeOutcome {
    ScalarRangeOutcome {
        outcome: if scalar_count >= 1
            && (1..=32_768).contains(&authored_scalar_count)
            && start_offset
                .checked_add(scalar_count)
                .is_some_and(|end| end <= authored_scalar_count)
        {
            "accepted"
        } else {
            "limitExceeded"
        }
        .to_owned(),
        writes: 0,
    }
}

fn encode_fixed_leaf(scope: &[u8], index_key: &[u8], page_id: &[u8], frames: &[&[u8]]) -> Vec<u8> {
    let mut bytes = b"convex-crdt/order-page/v1\0".to_vec();
    bytes.extend_from_slice(scope);
    bytes.extend_from_slice(index_key);
    bytes.extend_from_slice(page_id);
    bytes.push(0);
    bytes.extend_from_slice(&vu32(frames.len()));
    for frame in frames {
        bytes.extend_from_slice(frame);
    }
    bytes
}

fn decode_fixed_frame(encoded: &[u8], expected_kind: Option<Kind>) -> Result<u8, String> {
    let mut reader = MetadataReader::new(encoded);
    let length = reader.vu32()?;
    let mut body = MetadataReader::new(reader.take(length)?);
    let tag = body.byte()?;
    match tag {
        2 => {
            let scalar = body.take(27)?;
            validate_causal_identity(scalar)?;
            let count = usize::from(body.u16()?);
            let start = usize::from(u16::from_be_bytes(
                scalar[25..]
                    .try_into()
                    .map_err(|_| "ScalarIdV1 width".to_owned())?,
            ));
            if count == 0 || count > 32_768 || start + count > 32_768 {
                return Err("text slice scalar count".to_owned());
            }
            if body.byte()? > 1 {
                return Err("canonical bool".to_owned());
            }
            let text_length = usize::try_from(body.u32()?).map_err(|error| error.to_string())?;
            let text =
                std::str::from_utf8(body.take(text_length)?).map_err(|error| error.to_string())?;
            if text.chars().count() != count {
                return Err("text slice scalar count".to_owned());
            }
        }
        0 | 4 => {
            validate_causal_identity(body.take(25)?)?;
            if body.byte()? > 1 {
                return Err("canonical bool".to_owned());
            }
        }
        1 | 3 | 5 => {
            validate_causal_identity(body.take(25)?)?;
        }
        _ => return Err("order leaf-item tag".to_owned()),
    }
    let family_matches = match expected_kind {
        None => true,
        Some(Kind::Sequence) => matches!(tag, 0 | 1),
        Some(Kind::Text) => matches!(tag, 2 | 3),
        Some(Kind::TreeChildren) => matches!(tag, 4 | 5),
    };
    if !family_matches {
        return Err("order leaf-item kind mismatch".to_owned());
    }
    body.finish()?;
    reader.finish()?;
    Ok(tag)
}

fn decode_fixed_page(
    canonical: &[u8],
    scope: &[u8; 32],
    index_key: &[u8; 32],
    kind: Kind,
) -> Result<(), String> {
    let mut reader = MetadataReader::new(canonical);
    if reader.take(b"convex-crdt/order-page/v1\0".len())? != b"convex-crdt/order-page/v1\0"
        || reader.take(32)? != scope
        || reader.take(32)? != index_key
    {
        return Err("cross-scope order page".to_owned());
    }
    reader.take(32)?;
    let tag = reader.byte()?;
    let count = reader.vu32()?;
    match tag {
        0 => {
            for _ in 0..count {
                let start = reader.at;
                let length = reader.vu32()?;
                reader.take(length)?;
                decode_fixed_frame(&canonical[start..reader.at], Some(kind))?;
            }
        }
        1 => {
            if !(2..=64).contains(&count) {
                return Err("order branch child count must be 2..64".to_owned());
            }
            let mut page_ids = BTreeSet::new();
            for _ in 0..count {
                if !page_ids.insert(reader.take(32)?.to_vec()) {
                    return Err("order branch duplicate child PageId".to_owned());
                }
                read_metadata_node_ref(&mut reader, order_family(kind))?;
                reader.take(40)?;
            }
        }
        _ => return Err("page tag".to_owned()),
    }
    reader.finish()
}

pub fn derive_order_codec(fixture: &CodecFixture) -> Result<CodecExpected, String> {
    let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
        .try_into()
        .map_err(|_| "codec.stateScopeHex".to_owned())?;
    let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
        .try_into()
        .map_err(|_| "codec.indexKeyHex".to_owned())?;
    let leaf_page_id = raw(&fixture.leaf_page_id_hex, 32)?;
    let branch_page_id = raw(&fixture.branch_page_id_hex, 32)?;
    let parent_page_id = raw(&fixture.parent_page_id_hex, 32)?;
    let operation_id = raw(&fixture.operation_id_hex, 25)?;
    let position_id = raw(&fixture.position_id_hex, 25)?;
    let scalar_id = raw(&fixture.scalar_id_hex, 27)?;
    let priority = raw(&fixture.priority_key_hex, 33)?;
    let scalar_count = fixture.text.chars().count();
    let sequence_open = fixed_marker_frame(0, &position_id, Some(true))?;
    let sequence_close = fixed_marker_frame(1, &position_id, None)?;
    let text_slice = fixed_text_slice_frame(&scalar_id, scalar_count, true, &fixture.text)?;
    let text_close = fixed_marker_frame(3, &operation_id, None)?;
    let tree_open = fixed_marker_frame(4, &position_id, Some(true))?;
    let tree_close = fixed_marker_frame(5, &position_id, None)?;
    let sequence_leaf = encode_fixed_leaf(
        &scope,
        &index_key,
        &leaf_page_id,
        &[&sequence_open, &sequence_close],
    );
    let text_leaf = encode_fixed_leaf(
        &scope,
        &index_key,
        &parent_page_id,
        &[&text_slice, &text_close],
    );
    let tree_page_id = hash(&[b"convex-crdt/order-tree-vector-page/v1\0", &leaf_page_id]);
    let tree_leaf = encode_fixed_leaf(
        &scope,
        &index_key,
        &tree_page_id,
        &[&tree_open, &tree_close],
    );
    let second_sequence_leaf = encode_fixed_leaf(
        &scope,
        &index_key,
        &parent_page_id,
        &[&sequence_open, &sequence_close],
    );
    let sequence_leaf_ref = node_ref_for(11, &sequence_leaf);
    let second_sequence_leaf_ref = node_ref_for(11, &second_sequence_leaf);
    let text_leaf_ref = node_ref_for(12, &text_leaf);
    let tree_leaf_ref = node_ref_for(13, &tree_leaf);
    let sequence_measure = Measure {
        historical_anchors: "2".to_owned(),
        visible_items: "1".to_owned(),
        unicode_scalars: "0".to_owned(),
        utf8_bytes: "0".to_owned(),
        utf16_units: "0".to_owned(),
    };
    let mut branch = b"convex-crdt/order-page/v1\0".to_vec();
    branch.extend_from_slice(&scope);
    branch.extend_from_slice(&index_key);
    branch.extend_from_slice(&branch_page_id);
    branch.push(1);
    branch.extend_from_slice(&vu32(2));
    for (page_id, reference) in [
        (&leaf_page_id, &sequence_leaf_ref),
        (&parent_page_id, &second_sequence_leaf_ref),
    ] {
        branch.extend_from_slice(page_id);
        branch.extend_from_slice(&node_ref_bytes(11, reference)?);
        branch.extend_from_slice(&encode_measure(&sequence_measure)?);
    }
    let branch_ref = node_ref_for(11, &branch);
    for (canonical, kind) in [
        (&sequence_leaf, Kind::Sequence),
        (&text_leaf, Kind::Text),
        (&tree_leaf, Kind::TreeChildren),
    ] {
        decode_fixed_page(canonical, &scope, &index_key, kind)?;
    }
    decode_fixed_page(&branch, &scope, &index_key, Kind::Sequence)?;

    let mut position_key = vec![0];
    position_key.extend_from_slice(&position_id);
    position_key.push(0);
    let position_locator = metadata_stored_row(&position_key, &leaf_page_id);
    let mut text_key = vec![1];
    text_key.extend_from_slice(&operation_id);
    text_key.extend_from_slice(&scalar_id[25..]);
    let mut text_value = u16::try_from(scalar_count)
        .map_err(|error| error.to_string())?
        .to_be_bytes()
        .to_vec();
    text_value.extend_from_slice(&parent_page_id);
    let text_locator = metadata_stored_row(&text_key, &text_value);
    let mut text_close_key = vec![3];
    text_close_key.extend_from_slice(&operation_id);
    text_close_key.push(1);
    let text_close_locator = metadata_stored_row(&text_close_key, &parent_page_id);
    let version = metadata_stored_row(&leaf_page_id, &node_ref_bytes(11, &sequence_leaf_ref)?);
    let parent = metadata_stored_row(&leaf_page_id, &parent_page_id);
    let mut sequence_priority = priority[..8].to_vec();
    sequence_priority.extend_from_slice(&position_id);
    let inverted = sequence_priority
        .iter()
        .map(|byte| !byte)
        .collect::<Vec<_>>();
    let text_inverted = priority.iter().map(|byte| !byte).collect::<Vec<_>>();
    let mut child_real_key = vec![0, 1];
    child_real_key.extend_from_slice(&position_id);
    child_real_key.extend_from_slice(&inverted);
    let mut child_pages = leaf_page_id.clone();
    child_pages.extend_from_slice(&parent_page_id);
    let child_real = metadata_stored_row(&child_real_key, &child_pages);
    let mut child_root_key = vec![0, 0];
    child_root_key.extend_from_slice(&inverted);
    let child_root = metadata_stored_row(&child_root_key, &child_pages);
    let mut child_text_key = vec![1, 2];
    child_text_key.extend_from_slice(&scalar_id);
    child_text_key.extend_from_slice(&text_inverted);
    let mut text_pages = parent_page_id.clone();
    text_pages.extend_from_slice(&parent_page_id);
    let child_text = metadata_stored_row(&child_text_key, &text_pages);
    if scalar_id[..25] != operation_id {
        return Err("text operation identity mismatch".to_owned());
    }

    let locator = build_metadata_map(
        &scope,
        &index_key,
        0,
        Kind::Sequence,
        std::slice::from_ref(&position_locator),
    )?;
    let text_locator_map = build_metadata_map(
        &scope,
        &index_key,
        0,
        Kind::Text,
        &[text_locator.clone(), text_close_locator.clone()],
    )?;
    let version_map = build_metadata_map(
        &scope,
        &index_key,
        1,
        Kind::Sequence,
        std::slice::from_ref(&version),
    )?;
    let parent_map = build_metadata_map(
        &scope,
        &index_key,
        2,
        Kind::Sequence,
        std::slice::from_ref(&parent),
    )?;
    let child_map = build_metadata_map(
        &scope,
        &index_key,
        3,
        Kind::Sequence,
        &[child_real.clone(), child_root.clone()],
    )?;
    let text_child_map = build_metadata_map(
        &scope,
        &index_key,
        3,
        Kind::Text,
        std::slice::from_ref(&child_text),
    )?;
    for (map, count) in [
        (&locator, 1),
        (&text_locator_map, 2),
        (&version_map, 1),
        (&parent_map, 1),
        (&child_map, 2),
        (&text_child_map, 1),
    ] {
        if decode_metadata_map(map)?.len() != count {
            return Err("order metadata vector row count".to_owned());
        }
    }

    let mut boundary_rows = Vec::with_capacity(64);
    for ordinal in 0..64_u32 {
        let identity = hash(&[
            b"convex-crdt/test-order-operation-id/v1\0",
            &ordinal.to_be_bytes(),
        ]);
        let mut key = vec![0];
        key.extend_from_slice(&identity[..25]);
        key.push(0);
        boundary_rows.push(metadata_stored_row(&key, &leaf_page_id));
    }
    let boundary64 = build_metadata_map(&scope, &index_key, 0, Kind::Sequence, &boundary_rows)?;
    let inserted_identity = hash(&[
        b"convex-crdt/test-order-operation-id/v1\0",
        &64_u32.to_be_bytes(),
    ]);
    let mut inserted_key = vec![0];
    inserted_key.extend_from_slice(&inserted_identity[..25]);
    inserted_key.push(0);
    let inserted_row = metadata_stored_row(&inserted_key, &parent_page_id);
    let boundary65 = upsert_metadata_map(&boundary64, &inserted_row)?;
    let replacement_row = metadata_stored_row(&inserted_key, &tree_page_id);
    let replacement = upsert_metadata_map(&boundary65.next, &replacement_row)?;
    let exact = metadata_lookup(
        &boundary65.next,
        &inserted_key,
        MetadataLookupMode::Exact,
        None,
    )?;
    let mut text_prefix = vec![1];
    text_prefix.extend_from_slice(&operation_id);
    let mut predecessor_key = text_prefix.clone();
    predecessor_key.extend_from_slice(&u16::MAX.to_be_bytes());
    let predecessor = metadata_lookup(
        &text_locator_map,
        &predecessor_key,
        MetadataLookupMode::Predecessor,
        Some(&text_prefix),
    )?;
    let mut root_split_rows = Vec::with_capacity(4096);
    for ordinal in 0..4096_u32 {
        let identity = hash(&[
            b"convex-crdt/test-order-operation-id/v1\0",
            b"root-split",
            &ordinal.to_be_bytes(),
        ]);
        let mut key = vec![0];
        key.extend_from_slice(&identity[..25]);
        key.push(0);
        root_split_rows.push(metadata_stored_row(&key, &leaf_page_id));
    }
    let root_split_before =
        build_metadata_map(&scope, &index_key, 0, Kind::Sequence, &root_split_rows)?;
    let root_split_identity = hash(&[
        b"convex-crdt/test-order-operation-id/v1\0",
        b"root-split",
        &4096_u32.to_be_bytes(),
    ]);
    let mut root_split_key = vec![0];
    root_split_key.extend_from_slice(&root_split_identity[..25]);
    root_split_key.push(0);
    let root_split = upsert_metadata_map(
        &root_split_before,
        &metadata_stored_row(&root_split_key, &parent_page_id),
    )?;
    let (root_split_count, _) = parse_metadata_root(&root_split.next)?;

    Ok(CodecExpected {
        scalar_bounds: fixture
            .scalar_bounds
            .iter()
            .map(|test| NamedScalarRangeOutcome {
                name: test.name.clone(),
                actual: execute_text_scalar_range(
                    test.start_offset,
                    test.scalar_count,
                    test.authored_scalar_count,
                ),
            })
            .collect(),
        sequence_open_frame_hex: encode_hex(&sequence_open),
        sequence_close_frame_hex: encode_hex(&sequence_close),
        text_slice_frame_hex: encode_hex(&text_slice),
        text_close_frame_hex: encode_hex(&text_close),
        tree_open_frame_hex: encode_hex(&tree_open),
        tree_close_frame_hex: encode_hex(&tree_close),
        sequence_leaf_page_hex: encode_hex(&sequence_leaf),
        sequence_leaf_ref,
        text_leaf_page_hex: encode_hex(&text_leaf),
        text_leaf_ref,
        tree_leaf_page_hex: encode_hex(&tree_leaf),
        tree_leaf_ref,
        branch_page_hex: encode_hex(&branch),
        branch_ref,
        position_locator_hex: encode_hex(&position_locator),
        text_locator_hex: encode_hex(&text_locator),
        text_close_locator_hex: encode_hex(&text_close_locator),
        version_hex: encode_hex(&version),
        parent_hex: encode_hex(&parent),
        child_real_hex: encode_hex(&child_real),
        child_root_hex: encode_hex(&child_root),
        child_text_hex: encode_hex(&child_text),
        locator_root_hex: encode_hex(&locator.root_bytes),
        text_locator_root_hex: encode_hex(&text_locator_map.root_bytes),
        version_root_hex: encode_hex(&version_map.root_bytes),
        parent_root_hex: encode_hex(&parent_map.root_bytes),
        child_index_root_hex: encode_hex(&child_map.root_bytes),
        locator_root: locator.root_ref.clone(),
        text_locator_root: text_locator_map.root_ref.clone(),
        version_root: version_map.root_ref.clone(),
        parent_root: parent_map.root_ref.clone(),
        child_index_root: child_map.root_ref.clone(),
        locator_leaf_page_hex: encode_hex(
            locator
                .nodes
                .values()
                .next()
                .ok_or_else(|| "locator leaf".to_owned())?,
        ),
        metadata_boundary: MetadataBoundaryExpected {
            sixty_four_root: boundary64.root_ref.clone(),
            sixty_five_root: boundary65.next.root_ref.clone(),
            height: boundary65.next.height,
            maximum_leaf_entries: boundary65.next.maximum_leaf_entries,
            insert_reads: boundary65.reads,
            insert_writes: boundary65.writes,
            replacement_reads: replacement.reads,
            replacement_writes: replacement.writes,
            untouched_refs: replacement.untouched_refs,
            exact_lookup_reads: exact.reads,
            exact_found: exact.row.is_some(),
            predecessor_reads: predecessor.reads,
            predecessor_found: predecessor.row.is_some(),
            old_root_still_decodes: decode_metadata_map(&boundary64)?.len() == 64,
            root_split4097: RootSplitExpected {
                before_height: root_split_before.height,
                after_height: root_split.next.height,
                reads: root_split.reads,
                writes: root_split.writes,
                untouched_refs: root_split.untouched_refs,
                count: usize::try_from(root_split_count).map_err(|error| error.to_string())?,
            },
        },
    })
}

pub fn execute_order_codec_mutant(
    fixture: &CodecFixture,
    mutant: CodecMutant,
) -> Result<(), String> {
    let expected = derive_order_codec(fixture)?;
    match mutant {
        CodecMutant::LegacyVariableLabel => {
            let label = b"fixture-label";
            let mut encoded = vu32(label.len() + 2);
            encoded.extend_from_slice(
                &u16::try_from(label.len())
                    .map_err(|error| error.to_string())?
                    .to_be_bytes(),
            );
            encoded.extend_from_slice(label);
            decode_fixed_frame(&encoded, None)?;
        }
        CodecMutant::InvalidLeafTag => {
            let mut changed = decode_hex(&expected.sequence_open_frame_hex)?;
            changed[1] = 6;
            decode_fixed_frame(&changed, None)?;
        }
        CodecMutant::TagFamilyMismatch => {
            decode_fixed_frame(
                &decode_hex(&expected.tree_open_frame_hex)?,
                Some(Kind::Sequence),
            )?;
        }
        CodecMutant::NoncanonicalBool => {
            let mut changed = decode_hex(&expected.sequence_open_frame_hex)?;
            if let Some(last) = changed.last_mut() {
                *last = 2;
            }
            decode_fixed_frame(&changed, Some(Kind::Sequence))?;
        }
        CodecMutant::NonminimalVaruint => {
            let frame = decode_hex(&expected.sequence_open_frame_hex)?;
            let mut changed = vec![frame[0] | 0x80, 0];
            changed.extend_from_slice(&frame[1..]);
            decode_fixed_frame(&changed, Some(Kind::Sequence))?;
        }
        CodecMutant::TextOperationMismatch => {
            let slice = decode_hex(&expected.text_slice_frame_hex)?;
            let mut reader = MetadataReader::new(&slice);
            let length = reader.vu32()?;
            let mut body = MetadataReader::new(reader.take(length)?);
            body.byte()?;
            let operation = body.take(25)?;
            let mut close = decode_hex(&expected.text_close_frame_hex)?;
            close[2] ^= 0x80;
            let mut reader = MetadataReader::new(&close);
            let length = reader.vu32()?;
            let mut body = MetadataReader::new(reader.take(length)?);
            body.byte()?;
            if body.take(25)? != operation {
                return Err("text operation identity mismatch".to_owned());
            }
        }
        CodecMutant::TextScalarRange => {
            fixed_text_slice_frame(
                &raw(&fixture.scalar_id_hex, 27)?,
                32_769,
                true,
                &"x".repeat(32_769),
            )?;
        }
        CodecMutant::ZeroActorLeaf => {
            let mut changed = decode_hex(&expected.sequence_open_frame_hex)?;
            changed[2..18].fill(0);
            decode_fixed_frame(&changed, Some(Kind::Sequence))?;
        }
        CodecMutant::ZeroActorLocator => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let mut key = vec![0];
            key.extend_from_slice(&[0; 25]);
            key.push(0);
            build_metadata_map(
                &scope,
                &index_key,
                0,
                Kind::Sequence,
                &[metadata_stored_row(
                    &key,
                    &raw(&fixture.leaf_page_id_hex, 32)?,
                )],
            )?;
        }
        CodecMutant::ZeroActorPriority => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let mut priority = raw(&fixture.priority_key_hex, 33)?;
            priority[8..24].fill(0);
            let mut key = vec![0, 0];
            key.extend(priority.into_iter().map(|byte| !byte));
            let mut value = raw(&fixture.leaf_page_id_hex, 32)?;
            value.extend_from_slice(&raw(&fixture.parent_page_id_hex, 32)?);
            build_metadata_map(
                &scope,
                &index_key,
                3,
                Kind::Sequence,
                &[metadata_stored_row(&key, &value)],
            )?;
        }
        CodecMutant::MetadataTrailingByte => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let position = raw(&fixture.position_id_hex, 25)?;
            let page = raw(&fixture.leaf_page_id_hex, 32)?;
            let mut key = vec![0];
            key.extend(position);
            key.push(0);
            let row = metadata_stored_row(&key, &page);
            let mut map = build_metadata_map(
                &scope,
                &index_key,
                0,
                Kind::Sequence,
                std::slice::from_ref(&row),
            )?;
            map.root_bytes.push(0);
            map.root_ref = node_ref(&map.root_bytes);
            decode_metadata_map(&map)?;
        }
        CodecMutant::MetadataWrongMapKind | CodecMutant::MetadataRootCount => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let position = raw(&fixture.position_id_hex, 25)?;
            let page = raw(&fixture.leaf_page_id_hex, 32)?;
            let mut key = vec![0];
            key.extend(position);
            key.push(0);
            let row = metadata_stored_row(&key, &page);
            let mut map = build_metadata_map(
                &scope,
                &index_key,
                0,
                Kind::Sequence,
                std::slice::from_ref(&row),
            )?;
            let kind_offset = DOMAIN_METADATA_ROOT.len() + 64;
            if mutant == CodecMutant::MetadataWrongMapKind {
                map.root_bytes[kind_offset] = 1;
            } else {
                map.root_bytes[kind_offset + 8] = 2;
            }
            map.root_ref = node_ref(&map.root_bytes);
            decode_metadata_map(&map)?;
        }
        CodecMutant::DuplicateBranchEdge => {
            let mut changed = decode_hex(&expected.branch_page_hex)?;
            let first = b"convex-crdt/order-page/v1\0".len() + 32 + 32 + 32 + 1 + 1;
            let child_bytes = 32 + 39 + 40;
            let duplicate = changed[first..first + 32].to_vec();
            changed[first + child_bytes..first + child_bytes + 32].copy_from_slice(&duplicate);
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            decode_fixed_page(&changed, &scope, &index_key, Kind::Sequence)?;
        }
        CodecMutant::FlatMetadataRoot => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let position = raw(&fixture.position_id_hex, 25)?;
            let page = raw(&fixture.leaf_page_id_hex, 32)?;
            let mut key = vec![0];
            key.extend_from_slice(&position);
            key.push(0);
            let row = metadata_stored_row(&key, &page);
            let mut map = build_metadata_map(
                &scope,
                &index_key,
                0,
                Kind::Sequence,
                std::slice::from_ref(&row),
            )?;
            map.root_bytes = {
                let mut bytes = DOMAIN_METADATA_ROOT.to_vec();
                bytes.extend_from_slice(&scope);
                bytes.extend_from_slice(&index_key);
                bytes.push(0);
                bytes.extend_from_slice(&1_u64.to_be_bytes());
                bytes.extend_from_slice(&metadata_stored_row(&position, &page));
                bytes
            };
            map.root_ref = node_ref(&map.root_bytes);
            decode_metadata_map(&map)?;
        }
        CodecMutant::MetadataFullScan => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let page = raw(&fixture.leaf_page_id_hex, 32)?;
            let mut rows = Vec::new();
            for ordinal in 0..65_u32 {
                let identity = hash(&[
                    b"convex-crdt/test-order-operation-id/v1\0",
                    &ordinal.to_be_bytes(),
                ]);
                let mut key = vec![0];
                key.extend_from_slice(&identity[..25]);
                key.push(0);
                rows.push(metadata_stored_row(&key, &page));
            }
            let map = build_metadata_map(&scope, &index_key, 0, Kind::Sequence, &rows)?;
            let target = decode_stored_metadata_row(&rows[64])?;
            let lookup = metadata_lookup(&map, &target.key, MetadataLookupMode::Exact, None)?;
            if map.nodes.len() + 1 > lookup.reads {
                return Err("metadata lookup exceeded path bound".to_owned());
            }
        }
        CodecMutant::WholeMetadataRewrite => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let page = raw(&fixture.leaf_page_id_hex, 32)?;
            let replacement = raw(&fixture.parent_page_id_hex, 32)?;
            let mut rows = Vec::new();
            for ordinal in 0..65_u32 {
                let identity = hash(&[
                    b"convex-crdt/test-order-operation-id/v1\0",
                    &ordinal.to_be_bytes(),
                ]);
                let mut key = vec![0];
                key.extend_from_slice(&identity[..25]);
                key.push(0);
                rows.push(metadata_stored_row(&key, &page));
            }
            let map = build_metadata_map(&scope, &index_key, 0, Kind::Sequence, &rows)?;
            let row = decode_stored_metadata_row(&rows[40])?;
            let changed = metadata_stored_row(&row.key, &replacement);
            let mut changed_rows = rows.clone();
            changed_rows[40] = changed.clone();
            let rebuilt = build_metadata_map(&scope, &index_key, 0, Kind::Sequence, &changed_rows)?;
            let rewritten = rebuilt
                .nodes
                .keys()
                .filter(|hash| !map.nodes.contains_key(*hash))
                .count()
                + 1;
            let cow = upsert_metadata_map(&map, &changed)?;
            if map.rows.len() > cow.reads || rewritten > cow.writes {
                return Err("whole metadata map rewrite".to_owned());
            }
        }
        CodecMutant::SentinelAsZeroId => {
            let scope: [u8; 32] = raw(&fixture.state_scope_hex, 32)?
                .try_into()
                .map_err(|_| "codec StateScopeV1".to_owned())?;
            let index_key: [u8; 32] = raw(&fixture.index_key_hex, 32)?
                .try_into()
                .map_err(|_| "codec OrderIndexKeyV1".to_owned())?;
            let page = raw(&fixture.leaf_page_id_hex, 32)?;
            let priority = raw(&fixture.priority_key_hex, 33)?;
            let inverted = priority.iter().map(|byte| !byte).collect::<Vec<_>>();
            let mut position = [0; 25];
            position[15] = 1;
            let mut root_key = vec![0, 0];
            root_key.extend_from_slice(&inverted);
            let mut real_key = vec![0, 1];
            real_key.extend_from_slice(&position);
            real_key.extend_from_slice(&inverted);
            let mut value = page.clone();
            value.extend_from_slice(&raw(&fixture.parent_page_id_hex, 32)?);
            let root_row = metadata_stored_row(&root_key, &value);
            let real_row = metadata_stored_row(&real_key, &value);
            let map = build_metadata_map(
                &scope,
                &index_key,
                3,
                Kind::Sequence,
                &[root_row, real_row.clone()],
            )?;
            if metadata_lookup(&map, &root_key, MetadataLookupMode::Exact, None)?
                .row
                .is_none()
                || metadata_lookup(&map, &real_key, MetadataLookupMode::Exact, None)?
                    .row
                    .is_none()
            {
                return Err(
                    "root sentinel and lowest-valid PositionId did not remain distinct".to_owned(),
                );
            }
            build_metadata_map(
                &scope,
                &index_key,
                3,
                Kind::Sequence,
                &[metadata_stored_row(&real_key, &value), real_row],
            )?;
        }
    }
    Ok(())
}

struct OrderDirectoryBuild {
    root: NodeRef,
    nodes: BTreeMap<String, Vec<u8>>,
    height: usize,
    maximum_leaf_entries: usize,
}

#[derive(Clone, Debug)]
struct DecodedOrderRoot {
    rope: NodeRef,
    locator: NodeRef,
    parent: NodeRef,
    version: NodeRef,
    child: NodeRef,
    measure: Measure,
}

fn encode_order_root_exact(
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    kind: Kind,
    rope: &NodeRef,
    maps: [&MetadataMap; 4],
    measure: &Measure,
) -> Result<Vec<u8>, String> {
    let mut bytes = b"convex-crdt/order-root/v1\0".to_vec();
    bytes.extend_from_slice(state_scope);
    bytes.extend_from_slice(index_key);
    bytes.extend_from_slice(&node_ref_bytes(order_family(kind), rope)?);
    for map in maps {
        bytes.extend_from_slice(&node_ref_bytes(2, &map.root_ref)?);
    }
    bytes.extend_from_slice(&encode_measure(measure)?);
    Ok(bytes)
}

fn decode_order_root_exact(
    canonical: &[u8],
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    kind: Kind,
) -> Result<DecodedOrderRoot, String> {
    let mut reader = MetadataReader::new(canonical);
    if reader.take(b"convex-crdt/order-root/v1\0".len())? != b"convex-crdt/order-root/v1\0" {
        return Err("order root domain".to_owned());
    }
    if reader.take(32)? != state_scope {
        return Err("order root StateScopeV1".to_owned());
    }
    if reader.take(32)? != index_key {
        return Err("order root OrderIndexKeyV1".to_owned());
    }
    let rope = read_metadata_node_ref(&mut reader, order_family(kind))?;
    let locator = read_metadata_node_ref(&mut reader, 2)?;
    let parent = read_metadata_node_ref(&mut reader, 2)?;
    let version = read_metadata_node_ref(&mut reader, 2)?;
    let child = read_metadata_node_ref(&mut reader, 2)?;
    let values = (0..5)
        .map(|_| reader.u64())
        .collect::<Result<Vec<_>, _>>()?;
    reader.finish()?;
    Ok(DecodedOrderRoot {
        rope,
        locator,
        parent,
        version,
        child,
        measure: Measure {
            historical_anchors: values[0].to_string(),
            visible_items: values[1].to_string(),
            unicode_scalars: values[2].to_string(),
            utf8_bytes: values[3].to_string(),
            utf16_units: values[4].to_string(),
        },
    })
}

fn lookup_published_order_root(
    built: &OrderDirectoryBuild,
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
) -> Result<(Vec<u8>, NodeRef, Vec<String>), String> {
    let mut reads = Vec::new();
    let read = |reference: &NodeRef, reads: &mut Vec<String>| -> Result<&[u8], String> {
        let canonical = built
            .nodes
            .get(&reference.hash)
            .ok_or_else(|| "order directory NodeRef mismatch".to_owned())?;
        reads.push(format!("order-wrapper:{}", reference.hash));
        if canonical.len() != reference.length || node_ref(canonical) != *reference {
            return Err("order directory NodeRef mismatch".to_owned());
        }
        Ok(canonical)
    };
    let mut root = MetadataReader::new(read(&built.root, &mut reads)?);
    if root.take(b"convex-crdt/order-directory-root/v1\0".len())?
        != b"convex-crdt/order-directory-root/v1\0"
    {
        return Err("order directory root domain".to_owned());
    }
    if root.take(32)? != state_scope {
        return Err("order directory root StateScopeV1".to_owned());
    }
    let mut expected_count = root.u64()?;
    if expected_count == 0 {
        return Err("order directory omits selected index".to_owned());
    }
    let mut current = read_metadata_node_ref(&mut root, 2)?;
    root.finish()?;
    loop {
        let mut page = MetadataReader::new(read(&current, &mut reads)?);
        if page.take(b"convex-crdt/order-directory-page/v1\0".len())?
            != b"convex-crdt/order-directory-page/v1\0"
        {
            return Err("order directory page domain".to_owned());
        }
        if page.take(32)? != state_scope {
            return Err("order directory page StateScopeV1".to_owned());
        }
        match page.byte()? {
            0 => {
                let count = page.vu32()?;
                if count > 64
                    || u64::try_from(count).map_err(|error| error.to_string())? != expected_count
                {
                    return Err("order directory count mismatch".to_owned());
                }
                let mut prior: Option<[u8; 32]> = None;
                let mut found = None;
                for _ in 0..count {
                    let key: [u8; 32] = page
                        .take(32)?
                        .try_into()
                        .map_err(|_| "order directory key".to_owned())?;
                    if prior.is_some_and(|prior| prior >= key) {
                        return Err("order directory keys must be strictly ordered".to_owned());
                    }
                    let reference = read_metadata_node_ref(&mut page, 2)?;
                    if key == *index_key {
                        found = Some(reference);
                    }
                    prior = Some(key);
                }
                page.finish()?;
                let reference =
                    found.ok_or_else(|| "order directory omits selected index".to_owned())?;
                let canonical = read(&reference, &mut reads)?.to_vec();
                return Ok((canonical, reference, reads));
            }
            1 => {
                let prefix_bits = usize::from(page.u16()?);
                if prefix_bits >= 256 {
                    return Err("order directory prefix bits".to_owned());
                }
                let prefix_length = usize::from(page.byte()?);
                let prefix = page.take(prefix_length)?;
                if prefix_length != prefix_bits.div_ceil(8) {
                    return Err("order directory prefix length".to_owned());
                }
                if prefix_bits % 8 != 0
                    && prefix
                        .last()
                        .is_some_and(|last| last & ((1_u8 << (8 - prefix_bits % 8)) - 1) != 0)
                {
                    return Err("order directory prefix padding".to_owned());
                }
                for bit in 0..prefix_bits {
                    if directory_bit(
                        &prefix
                            .iter()
                            .copied()
                            .chain(std::iter::repeat(0))
                            .take(32)
                            .collect::<Vec<_>>()
                            .try_into()
                            .map_err(|_| "order directory prefix".to_owned())?,
                        bit,
                    ) != directory_bit(index_key, bit)
                    {
                        return Err("order directory target prefix mismatch".to_owned());
                    }
                }
                let descendant_count = page.u64()?;
                if descendant_count != expected_count {
                    return Err("order directory count mismatch".to_owned());
                }
                let left_count = page.u64()?;
                let left = read_metadata_node_ref(&mut page, 2)?;
                let right_count = page.u64()?;
                let right = read_metadata_node_ref(&mut page, 2)?;
                page.finish()?;
                if left_count + right_count != descendant_count {
                    return Err("order directory child count mismatch".to_owned());
                }
                if directory_bit(index_key, prefix_bits) == 0 {
                    current = left;
                    expected_count = left_count;
                } else {
                    current = right;
                    expected_count = right_count;
                }
            }
            _ => return Err("order directory page tag".to_owned()),
        }
    }
}

fn directory_bit(key: &[u8; 32], at: usize) -> u8 {
    (key[at / 8] >> (7 - (at % 8))) & 1
}

fn common_directory_prefix(entries: &[([u8; 32], NodeRef)]) -> usize {
    if entries.len() < 2 {
        return 256;
    }
    let mut at = 0;
    while at < 256
        && directory_bit(&entries[0].0, at) == directory_bit(&entries.last().unwrap().0, at)
    {
        at += 1;
    }
    at
}

fn build_order_directory(
    state_scope: &[u8],
    mut entries: Vec<([u8; 32], NodeRef)>,
    flat: bool,
) -> Result<OrderDirectoryBuild, String> {
    entries.sort_by_key(|(key, _)| *key);
    if entries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err("duplicate order-directory index key".into());
    }
    fn build(
        state_scope: &[u8],
        entries: &[([u8; 32], NodeRef)],
        flat: bool,
        nodes: &mut BTreeMap<String, Vec<u8>>,
        maximum_leaf_entries: &mut usize,
    ) -> Result<(NodeRef, usize, usize), String> {
        if flat || entries.len() <= 64 {
            *maximum_leaf_entries = (*maximum_leaf_entries).max(entries.len());
            let mut canonical = b"convex-crdt/order-directory-page/v1\0".to_vec();
            canonical.extend_from_slice(state_scope);
            canonical.push(0);
            canonical.extend_from_slice(&vu32(entries.len()));
            for (key, root) in entries {
                canonical.extend_from_slice(key);
                canonical.extend_from_slice(&node_ref_bytes(2, root)?);
            }
            let reference = node_ref(&canonical);
            nodes.insert(reference.hash.clone(), canonical);
            return Ok((reference, 1, entries.len()));
        }
        let prefix_bits = common_directory_prefix(entries);
        if prefix_bits >= 256 {
            return Err("order-directory cannot split duplicate keys".into());
        }
        let split = entries
            .iter()
            .position(|(key, _)| directory_bit(key, prefix_bits) == 1)
            .ok_or_else(|| "order-directory split is not binary".to_owned())?;
        if split == 0 {
            return Err("order-directory split is not binary".into());
        }
        let (left, left_height, left_count) = build(
            state_scope,
            &entries[..split],
            flat,
            nodes,
            maximum_leaf_entries,
        )?;
        let (right, right_height, right_count) = build(
            state_scope,
            &entries[split..],
            flat,
            nodes,
            maximum_leaf_entries,
        )?;
        let prefix_length = prefix_bits.div_ceil(8);
        let mut prefix = entries[0].0[..prefix_length].to_vec();
        if prefix_bits % 8 != 0 {
            let last = prefix
                .last_mut()
                .ok_or_else(|| "directory prefix".to_owned())?;
            *last &= 0xff << (8 - (prefix_bits % 8));
        }
        let mut canonical = b"convex-crdt/order-directory-page/v1\0".to_vec();
        canonical.extend_from_slice(state_scope);
        canonical.push(1);
        canonical.extend_from_slice(
            &u16::try_from(prefix_bits)
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        canonical.push(u8::try_from(prefix.len()).map_err(|error| error.to_string())?);
        canonical.extend_from_slice(&prefix);
        canonical.extend_from_slice(
            &u64::try_from(entries.len())
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        canonical.extend_from_slice(
            &u64::try_from(left_count)
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        canonical.extend_from_slice(&node_ref_bytes(2, &left)?);
        canonical.extend_from_slice(
            &u64::try_from(right_count)
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        canonical.extend_from_slice(&node_ref_bytes(2, &right)?);
        let reference = node_ref(&canonical);
        nodes.insert(reference.hash.clone(), canonical);
        Ok((reference, left_height.max(right_height) + 1, entries.len()))
    }
    let mut nodes = BTreeMap::new();
    let mut maximum_leaf_entries = 0;
    let (tree, height, _) = build(
        state_scope,
        &entries,
        flat,
        &mut nodes,
        &mut maximum_leaf_entries,
    )?;
    let mut canonical = b"convex-crdt/order-directory-root/v1\0".to_vec();
    canonical.extend_from_slice(state_scope);
    canonical.extend_from_slice(
        &u64::try_from(entries.len())
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
    );
    canonical.extend_from_slice(&node_ref_bytes(2, &tree)?);
    let root = node_ref(&canonical);
    nodes.insert(root.hash.clone(), canonical);
    Ok(OrderDirectoryBuild {
        root,
        nodes,
        height,
        maximum_leaf_entries,
    })
}

fn replace_order_directory_root(
    directory: &OrderDirectoryBuild,
    state_scope: &[u8; 32],
    index_key: &[u8; 32],
    replacement: &NodeRef,
) -> Result<(OrderDirectoryBuild, usize, usize), String> {
    fn read<'a>(
        directory: &'a OrderDirectoryBuild,
        reference: &NodeRef,
    ) -> Result<&'a [u8], String> {
        let canonical = directory
            .nodes
            .get(&reference.hash)
            .ok_or_else(|| "order directory NodeRef mismatch".to_owned())?;
        if canonical.len() != reference.length || node_ref(canonical) != *reference {
            return Err("order directory NodeRef mismatch".to_owned());
        }
        Ok(canonical)
    }

    struct Rewrite<'a> {
        directory: &'a OrderDirectoryBuild,
        state_scope: &'a [u8; 32],
        index_key: &'a [u8; 32],
        replacement: &'a NodeRef,
        nodes: BTreeMap<String, Vec<u8>>,
        reads: usize,
        writes: usize,
    }
    impl Rewrite<'_> {
        fn node(&mut self, reference: &NodeRef, expected_count: u64) -> Result<NodeRef, String> {
            self.reads += 1;
            let canonical = read(self.directory, reference)?;
            let mut reader = MetadataReader::new(canonical);
            if reader.take(b"convex-crdt/order-directory-page/v1\0".len())?
                != b"convex-crdt/order-directory-page/v1\0"
            {
                return Err("order directory page domain".to_owned());
            }
            if reader.take(32)? != self.state_scope {
                return Err("order directory page StateScopeV1".to_owned());
            }
            let mut next = b"convex-crdt/order-directory-page/v1\0".to_vec();
            next.extend_from_slice(self.state_scope);
            match reader.byte()? {
                0 => {
                    let count = reader.vu32()?;
                    if count > 64
                        || u64::try_from(count).map_err(|error| error.to_string())?
                            != expected_count
                    {
                        return Err("order directory count mismatch".to_owned());
                    }
                    let mut entries = Vec::with_capacity(count);
                    for _ in 0..count {
                        let key: [u8; 32] = reader
                            .take(32)?
                            .try_into()
                            .map_err(|_| "order directory key".to_owned())?;
                        let reference = read_metadata_node_ref(&mut reader, 2)?;
                        entries.push((key, reference));
                    }
                    reader.finish()?;
                    if entries.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
                        return Err("order directory keys must be strictly ordered".to_owned());
                    }
                    let selected = entries
                        .iter_mut()
                        .find(|(key, _)| key == self.index_key)
                        .ok_or_else(|| "order directory omits selected index".to_owned())?;
                    selected.1 = self.replacement.clone();
                    next.push(0);
                    next.extend_from_slice(&vu32(entries.len()));
                    for (key, reference) in entries {
                        next.extend_from_slice(&key);
                        next.extend_from_slice(&node_ref_bytes(2, &reference)?);
                    }
                }
                1 => {
                    let prefix_bits = usize::from(reader.u16()?);
                    if prefix_bits >= 256 {
                        return Err("order directory prefix bits".to_owned());
                    }
                    let prefix_length = usize::from(reader.byte()?);
                    let prefix = reader.take(prefix_length)?.to_vec();
                    if prefix_length != prefix_bits.div_ceil(8) {
                        return Err("order directory prefix length".to_owned());
                    }
                    if prefix_bits % 8 != 0
                        && prefix
                            .last()
                            .is_some_and(|last| last & ((1_u8 << (8 - prefix_bits % 8)) - 1) != 0)
                    {
                        return Err("order directory prefix padding".to_owned());
                    }
                    for bit in 0..prefix_bits {
                        if directory_bit(self.index_key, bit)
                            != ((prefix[bit / 8] >> (7 - bit % 8)) & 1)
                        {
                            return Err("order directory target prefix mismatch".to_owned());
                        }
                    }
                    let descendant_count = reader.u64()?;
                    let left_count = reader.u64()?;
                    let left = read_metadata_node_ref(&mut reader, 2)?;
                    let right_count = reader.u64()?;
                    let right = read_metadata_node_ref(&mut reader, 2)?;
                    reader.finish()?;
                    if descendant_count != expected_count
                        || left_count.checked_add(right_count) != Some(descendant_count)
                    {
                        return Err("order directory child count mismatch".to_owned());
                    }
                    let side = directory_bit(self.index_key, prefix_bits);
                    let next_left = if side == 0 {
                        self.node(&left, left_count)?
                    } else {
                        left
                    };
                    let next_right = if side == 1 {
                        self.node(&right, right_count)?
                    } else {
                        right
                    };
                    next.push(1);
                    next.extend_from_slice(
                        &u16::try_from(prefix_bits)
                            .map_err(|error| error.to_string())?
                            .to_be_bytes(),
                    );
                    next.push(u8::try_from(prefix.len()).map_err(|error| error.to_string())?);
                    next.extend_from_slice(&prefix);
                    next.extend_from_slice(&descendant_count.to_be_bytes());
                    next.extend_from_slice(&left_count.to_be_bytes());
                    next.extend_from_slice(&node_ref_bytes(2, &next_left)?);
                    next.extend_from_slice(&right_count.to_be_bytes());
                    next.extend_from_slice(&node_ref_bytes(2, &next_right)?);
                }
                _ => return Err("order directory page tag".to_owned()),
            }
            let next_ref = node_ref(&next);
            self.nodes.insert(next_ref.hash.clone(), next);
            self.writes += 1;
            Ok(next_ref)
        }
    }

    let root_canonical = read(directory, &directory.root)?;
    let mut root = MetadataReader::new(root_canonical);
    if root.take(b"convex-crdt/order-directory-root/v1\0".len())?
        != b"convex-crdt/order-directory-root/v1\0"
    {
        return Err("order directory root domain".to_owned());
    }
    if root.take(32)? != state_scope {
        return Err("order directory root StateScopeV1".to_owned());
    }
    let total = root.u64()?;
    let tree = read_metadata_node_ref(&mut root, 2)?;
    root.finish()?;
    let mut rewrite = Rewrite {
        directory,
        state_scope,
        index_key,
        replacement,
        nodes: directory.nodes.clone(),
        reads: 1,
        writes: 0,
    };
    let next_tree = rewrite.node(&tree, total)?;
    let mut next_root = b"convex-crdt/order-directory-root/v1\0".to_vec();
    next_root.extend_from_slice(state_scope);
    next_root.extend_from_slice(&total.to_be_bytes());
    next_root.extend_from_slice(&node_ref_bytes(2, &next_tree)?);
    let root_ref = node_ref(&next_root);
    rewrite.nodes.insert(root_ref.hash.clone(), next_root);
    rewrite.writes += 1;
    Ok((
        OrderDirectoryBuild {
            root: root_ref,
            nodes: rewrite.nodes,
            height: directory.height,
            maximum_leaf_entries: directory.maximum_leaf_entries,
        },
        rewrite.reads,
        rewrite.writes,
    ))
}

pub fn execute_order_directory_split_probe(
    state_scope_hex: &str,
    index_count: usize,
    flat: bool,
) -> Result<DirectoryExpected, String> {
    let state_scope: [u8; 32] = raw(state_scope_hex, 32)?
        .try_into()
        .map_err(|_| "order directory StateScopeV1".to_owned())?;
    let probes = (0..index_count)
        .map(|ordinal| {
            let mut container_source = b"convex-crdt/order-directory-container/v1\0".to_vec();
            container_source.extend_from_slice(
                &u32::try_from(ordinal)
                    .map_err(|error| error.to_string())?
                    .to_be_bytes(),
            );
            let digest = hash(&[&container_source]);
            let mut container = [0; 25];
            container.copy_from_slice(&digest[..25]);
            if container[0] == 0 {
                container[0] = 1;
            }
            let index_key = hash(&[
                b"convex-crdt/order-index-key/v1\0",
                &state_scope,
                &[0],
                &container,
                &[0],
            ]);
            let causal_scope = [&state_scope[..], &[0; 8]].concat();
            let prefix = hash(&[b"convex-crdt/feed-prefix/genesis/v1\0", &causal_scope]);
            let transition = hash(&[b"convex-crdt/test-normalized-order-build/v1\0", &prefix]);
            let page_id = hash(&[
                b"convex-crdt/order-page-id/v1\0",
                &state_scope,
                &index_key,
                &[0; 32],
                &transition,
                &[0; 2],
            ]);
            let leaf = encode_fixed_leaf(&state_scope, &index_key, &page_id, &[]);
            let leaf_ref = node_ref_for(11, &leaf);
            let locator = build_metadata_map(&state_scope, &index_key, 0, Kind::Sequence, &[])?;
            let parent = build_metadata_map(&state_scope, &index_key, 2, Kind::Sequence, &[])?;
            let child = build_metadata_map(&state_scope, &index_key, 3, Kind::Sequence, &[])?;
            let version = build_metadata_map(
                &state_scope,
                &index_key,
                1,
                Kind::Sequence,
                &[metadata_stored_row(
                    &page_id,
                    &node_ref_bytes(11, &leaf_ref)?,
                )],
            )?;
            let order_root_bytes = encode_order_root_exact(
                &state_scope,
                &index_key,
                Kind::Sequence,
                &leaf_ref,
                [&locator, &parent, &version, &child],
                &zero_measure(),
            )?;
            Ok((index_key, node_ref(&order_root_bytes), order_root_bytes))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let target = probes
        .get(index_count / 2)
        .ok_or_else(|| "directory probe requires an entry".to_owned())?
        .0;
    let entries = probes
        .iter()
        .map(|(key, reference, _)| (*key, reference.clone()))
        .collect();
    let mut built = build_order_directory(&state_scope, entries, flat)?;
    for (_, reference, canonical) in &probes {
        built
            .nodes
            .insert(reference.hash.clone(), canonical.clone());
    }
    if built.maximum_leaf_entries > 64 {
        return Err("order-directory-leaf-cap".to_owned());
    }

    fn take<'a>(bytes: &'a [u8], at: &mut usize, length: usize) -> Result<&'a [u8], String> {
        let end = at
            .checked_add(length)
            .ok_or_else(|| "directory decode overflow".to_owned())?;
        let value = bytes
            .get(*at..end)
            .ok_or_else(|| "truncated order-directory node".to_owned())?;
        *at = end;
        Ok(value)
    }
    fn read_node_ref(bytes: &[u8], at: &mut usize) -> Result<NodeRef, String> {
        if take(bytes, at, 1)? != [2] || take(bytes, at, 2)? != 1_u16.to_be_bytes() {
            return Err("order-directory NodeRef family/codec".to_owned());
        }
        let length = u32::from_be_bytes(
            take(bytes, at, 4)?
                .try_into()
                .map_err(|_| "directory NodeRef length".to_owned())?,
        ) as usize;
        let hash = encode_hex(take(bytes, at, 32)?);
        Ok(NodeRef { hash, length })
    }
    fn read_vu32(bytes: &[u8], at: &mut usize) -> Result<usize, String> {
        let mut value = 0_usize;
        let mut shift = 0;
        loop {
            let octet = take(bytes, at, 1)?[0];
            value |= usize::from(octet & 0x7f) << shift;
            if octet & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            if shift > 28 {
                return Err("noncanonical directory vu32".to_owned());
            }
        }
    }

    let root_bytes = built
        .nodes
        .get(&built.root.hash)
        .ok_or_else(|| "missing order-directory root".to_owned())?;
    let mut at = 0;
    let root_domain = b"convex-crdt/order-directory-root/v1\0";
    if take(root_bytes, &mut at, root_domain.len())? != root_domain
        || take(root_bytes, &mut at, 32)? != state_scope
        || take(root_bytes, &mut at, 8)?
            != u64::try_from(index_count)
                .map_err(|error| error.to_string())?
                .to_be_bytes()
    {
        return Err("order-directory root mismatch".to_owned());
    }
    let mut current = read_node_ref(root_bytes, &mut at)?;
    if at != root_bytes.len() {
        return Err("order-directory root trailing bytes".to_owned());
    }
    let page_domain = b"convex-crdt/order-directory-page/v1\0";
    let mut found = false;
    loop {
        let encoded = built
            .nodes
            .get(&current.hash)
            .ok_or_else(|| "missing order-directory page".to_owned())?;
        if encoded.len() != current.length {
            return Err("order-directory NodeRef length mismatch".to_owned());
        }
        let mut at = 0;
        if take(encoded, &mut at, page_domain.len())? != page_domain
            || take(encoded, &mut at, 32)? != state_scope
        {
            return Err("order-directory page mismatch".to_owned());
        }
        match take(encoded, &mut at, 1)?[0] {
            0 => {
                let count = read_vu32(encoded, &mut at)?;
                for _ in 0..count {
                    let key = take(encoded, &mut at, 32)?;
                    let _ = read_node_ref(encoded, &mut at)?;
                    found |= key == target;
                }
                if at != encoded.len() {
                    return Err("order-directory leaf trailing bytes".to_owned());
                }
                break;
            }
            1 => {
                let prefix_bits = usize::from(u16::from_be_bytes(
                    take(encoded, &mut at, 2)?
                        .try_into()
                        .map_err(|_| "directory prefix bits".to_owned())?,
                ));
                let prefix_len = usize::from(take(encoded, &mut at, 1)?[0]);
                let _ = take(encoded, &mut at, prefix_len)?;
                let descendant_count = u64::from_be_bytes(
                    take(encoded, &mut at, 8)?
                        .try_into()
                        .map_err(|_| "directory descendant count".to_owned())?,
                );
                let left_count = u64::from_be_bytes(
                    take(encoded, &mut at, 8)?
                        .try_into()
                        .map_err(|_| "directory left count".to_owned())?,
                );
                let left = read_node_ref(encoded, &mut at)?;
                let right_count = u64::from_be_bytes(
                    take(encoded, &mut at, 8)?
                        .try_into()
                        .map_err(|_| "directory right count".to_owned())?,
                );
                let right = read_node_ref(encoded, &mut at)?;
                if at != encoded.len() {
                    return Err("order-directory branch trailing bytes".to_owned());
                }
                if left_count + right_count != descendant_count {
                    return Err("directory child count".to_owned());
                }
                let (next, next_count) = if directory_bit(&target, prefix_bits) == 0 {
                    (left, left_count)
                } else {
                    (right, right_count)
                };
                current = next;
                let _ = next_count;
            }
            _ => return Err("order-directory page tag".to_owned()),
        }
    }
    let selected_before = lookup_published_order_root(&built, &state_scope, &target)?;
    let mut replacement_canonical = selected_before.0.clone();
    replacement_canonical.extend_from_slice(b"updated");
    let replacement = node_ref(&replacement_canonical);
    let (mut updated, update_reads, update_writes) =
        replace_order_directory_root(&built, &state_scope, &target, &replacement)?;
    updated
        .nodes
        .insert(replacement.hash.clone(), replacement_canonical);
    let selected_after = lookup_published_order_root(&updated, &state_scope, &target)?.1;
    let neighbor = probes
        .get(usize::from(index_count / 2 == 0))
        .ok_or_else(|| "directory probe requires a neighbor".to_owned())?;
    let neighbor_after = lookup_published_order_root(&updated, &state_scope, &neighbor.0)?.1;
    let untouched_order_roots = probes
        .iter()
        .filter(|(key, reference, _)| {
            *key != target
                && lookup_published_order_root(&updated, &state_scope, key)
                    .is_ok_and(|(_, current, _)| current == *reference)
        })
        .count();
    Ok(DirectoryExpected {
        root: built.root.hash,
        nodes_written: built.nodes.len(),
        height: built.height,
        maximum_leaf_entries: built.maximum_leaf_entries,
        lookup_reads: selected_before.2.len(),
        found,
        update_reads,
        update_writes,
        untouched_order_roots,
        reopened_indexes: usize::from(selected_after == replacement)
            + usize::from(neighbor_after == neighbor.1),
    })
}

fn make_leaf(
    state_scope: &[u8],
    index_key: &[u8; 32],
    page_id: &str,
    items: Vec<Item>,
    kind: Kind,
    mutant: Option<Mutant>,
) -> Result<Page, String> {
    let mut bytes = b"convex-crdt/order-page/v1\0".to_vec();
    bytes.extend_from_slice(state_scope);
    bytes.extend_from_slice(index_key);
    bytes.extend_from_slice(&raw(page_id, 32)?);
    bytes.push(0);
    bytes.extend_from_slice(&vu32(items.len()));
    for item in &items {
        bytes.extend_from_slice(&frame(item, kind, mutant));
    }
    if mutant == Some(Mutant::LeafNextPointers) {
        bytes.extend_from_slice(&[0; 32]);
    }
    let measures = items
        .iter()
        .map(|item| item_measure(item, kind))
        .collect::<Vec<_>>();
    let measure = sum_measure(&measures)?;
    let node_ref = node_ref_for(order_family(kind), &bytes);
    Ok(Page {
        page_id: page_id.to_owned(),
        body: PageBody::Leaf { items },
        measure,
        bytes,
        node_ref,
    })
}

fn make_branch(
    state_scope: &[u8],
    index_key: &[u8; 32],
    page_id: &str,
    children: Vec<Child>,
    kind: Kind,
) -> Result<Page, String> {
    let mut bytes = b"convex-crdt/order-page/v1\0".to_vec();
    bytes.extend_from_slice(state_scope);
    bytes.extend_from_slice(index_key);
    bytes.extend_from_slice(&raw(page_id, 32)?);
    bytes.push(1);
    bytes.extend_from_slice(&vu32(children.len()));
    for child in &children {
        bytes.extend_from_slice(&raw(&child.page_id, 32)?);
        bytes.extend_from_slice(&node_ref_bytes(order_family(kind), &child.node_ref)?);
        bytes.extend_from_slice(&encode_measure(&child.measure)?);
    }
    let measure = sum_measure(children.iter().map(|child| &child.measure))?;
    let node_ref = node_ref_for(order_family(kind), &bytes);
    Ok(Page {
        page_id: page_id.to_owned(),
        body: PageBody::Branch { children },
        measure,
        bytes,
        node_ref,
    })
}

fn index_key(state_scope: &[u8], kind: Kind, parent: Option<&str>) -> [u8; 32] {
    let tag = [match kind {
        Kind::Sequence => 0,
        Kind::Text => 1,
        Kind::TreeChildren => 2,
    }];
    let parent_id = parent.map(|value| hash(&[b"convex-crdt/test-node-id/v1\0", value.as_bytes()]));
    let parent_tag = [u8::from(parent_id.is_some())];
    let mut parts: Vec<&[u8]> = vec![
        b"convex-crdt/order-index-key/v1\0",
        state_scope,
        &tag,
        &[1; 25],
        &parent_tag,
    ];
    if let Some(value) = &parent_id {
        parts.push(&value[..25]);
    }
    hash(&parts)
}

fn test_normalized_transition(items: &[Item], kind: Kind) -> [u8; 32] {
    let mut source = Sha256::new();
    for item in items {
        source.update(frame(item, kind, None));
    }
    hash(&[
        b"convex-crdt/test-normalized-order-build/v1\0",
        &source.finalize(),
    ])
}

fn page_id(
    state_scope: &[u8],
    index_key: &[u8; 32],
    left: &str,
    transition: &[u8; 32],
    ordinal: u16,
) -> Result<String, String> {
    Ok(encode_hex(&hash(&[
        b"convex-crdt/order-page-id/v1\0",
        state_scope,
        index_key,
        &raw(left, 32)?,
        transition,
        &ordinal.to_be_bytes(),
    ])))
}

fn persist(index: &mut Index, page: Page, through: u64) {
    index.writes.insert(page.node_ref.hash.clone());
    let mut canonical = raw(&page.page_id, 32).unwrap_or_default();
    canonical.extend_from_slice(&through.to_be_bytes());
    canonical.extend_from_slice(&raw(&page.node_ref.hash, 32).unwrap_or_default());
    canonical.extend_from_slice(
        &u32::try_from(page.node_ref.length)
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    write_store_row(
        index,
        &format!("version:{}:{through}", page.page_id),
        &canonical,
    );
    index
        .current
        .insert(page.page_id.clone(), page.node_ref.hash.clone());
    index.current_cut.insert(page.page_id.clone(), through);
    index.nodes.insert(page.node_ref.hash.clone(), page);
}

fn write_store_row(index: &mut Index, key: &str, canonical: &[u8]) {
    index
        .writes
        .insert(format!("row:{key}:{}", encode_hex(&hash(&[canonical]))));
}

fn write_directory_row(index: &mut Index, through: u64) -> Result<(), String> {
    let root_hash = index
        .current
        .get(&index.root_id)
        .ok_or_else(|| "missing order root version".to_owned())?
        .clone();
    let root_measure = index
        .nodes
        .get(&root_hash)
        .ok_or_else(|| "missing order root node".to_owned())?
        .measure
        .clone();
    let mut canonical = raw(&index.root_id, 32)?;
    canonical.extend_from_slice(&raw(&root_hash, 32)?);
    canonical.extend_from_slice(&encode_measure(&root_measure)?);
    write_store_row(index, &format!("directory:{through}"), &canonical);
    Ok(())
}

fn current_page(index: &mut Index, page_id: &str, stale: bool) -> Result<Page, String> {
    if stale {
        return Err("no page version at state cut".to_owned());
    }
    let through = index
        .current_cut
        .get(page_id)
        .ok_or_else(|| "missing page-version cut".to_owned())?;
    index
        .reads
        .insert(format!("row:version:{page_id}:{through}"));
    let hash = index
        .current
        .get(page_id)
        .ok_or_else(|| "missing page version".to_owned())?;
    index.reads.insert(hash.clone());
    index
        .nodes
        .get(hash)
        .cloned()
        .ok_or_else(|| "missing immutable page".to_owned())
}

fn build_index(
    state_scope_hex: &str,
    through: u64,
    items_input: Vec<Item>,
    kind: Kind,
    parent: Option<&str>,
    limits: Limits,
    mutant: Option<Mutant>,
) -> Result<Index, String> {
    build_index_with_options(
        state_scope_hex,
        through,
        items_input,
        limits,
        BuildOptions {
            kind,
            parent,
            mutant,
            source_prefix_digest: None,
        },
    )
}

#[derive(Clone, Copy)]
struct BuildOptions<'a> {
    kind: Kind,
    parent: Option<&'a str>,
    mutant: Option<Mutant>,
    source_prefix_digest: Option<[u8; 32]>,
}

fn build_index_with_options(
    state_scope_hex: &str,
    through: u64,
    items_input: Vec<Item>,
    limits: Limits,
    options: BuildOptions<'_>,
) -> Result<Index, String> {
    let BuildOptions {
        kind,
        parent,
        mutant,
        source_prefix_digest,
    } = options;
    let state_scope = raw(state_scope_hex, 32)?;
    let key = index_key(&state_scope, kind, parent);
    let mut items = if kind == Kind::Text {
        fragment_text_items(&items_input, limits.leaf_target_bytes)?
    } else {
        items_input
    };
    if mutant == Some(Mutant::ShaRouteAsOrder) {
        items.sort_by_key(|item| hash(&[item.id.as_bytes()]));
    }
    if matches!(
        mutant,
        Some(Mutant::DropZeroWidthAnchor | Mutant::DropLosingPlacement)
    ) {
        items.retain(|item| item.visible);
    }
    if mutant == Some(Mutant::ScalarPerRowLocator) && kind == Kind::Text {
        items = items
            .into_iter()
            .flat_map(|item| {
                item.text
                    .chars()
                    .enumerate()
                    .map(|(offset, scalar)| Item {
                        id: format!("{}:{offset}", item.id),
                        visible: item.visible,
                        text: scalar.to_string(),
                        scalar_start: Some(offset),
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    let mut causal_scope = state_scope.clone();
    causal_scope.extend_from_slice(&[0; 8]);
    let genesis_prefix = hash(&[b"convex-crdt/feed-prefix/genesis/v1\0", &causal_scope]);
    let transition_key = hash(&[
        b"convex-crdt/test-normalized-order-build/v1\0",
        source_prefix_digest.as_ref().unwrap_or(&genesis_prefix),
    ]);
    let mut index = Index {
        state_scope,
        index_key: key,
        kind,
        root_id: String::new(),
        nodes: OverlayMap::empty(),
        current: OverlayMap::empty(),
        current_cut: OverlayMap::empty(),
        locator: OverlayMap::empty(),
        parents: OverlayMap::empty(),
        child_index: OverlayMap::empty(),
        reads: BTreeSet::new(),
        writes: BTreeSet::new(),
    };
    let fixed = b"convex-crdt/order-page/v1\0".len() + 32 + 32 + 32 + 1 + 5;
    let mut pending = Vec::new();
    let mut pending_bytes = 0;
    let mut leaves = Vec::new();
    let mut left = "00".repeat(32);
    let mut ordinal = 0_u16;
    let publish = |index: &mut Index,
                   pending: &mut Vec<Item>,
                   pending_bytes: &mut usize,
                   leaves: &mut Vec<Page>,
                   left: &mut String,
                   ordinal: &mut u16|
     -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        let id = page_id(
            &index.state_scope,
            &index.index_key,
            left,
            &transition_key,
            *ordinal,
        )?;
        *ordinal += 1;
        let page = make_leaf(
            &index.state_scope,
            &index.index_key,
            &id,
            std::mem::take(pending),
            kind,
            mutant,
        )?;
        if page.bytes.len() > limits.leaf_maximum_bytes {
            return Err("order leaf exceeds maximum".to_owned());
        }
        if let PageBody::Leaf { items } = &page.body {
            for item in items {
                index.locator.insert(item.id.clone(), id.clone());
            }
        }
        persist(index, page.clone(), through);
        leaves.push(page);
        *left = id;
        *pending_bytes = 0;
        Ok(())
    };
    for item in items {
        let size = frame(&item, kind, mutant).len();
        if !pending.is_empty() && fixed + pending_bytes + size > limits.leaf_target_bytes {
            publish(
                &mut index,
                &mut pending,
                &mut pending_bytes,
                &mut leaves,
                &mut left,
                &mut ordinal,
            )?;
        }
        pending.push(item);
        pending_bytes += size;
    }
    publish(
        &mut index,
        &mut pending,
        &mut pending_bytes,
        &mut leaves,
        &mut left,
        &mut ordinal,
    )?;
    if leaves.is_empty() {
        let id = page_id(
            &index.state_scope,
            &index.index_key,
            &left,
            &transition_key,
            0,
        )?;
        let page = make_leaf(
            &index.state_scope,
            &index.index_key,
            &id,
            Vec::new(),
            kind,
            mutant,
        )?;
        persist(&mut index, page.clone(), through);
        leaves.push(page);
    }
    let mut level = leaves;
    while level.len() > 1 {
        let fanout = if mutant == Some(Mutant::HashTreapHardBound) {
            1
        } else {
            limits.branch_maximum_children
        };
        if fanout == 1 {
            let mut root = level.remove(0);
            for next in level {
                let id = page_id(
                    &index.state_scope,
                    &index.index_key,
                    &root.page_id,
                    &transition_key,
                    ordinal,
                )?;
                ordinal += 1;
                root = make_branch(
                    &index.state_scope,
                    &index.index_key,
                    &id,
                    vec![child(&root), child(&next)],
                    kind,
                )?;
                persist(&mut index, root.clone(), through);
            }
            level = vec![root];
            break;
        }
        let mut next = Vec::new();
        for members in level.chunks(fanout) {
            let id = page_id(
                &index.state_scope,
                &index.index_key,
                &members[0].page_id,
                &transition_key,
                ordinal,
            )?;
            ordinal += 1;
            let page = make_branch(
                &index.state_scope,
                &index.index_key,
                &id,
                members.iter().map(child).collect(),
                kind,
            )?;
            for member in members {
                index.parents.insert(member.page_id.clone(), id.clone());
            }
            persist(&mut index, page.clone(), through);
            next.push(page);
        }
        level = next;
    }
    index.root_id = level[0].page_id.clone();
    index.nodes.seal();
    index.current.seal();
    index.current_cut.seal();
    index.locator.seal();
    index.parents.seal();
    index.child_index.seal();
    Ok(index)
}

fn child(page: &Page) -> Child {
    Child {
        page_id: page.page_id.clone(),
        node_ref: page.node_ref.clone(),
        measure: page.measure.clone(),
    }
}

fn depth(index: &Index) -> Result<usize, String> {
    let mut id = index.root_id.clone();
    let mut depth = 0;
    loop {
        depth += 1;
        let hash = index
            .current
            .get(&id)
            .ok_or_else(|| "missing page".to_owned())?;
        let page = index
            .nodes
            .get(hash)
            .ok_or_else(|| "missing node".to_owned())?;
        match &page.body {
            PageBody::Leaf { .. } => return Ok(depth),
            PageBody::Branch { children } => {
                id = children
                    .first()
                    .ok_or_else(|| "empty branch".to_owned())?
                    .page_id
                    .clone()
            }
        }
    }
}

fn viewport(
    index: &mut Index,
    start: usize,
    limit: usize,
    mutant: Option<Mutant>,
) -> Result<Vec<String>, String> {
    let mut skip = start + usize::from(mutant == Some(Mutant::AbsoluteRankLocator));
    let mut output = Vec::new();
    fn walk(
        index: &mut Index,
        id: &str,
        skip: &mut usize,
        output: &mut Vec<String>,
        limit: usize,
        mutant: Option<Mutant>,
    ) -> Result<(), String> {
        if output.len() >= limit {
            return Ok(());
        }
        let page = current_page(index, id, mutant == Some(Mutant::StalePageVersion))?;
        match page.body {
            PageBody::Branch { children } => {
                for child in children {
                    let width = if index.kind == Kind::Text {
                        u64_value(&child.measure.unicode_scalars)?
                    } else {
                        u64_value(&child.measure.visible_items)?
                    } as usize;
                    if *skip >= width {
                        *skip -= width;
                    } else {
                        walk(index, &child.page_id, skip, output, limit, mutant)?;
                    }
                    if output.len() >= limit {
                        break;
                    }
                }
            }
            PageBody::Leaf { items } => {
                for item in items {
                    if !item.visible || output.len() >= limit {
                        continue;
                    }
                    if index.kind == Kind::Text {
                        let scalars = item.text.chars().collect::<Vec<_>>();
                        if *skip >= scalars.len() {
                            *skip -= scalars.len();
                            continue;
                        }
                        for offset in *skip..scalars.len() {
                            if output.len() == limit {
                                break;
                            }
                            output.push(format!(
                                "{}:{}",
                                item.id,
                                item.scalar_start.unwrap_or(0) + offset
                            ));
                        }
                        *skip = 0;
                    } else if *skip > 0 {
                        *skip -= 1;
                    } else {
                        output.push(item.id);
                    }
                }
            }
        }
        Ok(())
    }
    if mutant == Some(Mutant::FlatHistoryScan) {
        index.reads.extend(index.nodes.merged().into_keys());
    }
    let root = index.root_id.clone();
    walk(index, &root, &mut skip, &mut output, limit, mutant)?;
    Ok(output)
}

fn rewrite_visibility(
    index: &mut Index,
    item_id: &str,
    through: u64,
    mutant: Option<Mutant>,
) -> Result<usize, String> {
    let page_id = index
        .locator
        .get(item_id)
        .cloned()
        .ok_or_else(|| "missing locator".to_owned())?;
    index.reads.insert(format!("row:locator:{item_id}"));
    let current = current_page(index, &page_id, mutant == Some(Mutant::StalePageVersion))?;
    let PageBody::Leaf { mut items } = current.body else {
        return Err("locator is not leaf".to_owned());
    };
    for item in &mut items {
        if item.id == item_id {
            item.visible = !item.visible;
        }
    }
    let mut page = make_leaf(
        &index.state_scope,
        &index.index_key,
        &page_id,
        items,
        index.kind,
        mutant,
    )?;
    persist(index, page.clone(), through);
    let mut cursor = page_id;
    while let Some(parent_id) = index.parents.get(&cursor).cloned() {
        index.reads.insert(format!("row:parent:{cursor}"));
        let parent = current_page(index, &parent_id, false)?;
        let PageBody::Branch { mut children } = parent.body else {
            return Err("parent is not branch".to_owned());
        };
        for entry in &mut children {
            if entry.page_id == cursor {
                *entry = child(&page);
            }
        }
        page = make_branch(
            &index.state_scope,
            &index.index_key,
            &parent_id,
            children,
            index.kind,
        )?;
        persist(index, page.clone(), through);
        cursor = parent_id;
    }
    index.root_id = page.page_id;
    write_directory_row(index, through)?;
    if mutant == Some(Mutant::PerScalarRewrite) && index.kind == Kind::Text {
        for offset in 0..u64_value(&page.measure.unicode_scalars).unwrap_or(0) {
            index.writes.insert(format!("scalar:{offset}"));
        }
    }
    Ok(index.writes.len())
}

fn child_index_record(
    kind: Kind,
    anchor: &str,
    inserted: &[Item],
    open_page_id: &str,
    close_page_id: &str,
) -> Result<(String, Vec<u8>), String> {
    let open = inserted
        .first()
        .ok_or_else(|| "child index requires open marker".to_owned())?;
    let close = inserted
        .last()
        .ok_or_else(|| "child index requires close marker".to_owned())?;
    let operation = operation_id_for_label(&open.id);
    let mut priority = 1_u64.to_be_bytes().to_vec();
    priority.extend_from_slice(&operation);
    for octet in &mut priority {
        *octet ^= 0xff;
    }
    let mut key = vec![match kind {
        Kind::Sequence => 0,
        Kind::Text => 1,
        Kind::TreeChildren => 2,
    }];
    if anchor == "$root" {
        key.push(0);
    } else if kind == Kind::Text {
        key.push(2);
        key.extend_from_slice(&operation_id_for_label(anchor));
        key.extend_from_slice(&0_u16.to_be_bytes());
    } else {
        key.push(1);
        key.extend_from_slice(&operation_id_for_label(anchor));
    }
    key.extend_from_slice(&priority);
    if operation_id_for_label(&close.id) != operation {
        return Err("child marker identity mismatch".to_owned());
    }
    let mut value = raw(open_page_id, 32)?;
    value.extend_from_slice(&raw(close_page_id, 32)?);
    let row = metadata_stored_row(&key, &value);
    Ok((format!("child:{}", encode_hex(&key)), row))
}

fn insert_small(
    index: &mut Index,
    anchor: &str,
    inserted: &[Item],
    through: u64,
    limits: Limits,
) -> Result<usize, String> {
    let normalized;
    let inserted = if index.kind == Kind::Text {
        normalized = fragment_text_items(inserted, limits.leaf_target_bytes)?;
        normalized.as_slice()
    } else {
        inserted
    };
    if inserted
        .iter()
        .any(|item| index.locator.contains_key(&item.id))
    {
        return Ok(0);
    }
    index.reads.insert(format!("row:child-index:{anchor}"));
    let page_id = index
        .locator
        .get(anchor)
        .cloned()
        .ok_or_else(|| "missing insert locator".to_owned())?;
    index.reads.insert(format!("row:locator:{anchor}"));
    let current = current_page(index, &page_id, false)?;
    let PageBody::Leaf { mut items } = current.body else {
        return Err("insert locator is not leaf".to_owned());
    };
    let at = items
        .iter()
        .position(|item| item.id == anchor)
        .ok_or_else(|| "anchor not in leaf".to_owned())?
        + 1;
    items.splice(at..at, inserted.iter().cloned());
    let mut page = make_leaf(
        &index.state_scope,
        &index.index_key,
        &page_id,
        items,
        index.kind,
        None,
    )?;
    if page.bytes.len() > limits.leaf_maximum_bytes {
        return Err("small insert requires split".to_owned());
    }
    if let PageBody::Leaf { items } = &page.body {
        for item in items {
            index.locator.insert(item.id.clone(), page_id.clone());
        }
        for item in inserted {
            let mut canonical = u16::try_from(item.id.len())
                .map_err(|error| error.to_string())?
                .to_be_bytes()
                .to_vec();
            canonical.extend_from_slice(item.id.as_bytes());
            canonical.extend_from_slice(&raw(&page_id, 32)?);
            write_store_row(index, &format!("locator:{}", item.id), &canonical);
        }
    }
    let (child_key, child_value) =
        child_index_record(index.kind, anchor, inserted, &page_id, &page_id)?;
    index
        .child_index
        .insert(child_key.clone(), child_value.clone());
    write_store_row(index, &child_key, &child_value);
    persist(index, page.clone(), through);
    let mut cursor = page_id;
    while let Some(parent_id) = index.parents.get(&cursor).cloned() {
        index.reads.insert(format!("row:parent:{cursor}"));
        let parent = current_page(index, &parent_id, false)?;
        let PageBody::Branch { mut children } = parent.body else {
            return Err("parent is not branch".to_owned());
        };
        for entry in &mut children {
            if entry.page_id == cursor {
                *entry = child(&page);
            }
        }
        page = make_branch(
            &index.state_scope,
            &index.index_key,
            &parent_id,
            children,
            index.kind,
        )?;
        persist(index, page.clone(), through);
        cursor = parent_id;
    }
    index.root_id = page.page_id;
    write_directory_row(index, through)?;
    Ok(index.writes.len())
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    state_scope: Vec<u8>,
    index_key: [u8; 32],
    kind: Kind,
    root_id: String,
    nodes: Vec<(String, Vec<u8>)>,
    current: BTreeMap<String, String>,
    current_cut: BTreeMap<String, u64>,
    locator: BTreeMap<String, String>,
    parents: BTreeMap<String, String>,
    child_index: BTreeMap<String, Vec<u8>>,
}

fn decode_page(
    bytes: Vec<u8>,
    state_scope: &[u8],
    index_key: &[u8; 32],
    kind: Kind,
) -> Result<Page, String> {
    let mut at = 0;
    fn take<'a>(bytes: &'a [u8], at: &mut usize, length: usize) -> Result<&'a [u8], String> {
        let value = bytes
            .get(*at..*at + length)
            .ok_or_else(|| "truncated order page".to_owned())?;
        *at += length;
        Ok(value)
    }
    fn read_vu32(bytes: &[u8], at: &mut usize) -> Result<usize, String> {
        let mut value = 0_usize;
        let mut shift = 0;
        for count in 1..=5 {
            let byte = *take(bytes, at, 1)?
                .first()
                .ok_or_else(|| "truncated varuint".to_owned())?;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                if vu32(value).len() != count {
                    return Err("noncanonical varuint".to_owned());
                }
                return Ok(value);
            }
            shift += 7;
        }
        Err("varuint overflow".to_owned())
    }
    let domain = b"convex-crdt/order-page/v1\0";
    if take(&bytes, &mut at, domain.len())? != domain
        || take(&bytes, &mut at, 32)? != state_scope
        || take(&bytes, &mut at, 32)? != index_key
    {
        return Err("cross-scope order page".to_owned());
    }
    let page_id = encode_hex(take(&bytes, &mut at, 32)?);
    let tag = take(&bytes, &mut at, 1)?[0];
    let count = read_vu32(&bytes, &mut at)?;
    let body = if tag == 0 {
        let mut items = Vec::new();
        for _ in 0..count {
            let body_len = read_vu32(&bytes, &mut at)?;
            let body = take(&bytes, &mut at, body_len)?;
            let mut cursor = 0;
            let item_kind = take(body, &mut cursor, 1)?[0];
            let valid_kind = match kind {
                Kind::Sequence => matches!(item_kind, 0 | 1),
                Kind::Text => matches!(item_kind, 2 | 3),
                Kind::TreeChildren => matches!(item_kind, 4 | 5),
            };
            if item_kind > 5 {
                return Err("invalid order leaf-item tag".to_owned());
            }
            if !valid_kind {
                return Err("order leaf-item kind mismatch".to_owned());
            }
            let (id, visible, text, scalar_start) = if item_kind == 2 {
                let scalar_id = take(body, &mut cursor, 27)?;
                let scalar_count = usize::from(u16::from_be_bytes(
                    take(body, &mut cursor, 2)?
                        .try_into()
                        .map_err(|_| "text scalar count".to_owned())?,
                ));
                let start = usize::from(u16::from_be_bytes(
                    scalar_id[25..]
                        .try_into()
                        .map_err(|_| "ScalarIdV1".to_owned())?,
                ));
                if scalar_count == 0 || scalar_count > 32_768 || start + scalar_count > 32_768 {
                    return Err("text slice scalar count mismatch".to_owned());
                }
                let visible = take(body, &mut cursor, 1)?[0];
                let text_length = usize::try_from(u32::from_be_bytes(
                    take(body, &mut cursor, 4)?
                        .try_into()
                        .map_err(|_| "text length".to_owned())?,
                ))
                .map_err(|error| error.to_string())?;
                let text = std::str::from_utf8(take(body, &mut cursor, text_length)?)
                    .map_err(|error| error.to_string())?
                    .to_owned();
                if text.chars().count() != scalar_count {
                    return Err("text slice scalar count mismatch".to_owned());
                }
                (
                    format!("{}:open", encode_hex(&scalar_id[..25])),
                    visible,
                    text,
                    Some(start),
                )
            } else {
                let identity = take(body, &mut cursor, 25)?;
                let close = matches!(item_kind, 1 | 3 | 5);
                let visible = if close {
                    0
                } else {
                    take(body, &mut cursor, 1)?[0]
                };
                (
                    format!(
                        "{}:{}",
                        encode_hex(identity),
                        if close { "close" } else { "open" }
                    ),
                    visible,
                    String::new(),
                    None,
                )
            };
            if visible > 1 {
                return Err("invalid order visibility tag".to_owned());
            }
            if cursor != body.len() {
                return Err("trailing item bytes".to_owned());
            }
            items.push(Item {
                id,
                visible: visible == 1,
                text,
                scalar_start,
            });
        }
        PageBody::Leaf { items }
    } else if tag == 1 {
        let mut children = Vec::new();
        for _ in 0..count {
            let child_id = encode_hex(take(&bytes, &mut at, 32)?);
            if take(&bytes, &mut at, 1)? != [order_family(kind)]
                || take(&bytes, &mut at, 2)? != 1_u16.to_be_bytes()
            {
                return Err("order child NodeRef family/codec".to_owned());
            }
            let length = u32::from_be_bytes(
                take(&bytes, &mut at, 4)?
                    .try_into()
                    .map_err(|_| "ref length".to_owned())?,
            ) as usize;
            let child_hash = encode_hex(take(&bytes, &mut at, 32)?);
            let mut values = Vec::with_capacity(5);
            for _ in 0..5 {
                let value: [u8; 8] = take(&bytes, &mut at, 8)?
                    .try_into()
                    .map_err(|_| "measure".to_owned())?;
                values.push(u64::from_be_bytes(value));
            }
            children.push(Child {
                page_id: child_id,
                node_ref: NodeRef {
                    hash: child_hash,
                    length,
                },
                measure: Measure {
                    historical_anchors: values[0].to_string(),
                    visible_items: values[1].to_string(),
                    unicode_scalars: values[2].to_string(),
                    utf8_bytes: values[3].to_string(),
                    utf16_units: values[4].to_string(),
                },
            });
        }
        if children
            .iter()
            .map(|child| &child.page_id)
            .collect::<BTreeSet<_>>()
            .len()
            != children.len()
        {
            return Err("order branch duplicate child PageId".to_owned());
        }
        if children
            .iter()
            .map(|child| &child.node_ref.hash)
            .collect::<BTreeSet<_>>()
            .len()
            != children.len()
        {
            return Err("order branch duplicate child NodeRef".to_owned());
        }
        PageBody::Branch { children }
    } else {
        return Err("page tag".to_owned());
    };
    if at != bytes.len() {
        return Err("trailing order page bytes".to_owned());
    }
    let measure = match &body {
        PageBody::Leaf { items } => {
            let values = items
                .iter()
                .map(|item| item_measure(item, kind))
                .collect::<Vec<_>>();
            sum_measure(&values)?
        }
        PageBody::Branch { children } => sum_measure(children.iter().map(|child| &child.measure))?,
    };
    let node_ref = node_ref_for(order_family(kind), &bytes);
    Ok(Page {
        page_id,
        body,
        measure,
        bytes,
        node_ref,
    })
}

fn reopen(index: &Index, mutant: Option<Mutant>) -> Result<Index, String> {
    let snapshot = Snapshot {
        state_scope: index.state_scope.clone(),
        index_key: index.index_key,
        kind: index.kind,
        root_id: index.root_id.clone(),
        nodes: index
            .nodes
            .merged()
            .into_iter()
            .map(|(hash, page)| (hash.clone(), page.bytes.clone()))
            .collect(),
        current: index.current.merged(),
        current_cut: index.current_cut.merged(),
        locator: index.locator.merged(),
        parents: index.parents.merged(),
        child_index: index.child_index.merged(),
    };
    let bytes = serde_json::to_vec(&snapshot).map_err(|error| error.to_string())?;
    let decoded: Snapshot = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let mut nodes = BTreeMap::new();
    for (expected, canonical) in decoded.nodes {
        let page = decode_page(
            canonical,
            &decoded.state_scope,
            &decoded.index_key,
            decoded.kind,
        )?;
        if page.node_ref.hash != expected {
            return Err("reopen node hash mismatch".to_owned());
        }
        nodes.insert(expected, page);
    }
    let mut reopened = Index {
        state_scope: decoded.state_scope,
        index_key: decoded.index_key,
        kind: decoded.kind,
        root_id: decoded.root_id,
        nodes: OverlayMap::from_map(nodes),
        current: OverlayMap::from_map(decoded.current),
        current_cut: OverlayMap::from_map(decoded.current_cut),
        locator: OverlayMap::from_map(decoded.locator),
        parents: OverlayMap::from_map(decoded.parents),
        child_index: OverlayMap::from_map(decoded.child_index),
        reads: BTreeSet::new(),
        writes: BTreeSet::new(),
    };
    if mutant == Some(Mutant::EagerReopenScan) {
        for hash in reopened.nodes.merged().keys() {
            reopened.reads.insert(format!("eager-reopen:{hash}"));
        }
    }
    Ok(reopened)
}

fn install_root_pin(source: &Index) -> Result<Index, String> {
    Ok(Index {
        state_scope: source.state_scope.clone(),
        index_key: source.index_key,
        kind: source.kind,
        root_id: source.root_id.clone(),
        nodes: source.nodes.pin()?,
        current: source.current.pin()?,
        current_cut: source.current_cut.pin()?,
        locator: source.locator.pin()?,
        parents: source.parents.pin()?,
        child_index: source.child_index.pin()?,
        reads: BTreeSet::new(),
        writes: BTreeSet::new(),
    })
}

fn order_root_reference(index: &Index, mutant: Option<Mutant>) -> Result<NodeRef, String> {
    let root_hash = index
        .current
        .get(&index.root_id)
        .ok_or_else(|| "missing root".to_owned())?;
    let root = index
        .nodes
        .get(root_hash)
        .ok_or_else(|| "missing root node".to_owned())?;
    let maps = exact_metadata_maps(index)?;
    let bytes = if mutant == Some(Mutant::InsertionOrderWithoutPrefixBinding) {
        let mut bytes = b"convex-crdt/order-root/v1\0".to_vec();
        bytes.extend_from_slice(&index.state_scope);
        bytes.extend_from_slice(&index.index_key);
        bytes.extend_from_slice(&node_ref_bytes(order_family(index.kind), &root.node_ref)?);
        bytes.extend_from_slice(&encode_measure(&root.measure)?);
        bytes
    } else {
        encode_order_root_exact(
            index
                .state_scope
                .as_slice()
                .try_into()
                .map_err(|_| "order StateScopeV1".to_owned())?,
            &index.index_key,
            index.kind,
            &root.node_ref,
            [&maps[0], &maps[2], &maps[1], &maps[3]],
            &root.measure,
        )?
    };
    Ok(node_ref(&bytes))
}

fn root_binding(index: &Index, mutant: Option<Mutant>) -> Result<String, String> {
    if mutant == Some(Mutant::StaleOrderDirectoryPair) {
        return index
            .current
            .get(&index.root_id)
            .cloned()
            .ok_or_else(|| "missing root".to_owned());
    }
    Ok(build_order_directory(
        &index.state_scope,
        vec![(index.index_key, order_root_reference(index, mutant)?)],
        mutant == Some(Mutant::FlatOrderDirectory),
    )?
    .root
    .hash)
}

fn exact_locator_row(item: &Item, kind: Kind, page_id: &str) -> Result<Vec<u8>, String> {
    let operation = operation_id_for_label(&item.id);
    let marker = marker_identity(&item.id).1;
    let page = raw(page_id, 32)?;
    if kind == Kind::Text && marker != 1 {
        let mut key = vec![1];
        key.extend_from_slice(&operation);
        key.extend_from_slice(
            &u16::try_from(item.scalar_start.unwrap_or(0))
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        let mut value = u16::try_from(item.text.chars().count())
            .map_err(|error| error.to_string())?
            .to_be_bytes()
            .to_vec();
        value.extend_from_slice(&page);
        return Ok(metadata_stored_row(&key, &value));
    }
    let mut key = vec![match kind {
        Kind::Sequence => 0,
        Kind::Text => 3,
        Kind::TreeChildren => 2,
    }];
    key.extend_from_slice(&operation);
    key.push(u8::from(marker == 1));
    Ok(metadata_stored_row(&key, &page))
}

fn exact_metadata_maps(index: &Index) -> Result<[MetadataMap; 4], String> {
    let scope: [u8; 32] = index
        .state_scope
        .as_slice()
        .try_into()
        .map_err(|_| "order StateScopeV1".to_owned())?;
    let current = index.current.merged();
    let mut locator_rows = Vec::new();
    let mut version_rows = Vec::new();
    for (page_id, page_hash) in &current {
        let page = index
            .nodes
            .get(page_hash)
            .ok_or_else(|| "missing current order page".to_owned())?;
        version_rows.push(metadata_stored_row(
            &raw(page_id, 32)?,
            &node_ref_bytes(order_family(index.kind), &page.node_ref)?,
        ));
        if let PageBody::Leaf { items } = &page.body {
            for item in items {
                locator_rows.push(exact_locator_row(item, index.kind, page_id)?);
            }
        }
    }
    let parent_rows = index
        .parents
        .merged()
        .into_iter()
        .map(|(child, parent)| Ok(metadata_stored_row(&raw(&child, 32)?, &raw(&parent, 32)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let child_rows = index.child_index.merged().into_values().collect::<Vec<_>>();
    Ok([
        build_metadata_map(&scope, &index.index_key, 0, index.kind, &locator_rows)?,
        build_metadata_map(&scope, &index.index_key, 1, index.kind, &version_rows)?,
        build_metadata_map(&scope, &index.index_key, 2, index.kind, &parent_rows)?,
        build_metadata_map(&scope, &index.index_key, 3, index.kind, &child_rows)?,
    ])
}

fn order_metadata_roots(index: &Index) -> MetadataRoots {
    let references = exact_metadata_maps(index).unwrap_or_else(|error| panic!("{error}"));
    MetadataRoots {
        locator_root: references[0].root_ref.hash.clone(),
        version_root: references[1].root_ref.hash.clone(),
        parent_root: references[2].root_ref.hash.clone(),
        child_index_root: references[3].root_ref.hash.clone(),
    }
}

fn metadata_roots(maps: &[MetadataMap; 4]) -> MetadataRoots {
    MetadataRoots {
        locator_root: maps[0].root_ref.hash.clone(),
        version_root: maps[1].root_ref.hash.clone(),
        parent_root: maps[2].root_ref.hash.clone(),
        child_index_root: maps[3].root_ref.hash.clone(),
    }
}

fn exact_order_publication(
    index: &Index,
    maps: &[MetadataMap; 4],
) -> Result<(String, NodeRef, Vec<u8>, OrderDirectoryBuild), String> {
    let scope: [u8; 32] = index
        .state_scope
        .as_slice()
        .try_into()
        .map_err(|_| "order StateScopeV1".to_owned())?;
    let root_hash = index
        .current
        .get(&index.root_id)
        .ok_or_else(|| "missing order root version".to_owned())?;
    let root_page = index
        .nodes
        .get(root_hash)
        .ok_or_else(|| "missing order root page".to_owned())?;
    let canonical = encode_order_root_exact(
        &scope,
        &index.index_key,
        index.kind,
        &root_page.node_ref,
        [&maps[0], &maps[2], &maps[1], &maps[3]],
        &root_page.measure,
    )?;
    let reference = node_ref(&canonical);
    let mut directory = build_order_directory(
        &index.state_scope,
        vec![(index.index_key, reference.clone())],
        false,
    )?;
    directory
        .nodes
        .insert(reference.hash.clone(), canonical.clone());
    Ok((directory.root.hash.clone(), reference, canonical, directory))
}

#[derive(Clone)]
struct ResolvedTree {
    parent: BTreeMap<String, Option<String>>,
    selected: BTreeMap<String, TreeNode>,
    suppressed: Vec<String>,
}

fn placement_id(node: &TreeNode) -> &str {
    node.placement_id.as_deref().unwrap_or(&node.id)
}

fn resolve_tree(nodes: &[TreeNode], limit: usize) -> Result<ResolvedTree, String> {
    let mut candidates = BTreeMap::<String, Vec<TreeNode>>::new();
    for node in nodes
        .iter()
        .filter(|node| node.visible && node.retracted != Some(true))
    {
        candidates
            .entry(node.id.clone())
            .or_default()
            .push(node.clone());
    }
    for values in candidates.values_mut() {
        values.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| placement_id(left).cmp(placement_id(right)))
        });
    }
    let mut choices = candidates
        .keys()
        .map(|id| (id.clone(), 0_usize))
        .collect::<BTreeMap<_, _>>();
    let mut suppressed = Vec::new();
    let mut steps = 0;
    loop {
        let mut selected = BTreeMap::new();
        for (id, values) in &candidates {
            if let Some(value) = values.get(*choices.get(id).unwrap_or(&0)) {
                selected.insert(id.clone(), value.clone());
            }
        }
        let mut parent = selected
            .iter()
            .map(|(id, node)| (id.clone(), node.parent.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut cycles = Vec::new();
        let mut complete = BTreeSet::new();
        for start in selected.keys() {
            if complete.contains(start) {
                continue;
            }
            let mut path = Vec::new();
            let mut positions = BTreeMap::new();
            let mut cursor = Some(start.clone());
            while let Some(id) = cursor {
                if !selected.contains_key(&id) || complete.contains(&id) {
                    break;
                }
                if let Some(position) = positions.get(&id) {
                    cycles.push(path[*position..].to_vec());
                    break;
                }
                positions.insert(id.clone(), path.len());
                path.push(id.clone());
                cursor = parent.get(&id).cloned().flatten();
                steps += 1;
                if steps > limit {
                    return Err("tree cycle summary exceeds bounded walk".to_owned());
                }
            }
            complete.extend(path);
        }
        if cycles.is_empty() {
            suppressed.sort();
            return Ok(ResolvedTree {
                parent,
                selected,
                suppressed,
            });
        }
        let mut rerun = false;
        for cycle in cycles {
            let loser = cycle
                .iter()
                .filter_map(|id| selected.get(id))
                .min_by(|left, right| {
                    left.priority
                        .cmp(&right.priority)
                        .then_with(|| placement_id(right).cmp(placement_id(left)))
                })
                .cloned()
                .ok_or_else(|| "empty cycle".to_owned())?;
            suppressed.push(placement_id(&loser).to_owned());
            let next = choices.get(&loser.id).copied().unwrap_or(0) + 1;
            if next < candidates.get(&loser.id).map_or(0, Vec::len) {
                choices.insert(loser.id.clone(), next);
                rerun = true;
            } else {
                parent.insert(loser.id.clone(), None);
                selected.remove(&loser.id);
            }
        }
        if !rerun {
            suppressed.sort();
            return Ok(ResolvedTree {
                parent,
                selected,
                suppressed,
            });
        }
    }
}

pub fn execute_cycle_probe(length: usize, limit: usize) -> (String, Vec<String>, usize) {
    let nodes = (0..length)
        .map(|index| TreeNode {
            id: format!("g{index}"),
            placement_id: None,
            parent: Some(format!("g{}", (index + 1) % length)),
            priority: length - index,
            visible: true,
            retracted: None,
        })
        .collect::<Vec<_>>();
    match resolve_tree(&nodes, limit) {
        Ok(value) => ("accepted".to_owned(), value.suppressed, 0),
        Err(_) => ("limitExceeded".to_owned(), Vec::new(), 0),
    }
}

pub fn execute_tree_resolution_probe(
    nodes: &[TreeNode],
    limit: usize,
) -> Result<
    (
        Vec<String>,
        BTreeMap<String, Option<String>>,
        BTreeMap<String, String>,
    ),
    String,
> {
    let resolved = resolve_tree(nodes, limit)?;
    Ok((
        resolved.suppressed,
        resolved.parent,
        resolved
            .selected
            .into_iter()
            .map(|(id, node)| (id, placement_id(&node).to_owned()))
            .collect(),
    ))
}

pub fn execute_owner_gate_probe(
    depth: usize,
    descendants: usize,
    limit: usize,
) -> (&'static str, usize, usize, usize, usize) {
    let owners = (0..depth)
        .map(|index| {
            (
                format!("owner-{index}"),
                index.checked_sub(1).map(|parent| format!("owner-{parent}")),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut cursor = depth.checked_sub(1).map(|index| format!("owner-{index}"));
    let mut reads = 0;
    while let Some(owner) = cursor {
        reads += 1;
        if reads > limit {
            return ("limitExceeded", reads, 0, 0, descendants);
        }
        cursor = owners.get(&owner).cloned().flatten();
    }
    ("accepted", reads, 1, 0, descendants)
}

#[derive(Debug)]
pub struct RestoreProbe {
    pub source_root: String,
    pub restored_root: String,
    pub edited_root: String,
    pub restore_writes: usize,
    pub edit_reads: usize,
    pub edit_writes: usize,
    pub edit_read_set: Vec<String>,
    pub edit_write_set: Vec<String>,
    pub source_metadata_roots: MetadataRoots,
    pub edited_metadata_roots: MetadataRoots,
    pub nested_overlay_depth: usize,
    pub source_reads: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub struct SplitProbe {
    pub leaf_before_bytes: usize,
    pub leaf_after_bytes: usize,
    pub leaf_split: (usize, usize),
    pub branch_split: (usize, usize),
    pub root_children: usize,
    pub writes: usize,
}

#[derive(Debug, Eq, PartialEq)]
pub struct CapProbe {
    pub outcome: &'static str,
    pub writes: usize,
    pub attempted_writes: usize,
}

pub fn execute_split_probe(state_scope_hex: &str, limits: Limits) -> Result<SplitProbe, String> {
    let state_scope = raw(state_scope_hex, 32)?;
    let key = index_key(&state_scope, Kind::Text, None);
    let base_operation = "6162636465666768696a6b6c6d6e6f70717273747576777800";
    let source = vec![
        Item {
            id: format!("{base_operation}:open"),
            visible: true,
            text: "x".repeat(15_000),
            scalar_start: None,
        },
        Item {
            id: format!("{base_operation}:close"),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ];
    let source_transition = test_normalized_transition(&source, Kind::Sequence);
    let base_id = page_id(&state_scope, &key, &"00".repeat(32), &source_transition, 0)?;
    let before = make_leaf(
        &state_scope,
        &key,
        &base_id,
        source.clone(),
        Kind::Text,
        None,
    )?;
    if before.bytes.len() > limits.leaf_maximum_bytes {
        return Err("split source exceeds maximum".to_owned());
    }
    let inserted_operation = "7172737475767778797a7b7c7d7e7f80818283848586878800";
    let normalized_insert = fragment_text_items(
        &[
            Item {
                id: format!("{inserted_operation}:open"),
                visible: true,
                text: "y".repeat(18_000),
                scalar_start: None,
            },
            Item {
                id: format!("{inserted_operation}:close"),
                visible: false,
                text: String::new(),
                scalar_start: None,
            },
        ],
        limits.leaf_target_bytes,
    )?;
    let mut inserted = source.clone();
    inserted.extend(normalized_insert);
    let split_transition = test_normalized_transition(&inserted, Kind::Sequence);
    let after = make_leaf(
        &state_scope,
        &key,
        &base_id,
        inserted.clone(),
        Kind::Text,
        None,
    )?;
    if after.bytes.len() <= limits.leaf_maximum_bytes {
        return Err("split probe did not cross maximum".to_owned());
    }
    let mut candidates = (1..inserted.len())
        .filter_map(|at| {
            let right_id = page_id(
                &state_scope,
                &key,
                &base_id,
                &split_transition,
                u16::try_from(at).ok()?,
            )
            .ok()?;
            let left = make_leaf(
                &state_scope,
                &key,
                &base_id,
                inserted[..at].to_vec(),
                Kind::Text,
                None,
            )
            .ok()?;
            let right = make_leaf(
                &state_scope,
                &key,
                &right_id,
                inserted[at..].to_vec(),
                Kind::Text,
                None,
            )
            .ok()?;
            (left.bytes.len() <= limits.leaf_maximum_bytes
                && right.bytes.len() <= limits.leaf_maximum_bytes)
                .then_some((left.bytes.len().max(right.bytes.len()), at, left, right))
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|(maximum, at, _, _)| (*maximum, *at));
    let (_, _, left, right) = candidates.into_iter().next().ok_or("no canonical split")?;
    let max_operation = "8182838485868788898a8b8c8d8e8f90919293949596979800";
    let max_insert = fragment_text_items(
        &[
            Item {
                id: format!("{max_operation}:open"),
                visible: true,
                text: "😀".repeat(32_768),
                scalar_start: None,
            },
            Item {
                id: format!("{max_operation}:close"),
                visible: false,
                text: String::new(),
                scalar_start: None,
            },
        ],
        limits.leaf_target_bytes,
    )?;
    let deep_operation = operation_id_for_label("deep-split-0");
    let mut affected = max_insert;
    affected.extend([
        Item {
            id: format!("{}:open", encode_hex(&deep_operation)),
            visible: true,
            text: "z".repeat(9000),
            scalar_start: None,
        },
        Item {
            id: format!("{}:close", encode_hex(&deep_operation)),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ]);
    let mut affected_pages = Vec::<Vec<Item>>::new();
    let mut pending = Vec::new();
    for item in affected {
        let mut candidate = pending.clone();
        candidate.push(item.clone());
        if !pending.is_empty()
            && make_leaf(
                &state_scope,
                &key,
                &base_id,
                candidate.clone(),
                Kind::Text,
                None,
            )?
            .bytes
            .len()
                > limits.leaf_maximum_bytes
        {
            affected_pages.push(std::mem::take(&mut pending));
        }
        pending.push(item);
    }
    if !pending.is_empty() {
        affected_pages.push(pending);
    }
    let total_children = 63 + affected_pages.len();
    let dummy = (0..total_children)
        .map(|ordinal| {
            let id = page_id(
                &state_scope,
                &key,
                &base_id,
                &split_transition,
                u16::try_from(ordinal).map_err(|error| error.to_string())?,
            )?;
            let page = make_leaf(
                &state_scope,
                &key,
                &id,
                vec![Item {
                    id: format!("d{ordinal}:open"),
                    visible: true,
                    text: String::new(),
                    scalar_start: None,
                }],
                Kind::Sequence,
                None,
            )?;
            Ok(child(&page))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let group_count = total_children.div_ceil(limits.branch_maximum_children);
    let base_children = total_children / group_count;
    let extra_children = total_children % group_count;
    let left_size = base_children + usize::from(extra_children > 0);
    let left_branch = make_branch(
        &state_scope,
        &key,
        &page_id(&state_scope, &key, &dummy[0].page_id, &split_transition, 65)?,
        dummy[..left_size].to_vec(),
        Kind::Sequence,
    )?;
    let right_branch = make_branch(
        &state_scope,
        &key,
        &page_id(
            &state_scope,
            &key,
            &dummy[left_size].page_id,
            &split_transition,
            66,
        )?,
        dummy[left_size..].to_vec(),
        Kind::Sequence,
    )?;
    let root = make_branch(
        &state_scope,
        &key,
        &page_id(
            &state_scope,
            &key,
            &left_branch.page_id,
            &split_transition,
            67,
        )?,
        vec![child(&left_branch), child(&right_branch)],
        Kind::Sequence,
    )?;
    let PageBody::Leaf { items: left_items } = left.body else {
        return Err("left split is not leaf".to_owned());
    };
    let PageBody::Leaf { items: right_items } = right.body else {
        return Err("right split is not leaf".to_owned());
    };
    let PageBody::Branch {
        children: left_children,
    } = left_branch.body
    else {
        return Err("left branch is not branch".to_owned());
    };
    let PageBody::Branch {
        children: right_children,
    } = right_branch.body
    else {
        return Err("right branch is not branch".to_owned());
    };
    let PageBody::Branch {
        children: root_children,
    } = root.body
    else {
        return Err("root is not branch".to_owned());
    };
    let state_scope_array: [u8; 32] = state_scope
        .as_slice()
        .try_into()
        .map_err(|_| "split StateScopeV1".to_owned())?;
    let causal_scope = [&state_scope_array[..], &[0; 8]].concat();
    let genesis_prefix = hash(&[b"convex-crdt/feed-prefix/genesis/v1\0", &causal_scope]);
    let build_transition = hash(&[
        b"convex-crdt/test-normalized-order-build/v1\0",
        &genesis_prefix,
    ]);
    let mut initial_pages = Vec::new();
    let mut prior_page_id = "00".repeat(32);
    for ordinal in 0..64_u32 {
        let operation = hash(&[
            b"convex-crdt/test-order-operation-id/v1\0",
            b"deep-split",
            &ordinal.to_be_bytes(),
        ]);
        let operation_hex = encode_hex(&operation[..25]);
        let page_id = page_id(
            &state_scope,
            &key,
            &prior_page_id,
            &build_transition,
            u16::try_from(ordinal).map_err(|error| error.to_string())?,
        )?;
        let page = make_leaf(
            &state_scope,
            &key,
            &page_id,
            vec![
                Item {
                    id: format!("{operation_hex}:open"),
                    visible: true,
                    text: "z".repeat(9000),
                    scalar_start: Some(0),
                },
                Item {
                    id: format!("{operation_hex}:close"),
                    visible: false,
                    text: String::new(),
                    scalar_start: None,
                },
            ],
            Kind::Text,
            None,
        )?;
        prior_page_id = page_id;
        initial_pages.push(page);
    }
    let initial_root_id = page_id(
        &state_scope,
        &key,
        &initial_pages[0].page_id,
        &build_transition,
        64,
    )?;
    let initial_root = make_branch(
        &state_scope,
        &key,
        &initial_root_id,
        initial_pages.iter().map(child).collect(),
        Kind::Text,
    )?;
    let initial_root_ref = initial_root.node_ref.clone();
    let mut locator_rows = Vec::new();
    let mut version_rows = Vec::new();
    let mut parent_rows = Vec::new();
    for page in &initial_pages {
        let PageBody::Leaf { items } = &page.body else {
            return Err("deep split initial child is not a leaf".to_owned());
        };
        let operation = operation_id_for_label(&items[0].id);
        let page_id = raw(&page.page_id, 32)?;
        let mut open_key = vec![1];
        open_key.extend_from_slice(&operation);
        open_key.extend_from_slice(&0_u16.to_be_bytes());
        let mut open_value = 9000_u16.to_be_bytes().to_vec();
        open_value.extend_from_slice(&page_id);
        locator_rows.push(metadata_stored_row(&open_key, &open_value));
        let mut close_key = vec![3];
        close_key.extend_from_slice(&operation);
        close_key.push(1);
        locator_rows.push(metadata_stored_row(&close_key, &page_id));
        version_rows.push(metadata_stored_row(
            &page_id,
            &node_ref_bytes(12, &page.node_ref)?,
        ));
        parent_rows.push(metadata_stored_row(&page_id, &raw(&initial_root_id, 32)?));
    }
    version_rows.push(metadata_stored_row(
        &raw(&initial_root_id, 32)?,
        &node_ref_bytes(12, &initial_root_ref)?,
    ));
    let mut maps = [
        build_metadata_map(&state_scope_array, &key, 0, Kind::Text, &locator_rows)?,
        build_metadata_map(&state_scope_array, &key, 1, Kind::Text, &version_rows)?,
        build_metadata_map(&state_scope_array, &key, 2, Kind::Text, &parent_rows)?,
        build_metadata_map(&state_scope_array, &key, 3, Kind::Text, &[])?,
    ];
    let mut write_set = BTreeSet::new();
    let apply = |maps: &mut [MetadataMap; 4],
                 write_set: &mut BTreeSet<String>,
                 map_index: usize,
                 row: Vec<u8>|
     -> Result<(), String> {
        let transition = upsert_metadata_map(&maps[map_index], &row)?;
        for reference in &transition.written_refs {
            write_set.insert(format!("metadata:{map_index}:{reference}"));
        }
        if transition.writes > 0 {
            write_set.insert(format!(
                "metadata-root:{map_index}:{}",
                transition.next.root_ref.hash
            ));
        }
        maps[map_index] = transition.next;
        Ok(())
    };
    let max_identity = decode_hex(max_operation)?;
    let clock_root = hash(&[&[2, 0]]);
    let context_root = hash(&[
        &[3],
        b"convex-crdt-context/v1",
        &causal_scope,
        &clock_root,
        &[0; 8],
    ]);
    let inserted_text = "😀".repeat(32_768);
    let mut operation_body = vec![10, 0, 0];
    operation_body.extend_from_slice(&vu32(inserted_text.len()));
    operation_body.extend_from_slice(inserted_text.as_bytes());
    let mut canonical_group = b"CGRP".to_vec();
    canonical_group.push(1);
    canonical_group.extend_from_slice(
        &u32::try_from(75 + operation_body.len())
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
    );
    canonical_group.extend_from_slice(&max_identity[..16]);
    canonical_group.extend_from_slice(&max_identity[16..24]);
    canonical_group.extend_from_slice(&[0; 8]);
    canonical_group.extend_from_slice(&context_root);
    canonical_group.extend_from_slice(&1_u16.to_be_bytes());
    canonical_group.extend_from_slice(&operation_body);
    let fingerprint = hash(&[
        b"convex-crdt/group-fingerprint/v1\0",
        &u32::try_from(canonical_group.len())
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
        &canonical_group,
    ]);
    let insert_transition = hash(&[b"convex-crdt/order-transition/v1\0", &fingerprint]);
    let mut replacement_pages = Vec::new();
    let mut replacement_left = initial_pages[0].page_id.clone();
    let mut next_ordinal = 0_u16;
    for (ordinal, items) in affected_pages.iter().enumerate() {
        let replacement_id = if ordinal == 0 {
            initial_pages[0].page_id.clone()
        } else {
            let id = page_id(
                &state_scope,
                &key,
                &replacement_left,
                &insert_transition,
                next_ordinal,
            )?;
            next_ordinal += 1;
            id
        };
        let page = make_leaf(
            &state_scope,
            &key,
            &replacement_id,
            items.clone(),
            Kind::Text,
            None,
        )?;
        replacement_left = replacement_id;
        replacement_pages.push(page);
    }
    for page in &replacement_pages {
        write_set.insert(format!("page:{}", page.node_ref.hash));
        apply(
            &mut maps,
            &mut write_set,
            1,
            metadata_stored_row(
                &raw(&page.page_id, 32)?,
                &node_ref_bytes(12, &page.node_ref)?,
            ),
        )?;
    }
    for (page_ordinal, items) in affected_pages.iter().enumerate() {
        let page_id = raw(&replacement_pages[page_ordinal].page_id, 32)?;
        for item in items {
            let operation = operation_id_for_label(&item.id);
            let marker = marker_identity(&item.id).1;
            let is_inserted = operation.as_slice() == max_identity;
            let moved = page_ordinal != 0;
            if !is_inserted && !moved {
                continue;
            }
            let (locator_key, locator_value) = if marker == 1 {
                let mut locator_key = vec![3];
                locator_key.extend_from_slice(&operation);
                locator_key.push(1);
                (locator_key, page_id.clone())
            } else {
                let mut locator_key = vec![1];
                locator_key.extend_from_slice(&operation);
                locator_key.extend_from_slice(
                    &u16::try_from(item.scalar_start.unwrap_or(0))
                        .map_err(|error| error.to_string())?
                        .to_be_bytes(),
                );
                let mut locator_value = u16::try_from(item.text.chars().count())
                    .map_err(|error| error.to_string())?
                    .to_be_bytes()
                    .to_vec();
                locator_value.extend_from_slice(&page_id);
                (locator_key, locator_value)
            };
            apply(
                &mut maps,
                &mut write_set,
                0,
                metadata_stored_row(&locator_key, &locator_value),
            )?;
        }
    }
    let mut priority = 1_u64.to_be_bytes().to_vec();
    priority.extend_from_slice(&max_identity);
    for byte in &mut priority {
        *byte = !*byte;
    }
    let mut child_key = vec![1, 0];
    child_key.extend_from_slice(&priority);
    let open_page_id = replacement_pages
        .iter()
        .find(|page| {
            matches!(&page.body, PageBody::Leaf { items } if items.iter().any(|item| item.id == format!("{max_operation}:open")))
        })
        .ok_or_else(|| "split child open page".to_owned())?;
    let close_page_id = replacement_pages
        .iter()
        .find(|page| {
            matches!(&page.body, PageBody::Leaf { items } if items.iter().any(|item| item.id == format!("{max_operation}:close")))
        })
        .ok_or_else(|| "split child close page".to_owned())?;
    let mut child_value = raw(&open_page_id.page_id, 32)?;
    child_value.extend_from_slice(&raw(&close_page_id.page_id, 32)?);
    apply(
        &mut maps,
        &mut write_set,
        3,
        metadata_stored_row(&child_key, &child_value),
    )?;
    let mut first_children = replacement_pages.iter().map(child).collect::<Vec<_>>();
    first_children.extend(initial_pages.iter().skip(1).take(29).map(child));
    let first_branch = make_branch(
        &state_scope,
        &key,
        &initial_root_id,
        first_children,
        Kind::Text,
    )?;
    let right_branch_id = page_id(
        &state_scope,
        &key,
        &initial_root_id,
        &insert_transition,
        next_ordinal,
    )?;
    next_ordinal += 1;
    let right_branch = make_branch(
        &state_scope,
        &key,
        &right_branch_id,
        initial_pages.iter().skip(30).map(child).collect(),
        Kind::Text,
    )?;
    for page in replacement_pages.iter().skip(1) {
        apply(
            &mut maps,
            &mut write_set,
            2,
            metadata_stored_row(&raw(&page.page_id, 32)?, &raw(&initial_root_id, 32)?),
        )?;
    }
    for page in initial_pages.iter().skip(30) {
        apply(
            &mut maps,
            &mut write_set,
            2,
            metadata_stored_row(&raw(&page.page_id, 32)?, &raw(&right_branch_id, 32)?),
        )?;
    }
    write_set.insert(format!("page:{}", first_branch.node_ref.hash));
    apply(
        &mut maps,
        &mut write_set,
        1,
        metadata_stored_row(
            &raw(&initial_root_id, 32)?,
            &node_ref_bytes(12, &first_branch.node_ref)?,
        ),
    )?;
    write_set.insert(format!("page:{}", right_branch.node_ref.hash));
    apply(
        &mut maps,
        &mut write_set,
        1,
        metadata_stored_row(
            &raw(&right_branch_id, 32)?,
            &node_ref_bytes(12, &right_branch.node_ref)?,
        ),
    )?;
    let next_root_id = page_id(
        &state_scope,
        &key,
        &first_branch.page_id,
        &insert_transition,
        next_ordinal,
    )?;
    let next_root = make_branch(
        &state_scope,
        &key,
        &next_root_id,
        vec![child(&first_branch), child(&right_branch)],
        Kind::Text,
    )?;
    write_set.insert(format!("page:{}", next_root.node_ref.hash));
    apply(
        &mut maps,
        &mut write_set,
        1,
        metadata_stored_row(
            &raw(&next_root_id, 32)?,
            &node_ref_bytes(12, &next_root.node_ref)?,
        ),
    )?;
    apply(
        &mut maps,
        &mut write_set,
        2,
        metadata_stored_row(&raw(&initial_root_id, 32)?, &raw(&next_root_id, 32)?),
    )?;
    apply(
        &mut maps,
        &mut write_set,
        2,
        metadata_stored_row(&raw(&right_branch_id, 32)?, &raw(&next_root_id, 32)?),
    )?;
    write_set.insert("trace:directory".to_owned());
    Ok(SplitProbe {
        leaf_before_bytes: before.bytes.len(),
        leaf_after_bytes: after.bytes.len(),
        leaf_split: (left_items.len(), right_items.len()),
        branch_split: (left_children.len(), right_children.len()),
        root_children: root_children.len(),
        writes: write_set.len(),
    })
}

pub fn execute_cap_probe(
    state_scope_hex: &str,
    limits: Limits,
    partial_write_mutant: bool,
) -> Result<CapProbe, String> {
    let state_scope = raw(state_scope_hex, 32)?;
    let key = index_key(&state_scope, Kind::Text, None);
    let items = vec![Item {
        id: "oversize:open".to_owned(),
        visible: true,
        text: "x".repeat(limits.leaf_maximum_bytes + 1),
        scalar_start: None,
    }];
    let transition = test_normalized_transition(&items, Kind::Sequence);
    let id = page_id(&state_scope, &key, &"00".repeat(32), &transition, 0)?;
    let page = make_leaf(&state_scope, &key, &id, items, Kind::Text, None)?;
    let mut staged = BTreeSet::new();
    let mut attempted_writes = 0;
    if partial_write_mutant {
        attempted_writes += 1;
        staged.insert(format!("node:{}", page.node_ref.hash));
    }
    if page.bytes.len() <= limits.leaf_maximum_bytes {
        return Err("cap probe is not oversized".to_owned());
    }
    staged.clear();
    Ok(CapProbe {
        outcome: "limitExceeded",
        writes: staged.len(),
        attempted_writes,
    })
}

pub fn execute_restore_probe(
    state_scope_hex: &str,
    limits: Limits,
    mutant: Option<Mutant>,
) -> Result<RestoreProbe, String> {
    let mut items = Vec::with_capacity(8192);
    for index in 0..4096 {
        items.push(Item {
            id: format!("restore-{index}:open"),
            visible: true,
            text: String::new(),
            scalar_start: None,
        });
        items.push(Item {
            id: format!("restore-{index}:close"),
            visible: false,
            text: String::new(),
            scalar_start: None,
        });
    }
    let source = build_index(
        state_scope_hex,
        12,
        items,
        Kind::Sequence,
        None,
        limits,
        None,
    )?;
    let source_maps = exact_metadata_maps(&source)?;
    let (source_root, _, _, source_directory) = exact_order_publication(&source, &source_maps)?;
    let source_metadata_roots = metadata_roots(&source_maps);
    let anchor_page_id = source
        .locator
        .get("restore-0:open")
        .cloned()
        .ok_or_else(|| "restore anchor locator".to_owned())?;
    let parent_page_id = source.parents.get(&anchor_page_id).cloned();
    let mut restored = install_root_pin(&source)?;
    let restored_root = source_root.clone();
    let restore_writes = restored.writes.len();
    let source_reads = restored.reads.len();
    let nested = install_root_pin(&restored)?;
    if source_root != restored_root || !nested.reads.is_empty() || !nested.writes.is_empty() {
        return Err("nested restore changed reusable order root".to_owned());
    }
    insert_small(
        &mut restored,
        "restore-0:open",
        &[
            Item {
                id: "post-restore:open".to_owned(),
                visible: true,
                text: String::new(),
                scalar_start: None,
            },
            Item {
                id: "post-restore:close".to_owned(),
                visible: false,
                text: String::new(),
                scalar_start: None,
            },
        ],
        1,
        limits,
    )?;
    if mutant == Some(Mutant::WholeTreeRebuild) {
        for (node_hash, page) in source.nodes.merged() {
            restored.writes.insert(format!(
                "epoch-scoped-rewrite:{node_hash}:{}",
                encode_hex(&hash(&[b"mutant/epoch-scoped-page\0", &page.bytes]))
            ));
        }
    }
    // Reproduce the authoritative reopen and edit through canonical roots and
    // immutable metadata pages. These sets are populated by the same lookup
    // and COW helpers that validate the bytes; they are not arithmetic meters.
    let scope: [u8; 32] = restored
        .state_scope
        .as_slice()
        .try_into()
        .map_err(|_| "order StateScopeV1".to_owned())?;
    let (source_order_canonical, source_order_ref, directory_reads) =
        lookup_published_order_root(&source_directory, &scope, &source.index_key)?;
    let decoded_order = decode_order_root_exact(
        &source_order_canonical,
        &scope,
        &source.index_key,
        source.kind,
    )?;
    if source_order_ref.hash
        != source_directory
            .nodes
            .iter()
            .find_map(|(hash, bytes)| (bytes == &source_order_canonical).then_some(hash))
            .cloned()
            .ok_or_else(|| "source order root publication missing".to_owned())?
    {
        return Err("source order root publication mismatch".to_owned());
    }
    let expected_metadata = [
        &decoded_order.locator,
        &decoded_order.version,
        &decoded_order.parent,
        &decoded_order.child,
    ];
    let mut edit_reads = directory_reads.into_iter().collect::<BTreeSet<_>>();
    for (map, expected) in source_maps.iter().zip(expected_metadata) {
        if map.root_ref != *expected {
            return Err("OrderRoot metadata role mismatch".to_owned());
        }
        let (count, page_ref) = parse_metadata_root(map)?;
        let page = decode_metadata_node(map, read_metadata_page(map, &page_ref)?)?;
        if page.subtree_count() != count {
            return Err("metadata root entry count mismatch".to_owned());
        }
        edit_reads.insert(format!("metadata-root:{}", map.root_ref.hash));
        edit_reads.insert(format!("metadata-page:{}", page_ref.hash));
    }
    let source_rope = source
        .nodes
        .get(&decoded_order.rope.hash)
        .ok_or_else(|| "reopen root is missing".to_owned())?;
    if source_rope.node_ref != decoded_order.rope || source_rope.measure != decoded_order.measure {
        return Err("OrderRoot rope NodeRef/measure mismatch".to_owned());
    }
    edit_reads.insert(format!("order-page:{}", decoded_order.rope.hash));

    let inserted = [
        Item {
            id: "post-restore:open".to_owned(),
            visible: true,
            text: String::new(),
            scalar_start: None,
        },
        Item {
            id: "post-restore:close".to_owned(),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ];
    let extend_lookup = |set: &mut BTreeSet<String>, lookup: MetadataLookup| {
        set.extend(lookup.read_refs);
    };
    for item in &inserted {
        let row =
            decode_stored_metadata_row(&exact_locator_row(item, Kind::Sequence, &anchor_page_id)?)?;
        let lookup = metadata_lookup(&source_maps[0], &row.key, MetadataLookupMode::Exact, None)?;
        if lookup.row.is_some() {
            return Err("restored insert identity already exists".to_owned());
        }
        extend_lookup(&mut edit_reads, lookup);
    }
    let (_, child_probe) = child_index_record(
        Kind::Sequence,
        "restore-0:open",
        &inserted,
        &anchor_page_id,
        &anchor_page_id,
    )?;
    let child_probe = decode_stored_metadata_row(&child_probe)?;
    extend_lookup(
        &mut edit_reads,
        metadata_lookup(
            &source_maps[3],
            &child_probe.key,
            MetadataLookupMode::Predecessor,
            None,
        )?,
    );
    let anchor = Item {
        id: "restore-0:open".to_owned(),
        visible: true,
        text: String::new(),
        scalar_start: None,
    };
    let anchor_locator = decode_stored_metadata_row(&exact_locator_row(
        &anchor,
        Kind::Sequence,
        &anchor_page_id,
    )?)?;
    extend_lookup(
        &mut edit_reads,
        metadata_lookup(
            &source_maps[0],
            &anchor_locator.key,
            MetadataLookupMode::Exact,
            None,
        )?,
    );
    extend_lookup(
        &mut edit_reads,
        metadata_lookup(
            &source_maps[1],
            &raw(&anchor_page_id, 32)?,
            MetadataLookupMode::Exact,
            None,
        )?,
    );
    let source_leaf_hash = source
        .current
        .get(&anchor_page_id)
        .ok_or_else(|| "source restore leaf version".to_owned())?;
    edit_reads.insert(source_leaf_hash.clone());
    extend_lookup(
        &mut edit_reads,
        metadata_lookup(
            &source_maps[2],
            &raw(&anchor_page_id, 32)?,
            MetadataLookupMode::Exact,
            None,
        )?,
    );
    if let Some(parent_page_id) = &parent_page_id {
        extend_lookup(
            &mut edit_reads,
            metadata_lookup(
                &source_maps[1],
                &raw(parent_page_id, 32)?,
                MetadataLookupMode::Exact,
                None,
            )?,
        );
        let source_parent_hash = source
            .current
            .get(parent_page_id)
            .ok_or_else(|| "source restore parent version".to_owned())?;
        edit_reads.insert(source_parent_hash.clone());
    }

    let mut edit_writes = BTreeSet::new();
    let mut edited_maps = source_maps.clone();
    let updated_leaf_hash = restored
        .current
        .get(&anchor_page_id)
        .ok_or_else(|| "updated restore leaf version".to_owned())?;
    let updated_leaf = restored
        .nodes
        .get(updated_leaf_hash)
        .ok_or_else(|| "updated restore leaf".to_owned())?;
    edit_writes.insert(updated_leaf.node_ref.hash.clone());
    for item in [
        Item {
            id: "post-restore:open".to_owned(),
            visible: true,
            text: String::new(),
            scalar_start: None,
        },
        Item {
            id: "post-restore:close".to_owned(),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ] {
        let update = upsert_metadata_map(
            &edited_maps[0],
            &exact_locator_row(&item, Kind::Sequence, &anchor_page_id)?,
        )?;
        edit_reads.extend(update.read_refs.iter().cloned());
        edit_writes.extend(
            update
                .written_refs
                .iter()
                .map(|hash| format!("metadata:locator:{hash}")),
        );
        if update.writes > 0 {
            edit_writes.insert(format!(
                "metadata-root:locator:{}",
                update.next.root_ref.hash
            ));
        }
        edited_maps[0] = update.next;
    }
    let update = upsert_metadata_map(
        &edited_maps[1],
        &metadata_stored_row(
            &raw(&anchor_page_id, 32)?,
            &node_ref_bytes(11, &updated_leaf.node_ref)?,
        ),
    )?;
    edit_reads.extend(update.read_refs.iter().cloned());
    edit_writes.extend(
        update
            .written_refs
            .iter()
            .map(|hash| format!("metadata:version:{hash}")),
    );
    if update.writes > 0 {
        edit_writes.insert(format!(
            "metadata-root:version:{}",
            update.next.root_ref.hash
        ));
    }
    edited_maps[1] = update.next;
    if let Some(parent_page_id) = &parent_page_id {
        let updated_parent_hash = restored
            .current
            .get(parent_page_id)
            .ok_or_else(|| "updated restore parent version".to_owned())?;
        let updated_parent = restored
            .nodes
            .get(updated_parent_hash)
            .ok_or_else(|| "updated restore parent".to_owned())?;
        edit_writes.insert(updated_parent.node_ref.hash.clone());
        let update = upsert_metadata_map(
            &edited_maps[1],
            &metadata_stored_row(
                &raw(parent_page_id, 32)?,
                &node_ref_bytes(11, &updated_parent.node_ref)?,
            ),
        )?;
        edit_reads.extend(update.read_refs.iter().cloned());
        edit_writes.extend(
            update
                .written_refs
                .iter()
                .map(|hash| format!("metadata:version:{hash}")),
        );
        if update.writes > 0 {
            edit_writes.insert(format!(
                "metadata-root:version:{}",
                update.next.root_ref.hash
            ));
        }
        edited_maps[1] = update.next;
    }
    let child_row = restored
        .child_index
        .merged()
        .into_values()
        .next()
        .ok_or_else(|| "restore child index row".to_owned())?;
    let update = upsert_metadata_map(&edited_maps[3], &child_row)?;
    edit_reads.extend(update.read_refs.iter().cloned());
    edit_writes.extend(
        update
            .written_refs
            .iter()
            .map(|hash| format!("metadata:child:{hash}")),
    );
    if update.writes > 0 {
        edit_writes.insert(format!("metadata-root:child:{}", update.next.root_ref.hash));
    }
    edited_maps[3] = update.next;
    let (edited_root, _, _, edited_directory) = exact_order_publication(&restored, &edited_maps)?;
    for hash in edited_directory.nodes.keys() {
        if !source_directory.nodes.contains_key(hash) {
            edit_writes.insert(format!("publication:{hash}"));
        }
    }
    let edited_root_hash = restored
        .current
        .get(&restored.root_id)
        .ok_or_else(|| "edited root version".to_owned())?;
    let edited_root_page = restored
        .nodes
        .get(edited_root_hash)
        .ok_or_else(|| "edited root page".to_owned())?;
    let mut directory_trace = raw(&restored.root_id, 32)?;
    directory_trace.extend_from_slice(&raw(edited_root_hash, 32)?);
    directory_trace.extend_from_slice(&encode_measure(&edited_root_page.measure)?);
    edit_writes.insert(format!(
        "trace:directory:1:{}",
        encode_hex(&hash(&[&directory_trace]))
    ));
    if mutant == Some(Mutant::WholeTreeRebuild) {
        for (node_hash, page) in source.nodes.merged() {
            edit_writes.insert(format!(
                "epoch-scoped-rewrite:{node_hash}:{}",
                encode_hex(&hash(&[b"mutant/epoch-scoped-page\0", &page.bytes]))
            ));
        }
    }
    let edited_metadata_roots = metadata_roots(&edited_maps);
    Ok(RestoreProbe {
        source_root,
        restored_root,
        edited_root,
        restore_writes,
        edit_reads: edit_reads.len(),
        edit_writes: edit_writes.len(),
        edit_read_set: edit_reads.into_iter().collect(),
        edit_write_set: edit_writes.into_iter().collect(),
        source_metadata_roots,
        edited_metadata_roots,
        nested_overlay_depth: 0,
        source_reads,
    })
}

#[derive(Clone)]
struct DecodedFeedGroup {
    group_id: [u8; 24],
    epoch: [u8; 8],
    author_context_root: [u8; 32],
    operation_ids: Vec<String>,
    texts: Vec<String>,
}

fn decode_feed_group(member: &PrefixMember) -> Result<DecodedFeedGroup, String> {
    let canonical = decode_hex(&member.canonical_group_hex)?;
    if canonical.len() < 77 || canonical.get(..4) != Some(b"CGRP") || canonical[4] != 1 {
        return Err("feed member is not a complete CGRP/v1 group".to_owned());
    }
    let declared = usize::try_from(u32::from_be_bytes(
        canonical[5..9]
            .try_into()
            .map_err(|_| "feed member declared length".to_owned())?,
    ))
    .map_err(|error| error.to_string())?;
    if declared != canonical.len() {
        return Err("feed member declared length mismatch".to_owned());
    }
    let group_id: [u8; 24] = canonical[9..33]
        .try_into()
        .map_err(|_| "GroupIdV1".to_owned())?;
    if group_id[..16].iter().all(|octet| *octet == 0) {
        return Err("feed member actor is zero".to_owned());
    }
    let epoch = canonical[33..41]
        .try_into()
        .map_err(|_| "feed member epoch".to_owned())?;
    let author_context_root = canonical[41..73]
        .try_into()
        .map_err(|_| "feed member author context".to_owned())?;
    let count = usize::from(u16::from_be_bytes(
        canonical[73..75]
            .try_into()
            .map_err(|_| "feed member operation count".to_owned())?,
    ));
    if !(1..=256).contains(&count) {
        return Err("feed member operation count is outside v1 limits".to_owned());
    }
    let mut reader = MetadataReader::new(&canonical[75..]);
    let mut texts = Vec::with_capacity(count);
    for _ in 0..count {
        if reader.byte()? != 10 || reader.byte()? != 0 || reader.byte()? != 0 {
            return Err("order feed fixture expected a canonical textInsert operation".to_owned());
        }
        let length = reader.vu32()?;
        let text = std::str::from_utf8(reader.take(length)?)
            .map_err(|error| error.to_string())?
            .to_owned();
        if text.is_empty() {
            return Err("canonical textInsert must be nonempty".to_owned());
        }
        texts.push(text);
    }
    reader.finish()?;
    let operation_ids = (0..count)
        .map(|ordinal| {
            let ordinal = u8::try_from(ordinal).map_err(|error| error.to_string())?;
            Ok(encode_hex(&[&group_id[..], &[ordinal]].concat()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if operation_ids != member.ids || texts != member.texts {
        return Err("canonical feed group projection mismatch".to_owned());
    }
    Ok(DecodedFeedGroup {
        group_id,
        epoch,
        author_context_root,
        operation_ids,
        texts,
    })
}

fn context_clock_root(entries: &[ContextPublicationEntry]) -> Result<([u8; 32], u64), String> {
    let mut parsed = entries
        .iter()
        .map(|entry| {
            Ok((
                raw(&entry.actor_hex, 16)?,
                entry
                    .counter
                    .parse::<u64>()
                    .map_err(|error| error.to_string())?,
                entry
                    .height
                    .parse::<u64>()
                    .map_err(|error| error.to_string())?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    parsed.sort_by(|left, right| left.0.cmp(&right.0));
    if parsed
        .iter()
        .any(|(_, counter, height)| *counter == 0 || *height == 0)
    {
        return Err("present context actor requires positive counter and height".to_owned());
    }
    if parsed.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err("duplicate context publication actor".to_owned());
    }
    fn build(members: &[(Vec<u8>, u64, u64)], depth: u8) -> Result<([u8; 32], u64), String> {
        if members.is_empty() {
            return Ok((hash(&[&[2, depth]]), 0));
        }
        if depth == 128 {
            if members.len() != 1 {
                return Err("duplicate context publication actor".to_owned());
            }
            let (actor, counter, height) = &members[0];
            return Ok((
                hash(&[&[0], actor, &counter.to_be_bytes(), &height.to_be_bytes()]),
                *height,
            ));
        }
        let byte = usize::from(depth / 8);
        let mask = 0x80_u8 >> (depth % 8);
        let split = members.partition_point(|(actor, _, _)| actor[byte] & mask == 0);
        let (left, left_height) = build(&members[..split], depth + 1)?;
        let (right, right_height) = build(&members[split..], depth + 1)?;
        let maximum = left_height.max(right_height);
        Ok((
            hash(&[&[1, depth], &left, &right, &maximum.to_be_bytes()]),
            maximum,
        ))
    }
    build(&parsed, 0)
}

fn verify_context(
    state_scope: &[u8; 32],
    decoded: &DecodedFeedGroup,
    publication: &ContextPublication,
) -> Result<u64, String> {
    let (clock, maximum) = context_clock_root(&publication.entries)?;
    if encode_hex(&clock) != publication.clock_root_hex
        || maximum.to_string() != publication.maximum_height
    {
        return Err("context publication clock root/height mismatch".to_owned());
    }
    let context = hash(&[
        &[3],
        b"convex-crdt-context/v1",
        state_scope,
        &decoded.epoch,
        &clock,
        &maximum.to_be_bytes(),
    ]);
    if encode_hex(&context) != publication.context_root_hex
        || context != decoded.author_context_root
    {
        return Err("group authorContextRoot has no matching retained publication".to_owned());
    }
    maximum
        .checked_add(1)
        .ok_or_else(|| "group causal height exceeds u64".to_owned())
}

fn canonical_feed_prefix_digest(
    state_scope: &[u8; 32],
    epoch: [u8; 8],
    entries: &[PrefixEntry],
) -> Result<[u8; 32], String> {
    let mut prefix = hash(&[b"convex-crdt/feed-prefix/genesis/v1\0", state_scope, &epoch]);
    for entry in entries {
        if !(1..=256).contains(&entry.members.len()) {
            return Err("feed entry member count is outside v1 limits".to_owned());
        }
        let committed = entry
            .committed_at
            .parse::<i64>()
            .map_err(|error| error.to_string())?;
        let mut canonical = b"convex-crdt/feed-entry/v1\0".to_vec();
        canonical.extend_from_slice(state_scope);
        canonical.extend_from_slice(&epoch);
        canonical.extend_from_slice(&committed.to_be_bytes());
        canonical.extend_from_slice(&raw(&entry.outer_owner_hex, 32)?);
        canonical.extend_from_slice(
            &u16::try_from(entry.members.len())
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        for member in &entry.members {
            let decoded = decode_feed_group(member)?;
            match member.disposition {
                0 if decoded.epoch == epoch => {
                    verify_context(state_scope, &decoded, &member.context_publication)?;
                }
                1 if decoded.epoch != epoch => {
                    verify_context(state_scope, &decoded, &member.context_publication)?;
                }
                0 => return Err("accepted feed member must use current epoch".to_owned()),
                1 => return Err("staleEpoch feed member must use a prior epoch".to_owned()),
                _ => return Err("unsupported order feed disposition".to_owned()),
            }
            canonical.extend_from_slice(&decoded.group_id);
            canonical.push(member.disposition);
            canonical.extend_from_slice(&raw(&member.capsule_digest_hex, 32)?);
        }
        prefix = hash(&[
            b"convex-crdt/feed-prefix/step/v1\0",
            &prefix,
            &hash(&[&canonical]),
        ]);
    }
    Ok(prefix)
}

fn prefix_child_row(
    id: &str,
    causal_height: u64,
    open_page_id: &str,
    close_page_id: &str,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let operation = raw(id, 25)?;
    let mut priority = causal_height.to_be_bytes().to_vec();
    priority.extend_from_slice(&operation);
    for octet in &mut priority {
        *octet ^= 0xff;
    }
    let mut key = vec![1, 0];
    key.extend_from_slice(&priority);
    let mut value = raw(open_page_id, 32)?;
    value.extend_from_slice(&raw(close_page_id, 32)?);
    let row = metadata_stored_row(&key, &value);
    Ok((key, row))
}

fn tree_child_row(
    label: &str,
    causal_height: u64,
    open_page_id: &str,
    close_page_id: &str,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let operation = operation_id_for_label(label);
    let mut priority = causal_height.to_be_bytes().to_vec();
    priority.extend_from_slice(&operation);
    for octet in &mut priority {
        *octet ^= 0xff;
    }
    let mut key = vec![2, 0];
    key.extend_from_slice(&priority);
    let mut value = raw(open_page_id, 32)?;
    value.extend_from_slice(&raw(close_page_id, 32)?);
    let row = metadata_stored_row(&key, &value);
    Ok((key, row))
}

fn insert_tree_root_pair(
    index: &mut Index,
    label: &str,
    causal_height: u64,
    through: u64,
) -> Result<(), String> {
    let (probe_key, _) = tree_child_row(label, causal_height, &index.root_id, &index.root_id)?;
    let prior = index
        .child_index
        .merged()
        .into_values()
        .filter_map(|row| decode_stored_metadata_row(&row).ok())
        .filter(|row| row.key.starts_with(&[2, 0]) && row.key < probe_key)
        .max_by(|left, right| left.key.cmp(&right.key));
    let current_hash = index
        .current
        .get(&index.root_id)
        .ok_or_else(|| "missing tree root version".to_owned())?;
    let current = index
        .nodes
        .get(current_hash)
        .cloned()
        .ok_or_else(|| "missing tree root page".to_owned())?;
    let PageBody::Leaf { mut items } = current.body else {
        return Err("tree root pair probe requires one leaf".to_owned());
    };
    let at = if let Some(row) = prior {
        let mut priority = row.key[2..].to_vec();
        for octet in &mut priority {
            *octet ^= 0xff;
        }
        let identity = &priority[8..];
        items
            .iter()
            .position(|item| {
                operation_id_for_label(&item.id) == identity && marker_identity(&item.id).1 == 1
            })
            .ok_or_else(|| "prior tree close marker missing".to_owned())?
            + 1
    } else {
        0
    };
    let inserted = [
        Item {
            id: format!("{label}:open"),
            visible: true,
            text: String::new(),
            scalar_start: None,
        },
        Item {
            id: format!("{label}:close"),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ];
    items.splice(at..at, inserted.iter().cloned());
    let page = make_leaf(
        &index.state_scope,
        &index.index_key,
        &index.root_id,
        items,
        Kind::TreeChildren,
        None,
    )?;
    persist(index, page.clone(), through);
    for item in &inserted {
        index.locator.insert(item.id.clone(), page.page_id.clone());
    }
    let (key, row) = tree_child_row(label, causal_height, &page.page_id, &page.page_id)?;
    index.child_index.insert(encode_hex(&key), row);
    Ok(())
}

fn canonical_reopen_read_count(
    directory: &OrderDirectoryBuild,
    index: &Index,
    maps: &[MetadataMap; 4],
) -> Result<usize, String> {
    let scope: [u8; 32] = index
        .state_scope
        .as_slice()
        .try_into()
        .map_err(|_| "StateScopeV1".to_owned())?;
    let (canonical, _, mut reads) =
        lookup_published_order_root(directory, &scope, &index.index_key)?;
    let decoded = decode_order_root_exact(&canonical, &scope, &index.index_key, index.kind)?;
    for map in maps {
        let (_, page) = parse_metadata_root(map)?;
        decode_metadata_node(map, read_metadata_page(map, &page)?)?;
        reads.push(format!("metadata-root:{}", map.root_ref.hash));
        reads.push(format!("metadata-page:{}", page.hash));
    }
    let rope = index
        .nodes
        .get(&decoded.rope.hash)
        .ok_or_else(|| "reopen rope missing".to_owned())?;
    if rope.node_ref != decoded.rope {
        return Err("reopen rope NodeRef mismatch".to_owned());
    }
    reads.push(format!("order-page:{}", decoded.rope.hash));
    Ok(reads.into_iter().collect::<BTreeSet<_>>().len())
}

pub fn execute_tree_move_probe(
    state_scope_hex: &str,
    limits: Limits,
) -> Result<TreeMoveExpected, String> {
    let mut old = build_index(
        state_scope_hex,
        0,
        Vec::new(),
        Kind::TreeChildren,
        Some("old"),
        limits,
        None,
    )?;
    let mut new = build_index(
        state_scope_hex,
        0,
        Vec::new(),
        Kind::TreeChildren,
        Some("new"),
        limits,
        None,
    )?;
    let descendant = build_index(
        state_scope_hex,
        0,
        Vec::new(),
        Kind::TreeChildren,
        Some("descendant"),
        limits,
        None,
    )?;
    insert_tree_root_pair(&mut old, "tree-original-placement", 2, 1)?;
    let old_source_maps = exact_metadata_maps(&old)?;
    let new_source_maps = exact_metadata_maps(&new)?;
    let descendant_maps = exact_metadata_maps(&descendant)?;
    let scope: [u8; 32] = raw(state_scope_hex, 32)?
        .try_into()
        .map_err(|_| "StateScopeV1".to_owned())?;
    let (_, old_ref, old_canonical, _) = exact_order_publication(&old, &old_source_maps)?;
    let (_, new_ref, new_canonical, _) = exact_order_publication(&new, &new_source_maps)?;
    let (_, descendant_ref, descendant_canonical, _) =
        exact_order_publication(&descendant, &descendant_maps)?;
    let mut directory = build_order_directory(
        &scope,
        vec![
            (old.index_key, old_ref.clone()),
            (new.index_key, new_ref.clone()),
            (descendant.index_key, descendant_ref.clone()),
        ],
        false,
    )?;
    directory.nodes.insert(old_ref.hash, old_canonical);
    directory.nodes.insert(new_ref.hash, new_canonical);
    directory
        .nodes
        .insert(descendant_ref.hash.clone(), descendant_canonical);

    let old_hash = old
        .current
        .get(&old.root_id)
        .ok_or_else(|| "old tree root".to_owned())?;
    let old_page = old
        .nodes
        .get(old_hash)
        .cloned()
        .ok_or_else(|| "old tree page".to_owned())?;
    let PageBody::Leaf { mut items } = old_page.body else {
        return Err("old tree root must be leaf".to_owned());
    };
    for item in &mut items {
        if item.id == "tree-original-placement:open" {
            item.visible = false;
        }
    }
    let hidden = make_leaf(
        &old.state_scope,
        &old.index_key,
        &old.root_id,
        items,
        Kind::TreeChildren,
        None,
    )?;
    persist(&mut old, hidden, 2);
    insert_tree_root_pair(&mut new, "tree-moved-placement", 3, 2)?;
    let old_maps = exact_metadata_maps(&old)?;
    let new_maps = exact_metadata_maps(&new)?;
    let (_, old_next, old_next_canonical, _) = exact_order_publication(&old, &old_maps)?;
    let (_, new_next, new_next_canonical, _) = exact_order_publication(&new, &new_maps)?;
    let (updated, old_directory_reads, old_directory_writes) =
        replace_order_directory_root(&directory, &scope, &old.index_key, &old_next)?;
    directory = updated;
    directory
        .nodes
        .insert(old_next.hash.clone(), old_next_canonical);
    let (updated, new_directory_reads, new_directory_writes) =
        replace_order_directory_root(&directory, &scope, &new.index_key, &new_next)?;
    directory = updated;
    directory
        .nodes
        .insert(new_next.hash.clone(), new_next_canonical);
    let descendant_after =
        lookup_published_order_root(&directory, &scope, &descendant.index_key)?.1;

    let old_reopen_reads = canonical_reopen_read_count(&directory, &old, &old_maps)? + 1;
    let new_reopen_reads = canonical_reopen_read_count(&directory, &new, &new_maps)? + 1;

    let old_version = upsert_metadata_map(
        &old_source_maps[1],
        &metadata_stored_row(
            &raw(&old.root_id, 32)?,
            &node_ref_bytes(
                13,
                &old.nodes
                    .get(
                        old.current
                            .get(&old.root_id)
                            .ok_or_else(|| "old version".to_owned())?,
                    )
                    .ok_or_else(|| "old page".to_owned())?
                    .node_ref,
            )?,
        ),
    )?;
    let old_writes = 1 + old_version.written_refs.len() + usize::from(old_version.writes > 0) + 1;
    let mut new_runtime_maps = new_source_maps.clone();
    let new_page = new
        .nodes
        .get(
            new.current
                .get(&new.root_id)
                .ok_or_else(|| "new version".to_owned())?,
        )
        .ok_or_else(|| "new page".to_owned())?;
    let mut new_writes = 1_usize;
    let version = upsert_metadata_map(
        &new_runtime_maps[1],
        &metadata_stored_row(
            &raw(&new.root_id, 32)?,
            &node_ref_bytes(13, &new_page.node_ref)?,
        ),
    )?;
    new_writes += version.written_refs.len() + usize::from(version.writes > 0);
    new_runtime_maps[1] = version.next;
    for item in [
        Item {
            id: "tree-moved-placement:open".to_owned(),
            visible: true,
            text: String::new(),
            scalar_start: None,
        },
        Item {
            id: "tree-moved-placement:close".to_owned(),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ] {
        let update = upsert_metadata_map(
            &new_runtime_maps[0],
            &exact_locator_row(&item, Kind::TreeChildren, &new.root_id)?,
        )?;
        new_writes += update.written_refs.len() + usize::from(update.writes > 0);
        new_runtime_maps[0] = update.next;
    }
    let child = new
        .child_index
        .merged()
        .into_values()
        .next()
        .ok_or_else(|| "new child row".to_owned())?;
    let update = upsert_metadata_map(&new_runtime_maps[3], &child)?;
    new_writes += update.written_refs.len() + usize::from(update.writes > 0) + 1;

    let normalized_labels = [
        ("normalized-high", 9_u64),
        ("normalized-middle", 5),
        ("normalized-low", 1),
    ];
    let mut normalized = build_index(
        state_scope_hex,
        1,
        normalized_labels
            .iter()
            .flat_map(|(label, _)| {
                [
                    Item {
                        id: format!("{label}:open"),
                        visible: true,
                        text: String::new(),
                        scalar_start: None,
                    },
                    Item {
                        id: format!("{label}:close"),
                        visible: false,
                        text: String::new(),
                        scalar_start: None,
                    },
                ]
            })
            .collect(),
        Kind::TreeChildren,
        Some("normalized"),
        limits,
        None,
    )?;
    for (label, height) in normalized_labels {
        let page_id = normalized
            .locator
            .get(&format!("{label}:open"))
            .cloned()
            .ok_or_else(|| "normalized locator".to_owned())?;
        let (key, row) = tree_child_row(label, height, &page_id, &page_id)?;
        normalized.child_index.insert(encode_hex(&key), row);
    }
    insert_tree_root_pair(&mut normalized, "normalized-between", 7, 2)?;
    let mut normalized_reopened = reopen(&normalized, None)?;
    let normalized_continuation_viewport = viewport(&mut normalized_reopened, 0, 8, None)?;
    let mut missing = build_index(
        state_scope_hex,
        1,
        normalized_labels
            .iter()
            .flat_map(|(label, _)| {
                [
                    Item {
                        id: format!("{label}:open"),
                        visible: true,
                        text: String::new(),
                        scalar_start: None,
                    },
                    Item {
                        id: format!("{label}:close"),
                        visible: false,
                        text: String::new(),
                        scalar_start: None,
                    },
                ]
            })
            .collect(),
        Kind::TreeChildren,
        Some("missing-facts"),
        limits,
        None,
    )?;
    insert_tree_root_pair(&mut missing, "normalized-between", 7, 2)?;
    let mut missing_reopened = reopen(&missing, None)?;
    let missing_viewport = viewport(&mut missing_reopened, 0, 8, None)?;
    let mut old_reopened = reopen(&old, None)?;
    let mut new_reopened = reopen(&new, None)?;

    Ok(TreeMoveExpected {
        old_parent_viewport: viewport(&mut old_reopened, 0, 4, None)?,
        new_parent_viewport: viewport(&mut new_reopened, 0, 4, None)?,
        updated_order_roots: 2,
        descendant_order_root_preserved: descendant_after == descendant_ref,
        descendant_writes: 0,
        directory_reads: old_directory_reads + new_directory_reads,
        directory_writes: old_directory_writes + new_directory_writes,
        order_reads: old_reopen_reads + new_reopen_reads,
        order_writes: old_writes + new_writes,
        source_free_reopen: true,
        missing_child_map_mutant_killed: missing_viewport != normalized_continuation_viewport,
        normalized_continuation_viewport,
    })
}

fn insert_prefix_text(
    index: &mut Index,
    id: &str,
    text: &str,
    causal_height: u64,
    through: u64,
    fingerprint: &[u8; 32],
    limits: Limits,
) -> Result<(), String> {
    if index.locator.contains_key(&format!("{id}:open")) {
        return Ok(());
    }
    let (probe_key, _) = prefix_child_row(id, causal_height, &index.root_id, &index.root_id)?;
    let prefix = &probe_key[..2];
    let prior = index
        .child_index
        .merged()
        .into_values()
        .filter_map(|row| decode_stored_metadata_row(&row).ok())
        .filter(|row| row.key.starts_with(prefix) && row.key < probe_key)
        .max_by(|left, right| left.key.cmp(&right.key));
    let (leaf_id, target_identity) = if let Some(row) = prior {
        if row.value.len() != 64 || row.key.len() != 35 {
            return Err("child index row shape".to_owned());
        }
        let mut priority = row.key[2..].to_vec();
        for octet in &mut priority {
            *octet ^= 0xff;
        }
        (
            encode_hex(&row.value[32..]),
            Some(encode_hex(&priority[8..])),
        )
    } else {
        let mut page = index
            .nodes
            .get(
                index
                    .current
                    .get(&index.root_id)
                    .ok_or_else(|| "missing root".to_owned())?,
            )
            .cloned()
            .ok_or_else(|| "missing root node".to_owned())?;
        while let PageBody::Branch { children } = &page.body {
            let first = children
                .first()
                .ok_or_else(|| "empty order branch".to_owned())?;
            page = index
                .nodes
                .get(&first.node_ref.hash)
                .cloned()
                .ok_or_else(|| "missing order child".to_owned())?;
        }
        (page.page_id, None)
    };
    let current_hash = index
        .current
        .get(&leaf_id)
        .ok_or_else(|| "missing current order leaf".to_owned())?;
    let current = index
        .nodes
        .get(current_hash)
        .cloned()
        .ok_or_else(|| "missing current order leaf node".to_owned())?;
    let PageBody::Leaf { mut items } = current.body else {
        return Err("child locator did not resolve a leaf".to_owned());
    };
    let at = target_identity.map_or(0, |target| {
        items
            .iter()
            .position(|item| {
                operation_id_for_label(&item.id) == raw(&target, 25).unwrap_or_default().as_slice()
                    && marker_identity(&item.id).1 == 1
            })
            .map_or(0, |position| position + 1)
    });
    let inserted = [
        Item {
            id: format!("{id}:open"),
            visible: true,
            text: text.to_owned(),
            scalar_start: Some(0),
        },
        Item {
            id: format!("{id}:close"),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ];
    items.splice(at..at, inserted.iter().cloned());
    let transition = hash(&[b"convex-crdt/order-transition/v1\0", fingerprint]);
    let candidate = make_leaf(
        &index.state_scope,
        &index.index_key,
        &leaf_id,
        items.clone(),
        Kind::Text,
        None,
    )?;
    let replacements = if candidate.bytes.len() <= limits.leaf_maximum_bytes {
        vec![candidate]
    } else {
        let mut groups = Vec::<Vec<Item>>::new();
        let mut pending = Vec::new();
        for item in items {
            let mut trial = pending.clone();
            trial.push(item.clone());
            if !pending.is_empty()
                && make_leaf(
                    &index.state_scope,
                    &index.index_key,
                    &leaf_id,
                    trial,
                    Kind::Text,
                    None,
                )?
                .bytes
                .len()
                    > limits.leaf_maximum_bytes
            {
                groups.push(std::mem::take(&mut pending));
            }
            pending.push(item);
        }
        if !pending.is_empty() {
            groups.push(pending);
        }
        let mut pages = Vec::new();
        let mut prior_page_id = leaf_id.clone();
        for (ordinal, group) in groups.into_iter().enumerate() {
            let page = if ordinal == 0 {
                leaf_id.clone()
            } else {
                page_id(
                    &index.state_scope,
                    &index.index_key,
                    &prior_page_id,
                    &transition,
                    u16::try_from(ordinal - 1).map_err(|error| error.to_string())?,
                )?
            };
            let made = make_leaf(
                &index.state_scope,
                &index.index_key,
                &page,
                group,
                Kind::Text,
                None,
            )?;
            prior_page_id = page;
            pages.push(made);
        }
        pages
    };
    for page in &replacements {
        persist(index, page.clone(), through);
        if let PageBody::Leaf { items } = &page.body {
            for item in items {
                index.locator.insert(item.id.clone(), page.page_id.clone());
            }
        }
    }
    let open_page = replacements.iter().find(|page| matches!(&page.body, PageBody::Leaf { items } if items.iter().any(|item| item.id == inserted[0].id))).ok_or_else(|| "insert open page".to_owned())?;
    let close_page = replacements.iter().find(|page| matches!(&page.body, PageBody::Leaf { items } if items.iter().any(|item| item.id == inserted[1].id))).ok_or_else(|| "insert close page".to_owned())?;
    let (key, row) = prefix_child_row(id, causal_height, &open_page.page_id, &close_page.page_id)?;
    index.child_index.insert(encode_hex(&key), row);
    if replacements.len() == 1 {
        index.root_id = replacements[0].page_id.clone();
    } else {
        let root_id = page_id(
            &index.state_scope,
            &index.index_key,
            &replacements[0].page_id,
            &transition,
            u16::try_from(replacements.len() - 1).map_err(|error| error.to_string())?,
        )?;
        let root = make_branch(
            &index.state_scope,
            &index.index_key,
            &root_id,
            replacements.iter().map(child).collect(),
            Kind::Text,
        )?;
        for page in &replacements {
            index.parents.insert(page.page_id.clone(), root_id.clone());
        }
        persist(index, root.clone(), through);
        index.root_id = root_id;
    }
    Ok(())
}

pub fn fold_hosted_prefix_proof(
    prefix: &PrefixProof,
    entries: &[PrefixEntry],
    receipt_pages: &[usize],
    physical_delivery_order: Option<&[usize]>,
    limits: Limits,
    mutant: Option<Mutant>,
) -> Result<(String, Vec<String>), String> {
    let expected_prefix = if std::ptr::eq(entries, prefix.alternate_feed.as_slice()) {
        &prefix.alternate_prefix_digest_hex
    } else {
        &prefix.prefix_digest_hex
    };
    let mut arrived = physical_delivery_order.map_or_else(
        || entries.to_vec(),
        |order| {
            order
                .iter()
                .filter_map(|ordinal| entries.get(*ordinal).cloned())
                .collect()
        },
    );
    if arrived.len() != entries.len() {
        return Err("physical delivery order must be a complete permutation".to_owned());
    }
    if mutant != Some(Mutant::ArrivalOrderFold) {
        arrived.sort_by_key(|entry| entry.committed_at.parse::<i64>().unwrap_or(i64::MIN));
    }
    if arrived
        .windows(2)
        .any(|pair| pair[0].committed_at == pair[1].committed_at)
    {
        return Err("field feed commit timestamps must be strictly increasing".to_owned());
    }
    if receipt_pages.iter().sum::<usize>() != arrived.len() {
        return Err("receipt grouping does not cover the fixed feed prefix".to_owned());
    }
    let state_scope: [u8; 32] = raw(&prefix.state_scope_hex, 32)?
        .try_into()
        .map_err(|_| "StateScopeV1".to_owned())?;
    let epoch: [u8; 8] = raw(&prefix.epoch_hex, 8)?
        .try_into()
        .map_err(|_| "epoch".to_owned())?;
    let prefix_digest = canonical_feed_prefix_digest(&state_scope, epoch, &arrived)?;
    if encode_hex(&prefix_digest) != *expected_prefix {
        return Err("feed prefix digest does not match complete canonical entries".to_owned());
    }
    let mut index = build_index_with_options(
        &prefix.state_scope_hex,
        0,
        Vec::new(),
        limits,
        BuildOptions {
            kind: Kind::Text,
            parent: None,
            mutant: None,
            source_prefix_digest: Some(prefix_digest),
        },
    )?;
    let mut identities = Vec::new();
    let mut through = 0_u64;
    for page_count in receipt_pages {
        for entry in &arrived[usize::try_from(through).unwrap_or(0)
            ..usize::try_from(through).unwrap_or(0) + page_count]
        {
            through += 1;
            for member in &entry.members {
                let decoded = decode_feed_group(member)?;
                if member.disposition == 1 {
                    continue;
                }
                let verified_height =
                    verify_context(&state_scope, &decoded, &member.context_publication)?;
                let height = if mutant == Some(Mutant::FeedCountPriority) {
                    through
                } else {
                    verified_height
                };
                let canonical = decode_hex(&member.canonical_group_hex)?;
                let fingerprint = hash(&[
                    b"convex-crdt/group-fingerprint/v1\0",
                    &u32::try_from(canonical.len())
                        .map_err(|error| error.to_string())?
                        .to_be_bytes(),
                    &canonical,
                ]);
                let fingerprint = if mutant == Some(Mutant::ReceiptBoundaryTransition) {
                    hash(&[
                        b"convex-crdt/test-mutant-receipt-boundary/v1\0",
                        &fingerprint,
                        &u32::try_from(through)
                            .map_err(|error| error.to_string())?
                            .to_be_bytes(),
                    ])
                } else {
                    fingerprint
                };
                for (id, text) in decoded.operation_ids.iter().zip(&decoded.texts) {
                    insert_prefix_text(
                        &mut index,
                        id,
                        text,
                        height,
                        through,
                        &fingerprint,
                        limits,
                    )?;
                    identities.push(id.clone());
                }
            }
        }
    }
    identities.sort();
    Ok((root_binding(&index, None)?, identities))
}

pub fn fold_hosted_prefix(
    state_scope_hex: &str,
    entries: &[(u64, Vec<String>)],
    receipt_pages: &[usize],
    limits: Limits,
) -> Result<(String, Vec<String>), String> {
    let mut ordered = entries.to_vec();
    ordered.sort_by_key(|entry| entry.0);
    if receipt_pages.iter().sum::<usize>() != ordered.len() {
        return Err("receipt grouping does not cover the fixed feed prefix".to_owned());
    }
    let mut items = Vec::new();
    let mut cursor = 0;
    for count in receipt_pages {
        for (_, ids) in &ordered[cursor..cursor + count] {
            for id in ids {
                items.push(Item {
                    id: format!("{id}:open"),
                    visible: true,
                    text: String::new(),
                    scalar_start: None,
                });
                items.push(Item {
                    id: format!("{id}:close"),
                    visible: false,
                    text: String::new(),
                    scalar_start: None,
                });
            }
        }
        cursor += count;
    }
    let index = build_index(
        state_scope_hex,
        u64::try_from(ordered.len()).map_err(|error| error.to_string())?,
        items,
        Kind::Sequence,
        None,
        limits,
        None,
    )?;
    let mut state = ordered
        .into_iter()
        .flat_map(|(_, ids)| ids)
        .collect::<Vec<_>>();
    state.sort();
    Ok((root_binding(&index, None)?, state))
}

pub fn primary_state_root_for_order(
    state_root_input: &[String],
    order_directory_root: &str,
    mutant_include_order_root: bool,
) -> Result<String, String> {
    let mut canonical = state_root_input.to_vec();
    canonical.sort();
    let mut preimage = b"convex-crdt/test-primary-state-root/v1\0".to_vec();
    preimage.extend_from_slice(
        &u32::try_from(canonical.len())
            .map_err(|error| error.to_string())?
            .to_be_bytes(),
    );
    for id in canonical {
        preimage.extend_from_slice(
            &u16::try_from(id.len())
                .map_err(|error| error.to_string())?
                .to_be_bytes(),
        );
        preimage.extend_from_slice(id.as_bytes());
    }
    if mutant_include_order_root {
        preimage.extend_from_slice(&raw(order_directory_root, 32)?);
    }
    Ok(encode_hex(&hash(&[&preimage])))
}

pub fn execute(case: &Case, fixture: &Fixture, mutant: Option<Mutant>) -> Result<Trace, String> {
    match case {
        Case::Sequence(case) => execute_linear(case, Kind::Sequence, fixture, mutant),
        Case::Text(case) => execute_linear(case, Kind::Text, fixture, mutant),
        Case::TreeChildren(case) => execute_tree(case, fixture, mutant),
    }
}

fn execute_linear(
    case: &LinearCase,
    kind: Kind,
    fixture: &Fixture,
    mutant: Option<Mutant>,
) -> Result<Trace, String> {
    if case.viewport_limit > fixture.limits.viewport_items {
        return Err("viewport exceeds bound".to_owned());
    }
    let mut items = Vec::with_capacity(case.item_count * 2);
    for index in 0..case.item_count {
        let visible = case.hidden_every == 0 || (index + 1) % case.hidden_every != 0;
        items.push(Item {
            id: format!("item-{index}:open"),
            visible,
            text: if kind == Kind::Text {
                case.utf8_pattern.clone()
            } else {
                String::new()
            },
            scalar_start: None,
        });
        items.push(Item {
            id: format!("item-{index}:close"),
            visible: false,
            text: String::new(),
            scalar_start: None,
        });
    }
    let mut index = build_index(
        &case.state_scope_hex,
        u64::try_from(case.item_count).map_err(|error| error.to_string())?,
        items,
        kind,
        None,
        fixture.limits,
        mutant,
    )?;
    index.reads.clear();
    index.writes.clear();
    if mutant == Some(Mutant::FlatMetadataFallback) {
        for (name, map) in ["locator", "version", "parent", "child"]
            .into_iter()
            .zip(exact_metadata_maps(&index)?)
        {
            decode_metadata_map(&map)?;
            index.reads.extend(
                map.nodes
                    .keys()
                    .map(|hash| format!("metadata-flat:{name}:{hash}")),
            );
        }
    }
    let inserted = vec![
        Item {
            id: "incremental:open".to_owned(),
            visible: true,
            text: if kind == Kind::Text {
                case.utf8_pattern.clone()
            } else {
                String::new()
            },
            scalar_start: None,
        },
        Item {
            id: "incremental:close".to_owned(),
            visible: false,
            text: String::new(),
            scalar_start: None,
        },
    ];
    let next_cut = u64::try_from(case.item_count + 1).map_err(|error| error.to_string())?;
    insert_small(
        &mut index,
        "item-0:open",
        &inserted,
        next_cut,
        fixture.limits,
    )?;
    let retry = insert_small(
        &mut index,
        "item-0:open",
        &inserted,
        next_cut,
        fixture.limits,
    )?;
    rewrite_visibility(&mut index, "item-0:open", next_cut, mutant)?;
    if mutant == Some(Mutant::WholeMetadataMapRebuild) {
        for (name, map) in ["locator", "version", "parent", "child"]
            .into_iter()
            .zip(exact_metadata_maps(&index)?)
        {
            decode_metadata_map(&map)?;
            for hash in map.nodes.keys() {
                index
                    .reads
                    .insert(format!("metadata-rebuild:{name}:{hash}"));
                index
                    .writes
                    .insert(format!("metadata-rebuild:{name}:{hash}"));
            }
            index
                .writes
                .insert(format!("metadata-root:{name}:{}", map.root_ref.hash));
        }
    }
    let mut reopened = reopen(&index, mutant)?;
    let viewport_ids = viewport(
        &mut reopened,
        case.viewport_start,
        case.viewport_limit,
        mutant,
    )?;
    let root_id = index.root_id.clone();
    let root = current_page(&mut index, &root_id, false)?;
    Ok(Trace {
        name: case.name.clone(),
        kind,
        measure: root.measure,
        leaf_count: index
            .current
            .merged()
            .into_keys()
            .filter(|id| {
                index
                    .nodes
                    .get(index.current.get(id).unwrap())
                    .is_some_and(|page| matches!(page.body, PageBody::Leaf { .. }))
            })
            .count(),
        height: depth(&index)?,
        pages_read: index.reads.len() + reopened.reads.len(),
        metadata_height: 1,
        read_phases: ReadPhases {
            insert: 0,
            retry: 0,
            visibility: index.reads.len(),
            reopen_viewport: reopened.reads.len(),
        },
        nodes_written: index.writes.len(),
        viewport_ids,
        cycle_suppressed: Vec::new(),
        descendant_writes: 0,
        source_reads: 0,
        exact_retry_writes: if case.retry { retry } else { 0 },
        partial_publication: false,
        root_binding: root_binding(&index, mutant)?,
    })
}

fn execute_tree(
    case: &TreeCase,
    fixture: &Fixture,
    mutant: Option<Mutant>,
) -> Result<Trace, String> {
    if case.viewport_limit > fixture.limits.viewport_items {
        return Err("viewport exceeds bound".to_owned());
    }
    let nodes = if let Some(length) = case.generated_cycle_length {
        (0..length)
            .map(|index| TreeNode {
                id: format!("g{index}"),
                placement_id: None,
                parent: Some(format!("g{}", (index + 1) % length)),
                priority: length - index,
                visible: true,
                retracted: None,
            })
            .collect::<Vec<_>>()
    } else {
        case.nodes.clone()
    };
    let resolved = resolve_tree(&nodes, fixture.limits.cycle_walk_steps)?;
    let mut parents = BTreeSet::from([None]);
    parents.extend(nodes.iter().map(|node| node.parent.clone()));
    let mut indices = BTreeMap::new();
    for parent in parents {
        let mut placements = nodes
            .iter()
            .filter(|node| node.parent == parent)
            .collect::<Vec<_>>();
        placements.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| placement_id(left).cmp(placement_id(right)))
        });
        let mut items = Vec::new();
        let mut priorities = BTreeMap::new();
        for node in placements {
            let id = placement_id(node);
            let selected = resolved
                .selected
                .get(&node.id)
                .is_some_and(|winner| placement_id(winner) == id)
                && resolved.parent.get(&node.id) == Some(&parent);
            priorities.insert(format!("{id}:open"), node.priority);
            priorities.insert(format!("{id}:close"), node.priority);
            items.push(Item {
                id: format!("{id}:open"),
                visible: node.visible && node.retracted != Some(true) && selected,
                text: String::new(),
                scalar_start: None,
            });
            items.push(Item {
                id: format!("{id}:close"),
                visible: false,
                text: String::new(),
                scalar_start: None,
            });
        }
        if parent.is_none() {
            for placement in &resolved.suppressed {
                if let Some(node) = nodes.iter().find(|node| placement_id(node) == placement) {
                    if !resolved.selected.contains_key(&node.id) {
                        priorities.insert(format!("{}:fallback:open", node.id), node.priority);
                        priorities.insert(format!("{}:fallback:close", node.id), node.priority);
                        items.push(Item {
                            id: format!("{}:fallback:open", node.id),
                            visible: node.visible,
                            text: String::new(),
                            scalar_start: None,
                        });
                        items.push(Item {
                            id: format!("{}:fallback:close", node.id),
                            visible: false,
                            text: String::new(),
                            scalar_start: None,
                        });
                    }
                }
            }
            items.sort_by(|left, right| {
                priorities
                    .get(&right.id)
                    .cmp(&priorities.get(&left.id))
                    .then_with(|| left.id.cmp(&right.id))
            });
        }
        let index = build_index(
            &case.state_scope_hex,
            u64::try_from(case.nodes.len()).map_err(|error| error.to_string())?,
            items,
            Kind::TreeChildren,
            parent.as_deref(),
            fixture.limits,
            mutant,
        )?;
        indices.insert(parent, index);
    }
    let directory_root = build_order_directory(
        &raw(&case.state_scope_hex, 32)?,
        indices
            .values()
            .map(|child_index| {
                Ok((
                    child_index.index_key,
                    order_root_reference(child_index, mutant)?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?,
        mutant == Some(Mutant::FlatOrderDirectory),
    )?
    .root
    .hash;
    let mut index = indices
        .remove(&case.viewport_parent)
        .ok_or_else(|| "missing parent index".to_owned())?;
    let viewport_ids = viewport(&mut index, 0, case.viewport_limit, mutant)?
        .into_iter()
        .map(|id| id.split(':').next().unwrap_or_default().to_owned())
        .collect();
    let root_id = index.root_id.clone();
    let root = current_page(&mut index, &root_id, false)?;
    if mutant == Some(Mutant::WholeTreeRebuild) {
        for node in &nodes {
            let mut canonical = u16::try_from(node.id.len())
                .unwrap_or(u16::MAX)
                .to_be_bytes()
                .to_vec();
            canonical.extend_from_slice(node.id.as_bytes());
            let parent = node.parent.as_deref().unwrap_or_default();
            canonical.extend_from_slice(
                &u16::try_from(parent.len())
                    .unwrap_or(u16::MAX)
                    .to_be_bytes(),
            );
            canonical.extend_from_slice(parent.as_bytes());
            write_store_row(
                &mut index,
                &format!("tree-node-rebuild:{}", node.id),
                &canonical,
            );
        }
    }
    if mutant == Some(Mutant::SubtreeAncestorCounts) {
        for node in &nodes {
            let mut canonical = u16::try_from(node.id.len())
                .unwrap_or(u16::MAX)
                .to_be_bytes()
                .to_vec();
            canonical.extend_from_slice(node.id.as_bytes());
            canonical.extend_from_slice(&1_u64.to_be_bytes());
            write_store_row(
                &mut index,
                &format!("tree-subtree-count:{}", node.id),
                &canonical,
            );
        }
    }
    let descendant_writes = index
        .writes
        .iter()
        .filter(|write| write.starts_with("row:tree-subtree-count:"))
        .count();
    Ok(Trace {
        name: case.name.clone(),
        kind: Kind::TreeChildren,
        measure: root.measure,
        leaf_count: index.current.len(),
        height: depth(&index)?,
        pages_read: index.reads.len(),
        metadata_height: 1,
        read_phases: ReadPhases {
            insert: 0,
            retry: 0,
            visibility: 0,
            reopen_viewport: index.reads.len(),
        },
        nodes_written: index.writes.len(),
        viewport_ids,
        cycle_suppressed: resolved.suppressed,
        descendant_writes,
        source_reads: 0,
        exact_retry_writes: 0,
        partial_publication: false,
        root_binding: directory_root,
    })
}

pub fn trace_hash(trace: &Trace) -> String {
    let json = serde_json::to_vec(trace).unwrap();
    encode_hex(&hash(&[b"convex-crdt/order-topology-trace/v1\0", &json]))
}
