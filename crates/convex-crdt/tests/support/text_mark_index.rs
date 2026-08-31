use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Fixture {
    pub format: String,
    pub status: String,
    pub proof: String,
    pub limits: Limits,
    pub scope: Scope,
    pub order_index_root: NodeRef,
    pub anchor_locator_root: NodeRef,
    pub topology: Topology,
    pub candidates: Vec<Candidate>,
    pub viewport: Viewport,
    pub owner_activity_case: OwnerActivityCase,
    pub restore_reuse_case: RestoreReuseCase,
    pub split_probe: SplitProbe,
    pub transition_cases: Vec<TransitionCase>,
    pub overlay_probe: OverlayProbe,
    pub expected: Value,
    pub mutants: Vec<Mutant>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OverlayProbe {
    pub total_scalars: usize,
    pub rope_universe_scalars: usize,
    pub point_scalar: usize,
    pub page_records: usize,
    pub key_count: usize,
    pub first_page_count: usize,
    pub key_prefix: String,
    pub adversarial_keys: Vec<String>,
    pub wide_start: usize,
    pub wide_end: usize,
    pub initial_coverage_scalars: usize,
    pub later_insertions: usize,
    pub later_inserted_scalars: usize,
    pub adversarial_start: usize,
    pub adversarial_end: usize,
    pub expected: Value,
    pub mutants: Vec<OverlayMutant>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum OverlayMutant {
    SpanPerScalarRewrite,
    FullOverlayScan,
    StaleOverlaySummary,
    RestoreRebuild,
    FavorableAlignmentOnly,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Limits {
    pub target_page_bytes: usize,
    pub maximum_page_bytes: usize,
    pub records_per_page: usize,
    pub coverage_ranges_per_group: usize,
    pub expanding_candidates_per_gap: usize,
    pub viewport_scalars: usize,
    pub viewport_runs: usize,
    pub decoded_bytes_per_viewport: usize,
    pub pages_written_per_push: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Scope {
    pub lineage: Lineage,
    pub epoch: String,
    pub container_id_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Lineage {
    Final {
        table: String,
        #[serde(rename = "hostedRowId")]
        hosted_row_id: String,
        field: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NodeRef {
    pub family: String,
    pub codec: u16,
    pub canonical_length: usize,
    pub root_hash: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Topology {
    pub base_operation_id_hex: String,
    pub base_scalar_count: usize,
    pub insertions: Vec<Insertion>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Insertion {
    pub operation_id_hex: String,
    pub scalar_count: usize,
    pub left_scalar_id_hex: String,
    pub right_scalar_id_hex: String,
    pub author_context_clock: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Candidate {
    pub operation_id_hex: String,
    pub author_context_clock: BTreeMap<String, String>,
    pub priority_key_hex: String,
    pub kind: MarkKind,
    pub key: String,
    pub value_hex: Option<String>,
    pub start_boundary: Boundary,
    pub end_boundary: Boundary,
    pub affinity: Affinity,
    pub initial_coverage: Vec<Range>,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MarkKind {
    Assign,
    Retract,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Boundary {
    pub left_scalar_id_hex: String,
    pub right_scalar_id_hex: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AffinityValue {
    Fixed,
    Expand,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Affinity {
    pub start: AffinityValue,
    pub end: AffinityValue,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Range {
    pub operation_id_hex: String,
    pub start_offset: u16,
    pub end_offset: u16,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Viewport {
    pub start_scalar_id_hex: String,
    pub scalar_count: usize,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OwnerActivityCase {
    pub path_depth: usize,
    pub inactive_at_depth: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreReuseCase {
    pub source_epoch: String,
    pub restored_epoch: String,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SplitProbe {
    pub records: usize,
    pub payload_bytes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum TransitionCase {
    Visibility {
        name: String,
        #[serde(rename = "candidateIdHex")]
        candidate_id_hex: String,
        #[serde(rename = "beforeVisible")]
        before_visible: bool,
    },
    Insertion {
        name: String,
        #[serde(rename = "insertionOperationIdHex")]
        insertion_operation_id_hex: String,
        #[serde(rename = "beforeOrderIndexRoot")]
        before_order_index_root: NodeRef,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Mutant {
    PerScalarExpansion,
    FullScan,
    StaleRankEndSummary,
    MissingBoundaryAffinity,
    HiddenWinnerRetained,
    CallerMetrics,
    PartialWrites,
    WholeIndexRebuild,
    DescendantActivityRewrite,
}

#[derive(Clone)]
struct Coverage {
    operation_id_hex: String,
    start_offset: u16,
    end_offset: u16,
    candidate: usize,
    source: u8,
}

#[derive(Clone)]
struct Winner {
    operation_id_hex: String,
    start_offset: u16,
    end_offset: u16,
    candidate_id_hex: String,
    priority_key_hex: String,
    kind: MarkKind,
    key: String,
    value_hex: Option<String>,
}

#[derive(Clone)]
struct Record {
    route: [u8; 32],
    payload: Vec<u8>,
}

#[derive(Clone)]
struct Page {
    prefix_bits: usize,
    prefix: Vec<u8>,
    records: usize,
    bytes: Vec<u8>,
    node_ref: NodeRef,
}

#[derive(Clone)]
struct TreeNode {
    kind: u8,
    prefix_bits: usize,
    prefix: Vec<u8>,
    bytes: Vec<u8>,
    node_ref: NodeRef,
    refs: Vec<NodeRef>,
}

#[derive(Clone)]
struct Tree {
    root: NodeRef,
    nodes: Vec<TreeNode>,
}

#[derive(Clone)]
struct Built {
    ordered_scalars: Vec<String>,
    coverage: Vec<Coverage>,
    history: Vec<Record>,
    projection: Vec<Record>,
    boundaries: Vec<Record>,
    history_pages: Vec<Page>,
    projection_pages: Vec<Page>,
    boundary_pages: Vec<Page>,
    history_tree: Tree,
    projection_tree: Tree,
    boundary_tree: Tree,
    root_bytes: Vec<u8>,
    root: NodeRef,
}

fn bytes(value: &str) -> Result<Vec<u8>, String> {
    if !value.len().is_multiple_of(2) {
        return Err("odd hex length".into());
    }
    (0..value.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&value[index..index + 2], 16).map_err(|error| error.to_string())
        })
        .collect()
}

fn hex(value: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(value.len() * 2);
    for byte in value {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
    }
    digest.finalize().into()
}

fn put_u16(output: &mut Vec<u8>, value: usize) {
    output.extend_from_slice(&(value as u16).to_be_bytes());
}

fn put_u32(output: &mut Vec<u8>, value: usize) {
    output.extend_from_slice(&(value as u32).to_be_bytes());
}

fn put_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_be_bytes());
}

fn put_var(output: &mut Vec<u8>, mut value: usize) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        output.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn lineage_key(lineage: &Lineage) -> [u8; 32] {
    let Lineage::Final {
        table,
        hosted_row_id,
        field,
    } = lineage;
    let mut body = Vec::new();
    for value in [table, hosted_row_id, field] {
        put_u32(&mut body, value.len());
        body.extend_from_slice(value.as_bytes());
    }
    hash(&[
        b"convex-crdt/field-lineage-key/v1\0",
        &[0],
        &(body.len() as u32).to_be_bytes(),
        &body,
    ])
}

fn state_scope(fixture: &Fixture) -> Vec<u8> {
    // Physical normalized state belongs to the lineage, not the epoch-bearing
    // causal scope. Restore therefore reuses exact source pages and roots.
    lineage_key(&fixture.scope.lineage).to_vec()
}

fn family_tag(family: &str) -> Result<u8, String> {
    match family {
        "directory" => Ok(2),
        "text" => Ok(12),
        _ => Err("unknown node family".into()),
    }
}

fn node_ref(family: &str, canonical: &[u8]) -> Result<NodeRef, String> {
    let tag = [family_tag(family)?];
    let codec = 1_u16.to_be_bytes();
    let length = (canonical.len() as u32).to_be_bytes();
    Ok(NodeRef {
        family: family.into(),
        codec: 1,
        canonical_length: canonical.len(),
        root_hash: hex(&hash(&[
            b"convex-crdt/node-content/v1\0",
            &tag,
            &codec,
            &length,
            canonical,
        ])),
    })
}

fn encode_ref(output: &mut Vec<u8>, value: &NodeRef) -> Result<(), String> {
    output.push(family_tag(&value.family)?);
    put_u16(output, value.codec.into());
    put_u32(output, value.canonical_length);
    output.extend(bytes(&value.root_hash)?);
    Ok(())
}

fn scalar_id(operation: &str, offset: usize) -> String {
    format!("{operation}{offset:04x}")
}

fn topology(fixture: &Fixture) -> Result<Vec<String>, String> {
    let mut scalars = (0..fixture.topology.base_scalar_count)
        .map(|offset| scalar_id(&fixture.topology.base_operation_id_hex, offset))
        .collect::<Vec<_>>();
    for insertion in &fixture.topology.insertions {
        let left = scalars
            .iter()
            .position(|id| id == &insertion.left_scalar_id_hex)
            .ok_or_else(|| "left insertion anchor missing".to_string())?;
        let right = scalars
            .iter()
            .position(|id| id == &insertion.right_scalar_id_hex)
            .ok_or_else(|| "right insertion anchor missing".to_string())?;
        if left >= right {
            return Err("insertion anchors reversed".into());
        }
        let inserted = (0..insertion.scalar_count)
            .map(|offset| scalar_id(&insertion.operation_id_hex, offset));
        let insertion_point = left + 1;
        scalars.splice(insertion_point..insertion_point, inserted);
    }
    Ok(scalars)
}

fn clock_contains(clock: &BTreeMap<String, String>, operation_id: &str) -> Result<bool, String> {
    let actor = &operation_id[..32];
    let counter =
        u64::from_str_radix(&operation_id[32..48], 16).map_err(|error| error.to_string())?;
    let through = clock.get(actor).map_or(Ok(0), |value| {
        value.parse::<u64>().map_err(|error| error.to_string())
    })?;
    Ok(through >= counter)
}

fn gap_key(left: &str, right: &str) -> String {
    format!("{left}\0{right}")
}

#[allow(
    clippy::too_many_lines,
    reason = "the independent interval oracle keeps the complete affinity matrix visible"
)]
fn coverage(fixture: &Fixture, mutant: Option<Mutant>) -> Result<Vec<Coverage>, String> {
    let mut output = Vec::new();
    for (candidate_index, candidate) in fixture.candidates.iter().enumerate() {
        if candidate.initial_coverage.len() > fixture.limits.coverage_ranges_per_group {
            return Err("coverage range bound".into());
        }
        output.extend(candidate.initial_coverage.iter().map(|range| Coverage {
            operation_id_hex: range.operation_id_hex.clone(),
            start_offset: range.start_offset,
            end_offset: range.end_offset,
            candidate: candidate_index,
            source: 0,
        }));
        if mutant == Some(Mutant::MissingBoundaryAffinity) {
            continue;
        }
        let mut covered = HashSet::<String>::new();
        for range in &candidate.initial_coverage {
            covered.extend(
                (range.start_offset..=range.end_offset)
                    .map(|offset| scalar_id(&range.operation_id_hex, usize::from(offset))),
            );
        }
        let mut start_gaps = HashSet::from([gap_key(
            &candidate.start_boundary.left_scalar_id_hex,
            &candidate.start_boundary.right_scalar_id_hex,
        )]);
        let mut end_gaps = HashSet::from([gap_key(
            &candidate.end_boundary.left_scalar_id_hex,
            &candidate.end_boundary.right_scalar_id_hex,
        )]);
        let pending = fixture
            .topology
            .insertions
            .iter()
            .filter_map(|insertion| {
                match clock_contains(&candidate.author_context_clock, &insertion.operation_id_hex) {
                    Ok(false) => Some(Ok(insertion)),
                    Ok(true) => None,
                    Err(error) => Some(Err(error)),
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut included = 0;
        let mut progress = true;
        while progress {
            progress = false;
            for insertion in &pending {
                if covered.contains(&scalar_id(&insertion.operation_id_hex, 0)) {
                    continue;
                }
                let key = gap_key(
                    &insertion.left_scalar_id_hex,
                    &insertion.right_scalar_id_hex,
                );
                let left_covered = covered.contains(&insertion.left_scalar_id_hex);
                let right_covered = covered.contains(&insertion.right_scalar_id_hex);
                let interior = left_covered && right_covered;
                let at_start = candidate.affinity.start == AffinityValue::Expand
                    && !left_covered
                    && right_covered
                    && start_gaps.contains(&key);
                let at_end = candidate.affinity.end == AffinityValue::Expand
                    && left_covered
                    && !right_covered
                    && end_gaps.contains(&key);
                if !interior && !at_start && !at_end {
                    continue;
                }
                let later =
                    clock_contains(&insertion.author_context_clock, &candidate.operation_id_hex)?;
                let source = match (interior, later) {
                    (true, true) => 1,
                    (true, false) => 2,
                    (false, true) => 3,
                    (false, false) => 4,
                };
                if mutant == Some(Mutant::PerScalarExpansion) {
                    output.extend((0..insertion.scalar_count).map(|offset| Coverage {
                        operation_id_hex: insertion.operation_id_hex.clone(),
                        start_offset: offset as u16,
                        end_offset: offset as u16,
                        candidate: candidate_index,
                        source,
                    }));
                } else {
                    output.push(Coverage {
                        operation_id_hex: insertion.operation_id_hex.clone(),
                        start_offset: 0,
                        end_offset: (insertion.scalar_count - 1) as u16,
                        candidate: candidate_index,
                        source,
                    });
                }
                included += 1;
                if included > fixture.limits.expanding_candidates_per_gap {
                    return Err("expanding candidate bound".into());
                }
                covered.extend(
                    (0..insertion.scalar_count)
                        .map(|offset| scalar_id(&insertion.operation_id_hex, offset)),
                );
                if at_start {
                    start_gaps.insert(gap_key(
                        &insertion.left_scalar_id_hex,
                        &scalar_id(&insertion.operation_id_hex, 0),
                    ));
                }
                if at_end {
                    end_gaps.insert(gap_key(
                        &scalar_id(&insertion.operation_id_hex, insertion.scalar_count - 1),
                        &insertion.right_scalar_id_hex,
                    ));
                }
                progress = true;
            }
        }
    }
    Ok(output)
}

fn winners(fixture: &Fixture, values: &[Coverage], mutant: Option<Mutant>) -> Vec<Winner> {
    let mut groups = BTreeMap::<(&str, &str), Vec<&Coverage>>::new();
    for value in values {
        groups
            .entry((
                &value.operation_id_hex,
                &fixture.candidates[value.candidate].key,
            ))
            .or_default()
            .push(value);
    }
    let mut output = Vec::<Winner>::new();
    for ((operation, key), group) in groups {
        let points = group
            .iter()
            .flat_map(|value| {
                [
                    u32::from(value.start_offset),
                    u32::from(value.end_offset) + 1,
                ]
            })
            .collect::<BTreeSet<_>>();
        for (start, end) in points.iter().zip(points.iter().skip(1)) {
            let mut active = group
                .iter()
                .filter(|value| {
                    u32::from(value.start_offset) <= *start
                        && u32::from(value.end_offset) + 1 >= *end
                        && (mutant == Some(Mutant::HiddenWinnerRetained)
                            || fixture.candidates[value.candidate].visible)
                })
                .collect::<Vec<_>>();
            active.sort_by(|left, right| {
                fixture.candidates[right.candidate]
                    .priority_key_hex
                    .cmp(&fixture.candidates[left.candidate].priority_key_hex)
            });
            let Some(value) = active.first() else {
                continue;
            };
            let candidate = &fixture.candidates[value.candidate];
            let next = Winner {
                operation_id_hex: operation.into(),
                start_offset: *start as u16,
                end_offset: (*end - 1) as u16,
                candidate_id_hex: candidate.operation_id_hex.clone(),
                priority_key_hex: candidate.priority_key_hex.clone(),
                kind: candidate.kind,
                key: key.into(),
                value_hex: candidate.value_hex.clone(),
            };
            if let Some(prior) = output.last_mut() {
                if prior.operation_id_hex == next.operation_id_hex
                    && prior.key == next.key
                    && prior.candidate_id_hex == next.candidate_id_hex
                    && prior.end_offset + 1 == next.start_offset
                {
                    prior.end_offset = next.end_offset;
                    continue;
                }
            }
            output.push(next);
        }
    }
    output
}

fn history_records(fixture: &Fixture, values: &[Coverage]) -> Result<Vec<Record>, String> {
    values
        .iter()
        .map(|value| {
            let candidate = &fixture.candidates[value.candidate];
            let candidate_id = bytes(&candidate.operation_id_hex)?;
            let covered_id = bytes(&value.operation_id_hex)?;
            let priority = bytes(&candidate.priority_key_hex)?;
            let mut payload = Vec::new();
            payload.extend_from_slice(&candidate_id);
            payload.extend_from_slice(&priority);
            payload.push(u8::from(candidate.kind == MarkKind::Retract));
            put_var(&mut payload, candidate.key.len());
            payload.extend_from_slice(candidate.key.as_bytes());
            if candidate.kind == MarkKind::Assign {
                let encoded_value = bytes(
                    candidate
                        .value_hex
                        .as_deref()
                        .ok_or_else(|| "assign mark value absent".to_string())?,
                )?;
                put_var(&mut payload, encoded_value.len());
                payload.extend_from_slice(&encoded_value);
            }
            payload.extend_from_slice(&covered_id);
            put_u16(&mut payload, value.start_offset.into());
            put_u16(&mut payload, value.end_offset.into());
            payload.push(
                (u8::from(candidate.affinity.start == AffinityValue::Expand) * 2)
                    | u8::from(candidate.affinity.end == AffinityValue::Expand),
            );
            payload.push(u8::from(!candidate.visible));
            payload.push(value.source);
            let start = value.start_offset.to_be_bytes();
            Ok(Record {
                route: hash(&[
                    b"convex-crdt/text-mark-history-route/v1\0",
                    &candidate_id,
                    &covered_id,
                    &start,
                ]),
                payload,
            })
        })
        .collect()
}

fn projection_records(values: &[Winner]) -> Result<Vec<Record>, String> {
    values
        .iter()
        .map(|value| {
            let operation = bytes(&value.operation_id_hex)?;
            let mut payload = operation.clone();
            put_u16(&mut payload, value.start_offset.into());
            put_u16(&mut payload, value.end_offset.into());
            put_var(&mut payload, value.key.len());
            payload.extend_from_slice(value.key.as_bytes());
            payload.extend(bytes(&value.candidate_id_hex)?);
            payload.extend(bytes(&value.priority_key_hex)?);
            payload.push(u8::from(value.kind == MarkKind::Retract));
            if value.kind == MarkKind::Assign {
                let encoded_value = bytes(
                    value
                        .value_hex
                        .as_deref()
                        .ok_or_else(|| "assign winner value absent".to_string())?,
                )?;
                put_var(&mut payload, encoded_value.len());
                payload.extend(encoded_value);
            }
            Ok(Record {
                route: hash(&[b"convex-crdt/text-mark-run-route/v1\0", &operation]),
                payload,
            })
        })
        .collect()
}

fn boundary_records(fixture: &Fixture) -> Result<Vec<Record>, String> {
    let mut output = Vec::new();
    for candidate in &fixture.candidates {
        for (tag, boundary, expands) in [
            (
                0,
                &candidate.start_boundary,
                candidate.affinity.start == AffinityValue::Expand,
            ),
            (
                1,
                &candidate.end_boundary,
                candidate.affinity.end == AffinityValue::Expand,
            ),
        ] {
            if !expands {
                continue;
            }
            let left = bytes(&boundary.left_scalar_id_hex)?;
            let right = bytes(&boundary.right_scalar_id_hex)?;
            let mut payload = bytes(&candidate.operation_id_hex)?;
            payload.push(tag);
            payload.extend_from_slice(&left);
            payload.extend_from_slice(&right);
            output.push(Record {
                route: hash(&[b"convex-crdt/text-mark-gap-route/v1\0", &left, &right]),
                payload,
            });
        }
    }
    Ok(output)
}

fn bit(value: &[u8], depth: usize) -> u8 {
    (value[depth / 8] >> (7 - depth % 8)) & 1
}

fn prefix(value: &[u8], bits: usize) -> Vec<u8> {
    let mut output = value[..bits.div_ceil(8)].to_vec();
    if !bits.is_multiple_of(8) {
        let last = output.len() - 1;
        output[last] &= 0xff << (8 - bits % 8);
    }
    output
}

fn frame(record: &Record) -> Vec<u8> {
    let mut body = record.route.to_vec();
    put_var(&mut body, record.payload.len());
    body.extend_from_slice(&record.payload);
    let mut output = Vec::new();
    put_var(&mut output, body.len());
    output.extend(body);
    output
}

fn page_bytes(
    fixture: &Fixture,
    kind: u8,
    depth: usize,
    records: &[Record],
) -> Result<Vec<u8>, String> {
    let frames = records.iter().map(frame).collect::<Vec<_>>();
    let mut offsets = Vec::with_capacity(frames.len());
    let mut at = 0;
    for value in &frames {
        offsets.push(at);
        at += value.len();
    }
    let mut output = b"convex-crdt/text-mark-page/v1\0".to_vec();
    output.extend(state_scope(fixture));
    output.extend(bytes(&fixture.scope.container_id_hex)?);
    output.push(kind);
    put_u16(&mut output, depth);
    output.extend(prefix(&records[0].route, depth));
    put_var(&mut output, records.len());
    for (record, offset) in records.iter().zip(offsets) {
        output.extend_from_slice(&record.route);
        put_u32(&mut output, offset);
    }
    output.extend(frames.into_iter().flatten());
    Ok(output)
}

fn partition(
    fixture: &Fixture,
    kind: u8,
    records: &[Record],
    depth: usize,
) -> Result<Vec<Page>, String> {
    if records.is_empty() {
        return Err("empty mark family".into());
    }
    let mut ordered = records.to_vec();
    ordered.sort_by(|left, right| {
        left.route
            .cmp(&right.route)
            .then(left.payload.cmp(&right.payload))
    });
    let canonical = page_bytes(fixture, kind, depth, &ordered)?;
    if canonical.len() <= fixture.limits.target_page_bytes || ordered.len() == 1 {
        if canonical.len() > fixture.limits.maximum_page_bytes
            || ordered.len() > fixture.limits.records_per_page
        {
            return Err("mark page hard bound".into());
        }
        return Ok(vec![Page {
            prefix_bits: depth,
            prefix: prefix(&ordered[0].route, depth),
            records: ordered.len(),
            node_ref: node_ref("text", &canonical)?,
            bytes: canonical,
        }]);
    }
    let (left, right): (Vec<_>, Vec<_>) = ordered
        .into_iter()
        .partition(|record| bit(&record.route, depth) == 0);
    if left.is_empty() || right.is_empty() {
        return partition(fixture, kind, &[left, right].concat(), depth + 1);
    }
    let mut pages = partition(fixture, kind, &left, depth + 1)?;
    pages.extend(partition(fixture, kind, &right, depth + 1)?);
    Ok(pages)
}

fn padded(page: &Page) -> [u8; 32] {
    let mut output = [0; 32];
    output[..page.prefix.len()].copy_from_slice(&page.prefix);
    output
}

fn common_prefix(pages: &[Page]) -> usize {
    let first = padded(&pages[0]);
    let last = padded(&pages[pages.len() - 1]);
    let limit = pages.iter().map(|page| page.prefix_bits).min().unwrap_or(0);
    (0..limit)
        .take_while(|depth| bit(&first, *depth) == bit(&last, *depth))
        .count()
}

fn tree_bytes(
    fixture: &Fixture,
    page_kind: u8,
    kind: u8,
    depth: usize,
    route_prefix: &[u8],
    records: usize,
    refs: &[NodeRef],
) -> Result<Vec<u8>, String> {
    let mut output = b"convex-crdt/text-mark-tree/v1\0".to_vec();
    output.extend(state_scope(fixture));
    output.extend(bytes(&fixture.scope.container_id_hex)?);
    output.push(page_kind);
    output.push(kind);
    put_u16(&mut output, depth);
    output.extend_from_slice(route_prefix);
    put_var(&mut output, records);
    for node_ref in refs {
        encode_ref(&mut output, node_ref)?;
    }
    Ok(output)
}

fn build_tree(fixture: &Fixture, page_kind: u8, pages: &[Page]) -> Result<Tree, String> {
    if pages.len() == 1 {
        let page = &pages[0];
        let refs = vec![page.node_ref.clone()];
        let canonical = tree_bytes(
            fixture,
            page_kind,
            0,
            page.prefix_bits,
            &page.prefix,
            page.records,
            &refs,
        )?;
        let node = TreeNode {
            kind: 0,
            prefix_bits: page.prefix_bits,
            prefix: page.prefix.clone(),
            node_ref: node_ref("directory", &canonical)?,
            bytes: canonical,
            refs,
        };
        return Ok(Tree {
            root: node.node_ref.clone(),
            nodes: vec![node],
        });
    }
    let depth = common_prefix(pages);
    let (left_pages, right_pages): (Vec<_>, Vec<_>) = pages
        .iter()
        .cloned()
        .partition(|page| bit(&padded(page), depth) == 0);
    if left_pages.is_empty() || right_pages.is_empty() {
        return Err("noncanonical mark branch".into());
    }
    let mut left = build_tree(fixture, page_kind, &left_pages)?;
    let right = build_tree(fixture, page_kind, &right_pages)?;
    let refs = vec![left.root.clone(), right.root.clone()];
    let records = pages.iter().map(|page| page.records).sum();
    let route_prefix = prefix(&padded(&pages[0]), depth);
    let canonical = tree_bytes(fixture, page_kind, 1, depth, &route_prefix, records, &refs)?;
    let node = TreeNode {
        kind: 1,
        prefix_bits: depth,
        prefix: route_prefix,
        node_ref: node_ref("directory", &canonical)?,
        bytes: canonical,
        refs,
    };
    left.nodes.extend(right.nodes);
    left.nodes.push(node.clone());
    Ok(Tree {
        root: node.node_ref,
        nodes: left.nodes,
    })
}

fn build(fixture: &Fixture, mutant: Option<Mutant>) -> Result<Built, String> {
    let ordered_scalars = topology(fixture)?;
    let coverage = coverage(fixture, mutant)?;
    let winners = winners(fixture, &coverage, mutant);
    let history = history_records(fixture, &coverage)?;
    let projection = projection_records(&winners)?;
    let boundaries = boundary_records(fixture)?;
    let history_pages = partition(fixture, 0, &history, 0)?;
    let projection_pages = partition(fixture, 1, &projection, 0)?;
    let boundary_pages = partition(fixture, 2, &boundaries, 0)?;
    let history_tree = build_tree(fixture, 0, &history_pages)?;
    let projection_tree = build_tree(fixture, 1, &projection_pages)?;
    let boundary_tree = build_tree(fixture, 2, &boundary_pages)?;
    let mut root_bytes = b"convex-crdt/text-mark-index-root/v1\0".to_vec();
    root_bytes.extend(state_scope(fixture));
    root_bytes.extend(bytes(&fixture.scope.container_id_hex)?);
    for node in [
        &fixture.order_index_root,
        &fixture.anchor_locator_root,
        &history_tree.root,
        &projection_tree.root,
    ] {
        encode_ref(&mut root_bytes, node)?;
    }
    if mutant != Some(Mutant::PartialWrites) {
        encode_ref(&mut root_bytes, &boundary_tree.root)?;
    }
    if mutant == Some(Mutant::StaleRankEndSummary) {
        let start = ordered_scalars
            .iter()
            .position(|scalar| scalar == "010101010101010101010101010101010000000000000001001388")
            .ok_or_else(|| "viewport start absent".to_string())?;
        put_u64(&mut root_bytes, start as u64);
    }
    Ok(Built {
        ordered_scalars,
        coverage,
        history,
        projection,
        boundaries,
        history_pages,
        projection_pages,
        boundary_pages,
        history_tree,
        projection_tree,
        boundary_tree,
        root: node_ref("directory", &root_bytes)?,
        root_bytes,
    })
}

fn read_var(bytes: &[u8], offset: &mut usize) -> Result<usize, String> {
    let mut value = 0;
    for shift in 0..5 {
        let byte = *bytes
            .get(*offset)
            .ok_or_else(|| "truncated varint".to_string())?;
        *offset += 1;
        value += usize::from(byte & 0x7f) << (shift * 7);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("varint overflow".into())
}

fn take_at<'a>(bytes: &'a [u8], offset: &mut usize, length: usize) -> Result<&'a [u8], String> {
    let end = offset
        .checked_add(length)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| "truncated mark bytes".to_string())?;
    let value = &bytes[*offset..end];
    *offset = end;
    Ok(value)
}

fn decode_projection(page: &Page, wanted: &[u8; 32]) -> Result<Vec<Winner>, String> {
    let domain = b"convex-crdt/text-mark-page/v1\0";
    let mut at = domain.len() + 32 + 25;
    if take_at(&page.bytes, &mut at, 1)? != [1] {
        return Err("wrong projection page".into());
    }
    let bits = usize::from(u16::from_be_bytes(
        take_at(&page.bytes, &mut at, 2)?
            .try_into()
            .map_err(|_| "bits")?,
    ));
    take_at(&page.bytes, &mut at, bits.div_ceil(8))?;
    let count = read_var(&page.bytes, &mut at)?;
    let mut index = Vec::with_capacity(count);
    for _ in 0..count {
        let route: [u8; 32] = take_at(&page.bytes, &mut at, 32)?
            .try_into()
            .map_err(|_| "route")?;
        let offset = usize::try_from(u32::from_be_bytes(
            take_at(&page.bytes, &mut at, 4)?
                .try_into()
                .map_err(|_| "offset")?,
        ))
        .map_err(|_| "offset overflow")?;
        index.push((route, offset));
    }
    let frames_start = at;
    let mut output = Vec::new();
    for (route, relative) in index.into_iter().filter(|(route, _)| route == wanted) {
        let mut frame_at = frames_start
            .checked_add(relative)
            .filter(|value| *value <= page.bytes.len())
            .ok_or_else(|| "projection frame offset".to_string())?;
        let body_len = read_var(&page.bytes, &mut frame_at)?;
        let body_end = frame_at
            .checked_add(body_len)
            .filter(|value| *value <= page.bytes.len())
            .ok_or_else(|| "truncated projection frame".to_string())?;
        if take_at(&page.bytes, &mut frame_at, 32)? != route {
            return Err("page index route mismatch".into());
        }
        let payload_len = read_var(&page.bytes, &mut frame_at)?;
        let payload = take_at(&page.bytes, &mut frame_at, payload_len)?;
        if frame_at != body_end {
            return Err("projection frame length mismatch".into());
        }
        let mut payload_at = 0;
        let operation_id_hex = hex(take_at(payload, &mut payload_at, 25)?);
        let start_offset = u16::from_be_bytes(
            take_at(payload, &mut payload_at, 2)?
                .try_into()
                .map_err(|_| "start")?,
        );
        let end_offset = u16::from_be_bytes(
            take_at(payload, &mut payload_at, 2)?
                .try_into()
                .map_err(|_| "end")?,
        );
        let key_len = read_var(payload, &mut payload_at)?;
        let key = String::from_utf8(take_at(payload, &mut payload_at, key_len)?.to_vec())
            .map_err(|error| error.to_string())?;
        let candidate_id_hex = hex(take_at(payload, &mut payload_at, 25)?);
        let priority_key_hex = hex(take_at(payload, &mut payload_at, 33)?);
        let kind = match take_at(payload, &mut payload_at, 1)?.first() {
            Some(0) => MarkKind::Assign,
            Some(1) => MarkKind::Retract,
            _ => return Err("unknown mark candidate kind".into()),
        };
        let value_hex = if kind == MarkKind::Assign {
            let value_len = read_var(payload, &mut payload_at)?;
            Some(hex(take_at(payload, &mut payload_at, value_len)?))
        } else {
            None
        };
        if payload_at != payload.len() {
            return Err("trailing text-mark projection payload".into());
        }
        output.push(Winner {
            operation_id_hex,
            start_offset,
            end_offset,
            candidate_id_hex,
            priority_key_hex,
            kind,
            key,
            value_hex,
        });
    }
    Ok(output)
}

fn decode_every_page_record(
    fixture: &Fixture,
    page: &Page,
    expected_kind: u8,
) -> Result<usize, String> {
    let domain = b"convex-crdt/text-mark-page/v1\0";
    let mut at = 0;
    if take_at(&page.bytes, &mut at, domain.len())? != domain
        || take_at(&page.bytes, &mut at, 32)? != state_scope(fixture)
        || take_at(&page.bytes, &mut at, 25)? != bytes(&fixture.scope.container_id_hex)?
        || take_at(&page.bytes, &mut at, 1)? != [expected_kind]
    {
        return Err("wrong text-mark page prelude".into());
    }
    let prefix_bits = usize::from(u16::from_be_bytes(
        take_at(&page.bytes, &mut at, 2)?
            .try_into()
            .map_err(|_| "page prefix bits")?,
    ));
    take_at(&page.bytes, &mut at, prefix_bits.div_ceil(8))?;
    let count = read_var(&page.bytes, &mut at)?;
    let mut index = Vec::with_capacity(count);
    for _ in 0..count {
        let route = take_at(&page.bytes, &mut at, 32)?.to_vec();
        let offset = usize::try_from(u32::from_be_bytes(
            take_at(&page.bytes, &mut at, 4)?
                .try_into()
                .map_err(|_| "page frame offset")?,
        ))
        .map_err(|_| "page frame offset overflow")?;
        index.push((route, offset));
    }
    let frames_start = at;
    for (route, offset) in index {
        let mut frame_at = frames_start
            .checked_add(offset)
            .filter(|value| *value <= page.bytes.len())
            .ok_or_else(|| "text-mark frame offset".to_owned())?;
        let body_length = read_var(&page.bytes, &mut frame_at)?;
        let body = take_at(&page.bytes, &mut frame_at, body_length)?;
        let mut body_at = 0;
        if take_at(body, &mut body_at, 32)? != route {
            return Err("text-mark page index/frame route mismatch".into());
        }
        let payload_length = read_var(body, &mut body_at)?;
        take_at(body, &mut body_at, payload_length)?;
        if body_at != body.len() {
            return Err("trailing text-mark page frame".into());
        }
    }
    Ok(count)
}

fn select_page<'a>(
    route: &[u8; 32],
    tree: &'a Tree,
    pages: &'a [Page],
) -> Result<(&'a Page, Vec<&'a TreeNode>), String> {
    let by_hash = tree
        .nodes
        .iter()
        .map(|node| (node.node_ref.root_hash.as_str(), node))
        .collect::<HashMap<_, _>>();
    let mut current = &tree.root;
    let mut selected = Vec::new();
    loop {
        let node = by_hash
            .get(current.root_hash.as_str())
            .ok_or_else(|| "tree node absent".to_string())?;
        if prefix(route, node.prefix_bits) != node.prefix {
            return Err("route prefix mismatch".into());
        }
        selected.push(*node);
        if node.kind == 0 {
            let page = pages
                .iter()
                .find(|page| page.node_ref.root_hash == node.refs[0].root_hash)
                .ok_or_else(|| "page absent".to_string())?;
            return Ok((page, selected));
        }
        current = &node.refs[usize::from(bit(route, node.prefix_bits))];
    }
}

fn viewport(
    fixture: &Fixture,
    built: &Built,
    mutant: Option<Mutant>,
) -> Result<(Value, Value), String> {
    let start = built
        .ordered_scalars
        .iter()
        .position(|scalar| scalar == &fixture.viewport.start_scalar_id_hex)
        .ok_or_else(|| "viewport anchor absent".to_string())?;
    let visible = &built.ordered_scalars[start..start + fixture.viewport.scalar_count];
    if visible.len() > fixture.limits.viewport_scalars {
        return Err("viewport scalar bound".into());
    }
    let runs = visible
        .iter()
        .map(|scalar| &scalar[..50])
        .collect::<BTreeSet<_>>();
    if runs.len() > fixture.limits.viewport_runs {
        return Err("viewport run bound".into());
    }
    let mut read_hashes = HashMap::<String, usize>::new();
    let mut decoded = Vec::new();
    for operation in &runs {
        let operation_bytes = bytes(operation)?;
        let route = hash(&[b"convex-crdt/text-mark-run-route/v1\0", &operation_bytes]);
        let (page, nodes) = select_page(&route, &built.projection_tree, &built.projection_pages)?;
        for node in nodes {
            read_hashes.insert(node.node_ref.root_hash.clone(), node.bytes.len());
        }
        read_hashes.insert(page.node_ref.root_hash.clone(), page.bytes.len());
        decoded.extend(decode_projection(page, &route)?);
    }
    let mut full_scan_records = 0;
    if mutant == Some(Mutant::FullScan) {
        for page in &built.history_pages {
            read_hashes.insert(page.node_ref.root_hash.clone(), page.bytes.len());
            full_scan_records += decode_every_page_record(fixture, page, 0)?;
        }
    }
    let observed = visible
        .iter()
        .map(|scalar| {
            let operation = &scalar[..50];
            let offset = u16::from_str_radix(&scalar[50..], 16).map_err(|error| error.to_string())?;
            let marks = decoded
                .iter()
                .filter(|winner| {
                    winner.kind == MarkKind::Assign
                        && winner.operation_id_hex == operation
                        && winner.start_offset <= offset
                        && winner.end_offset >= offset
                })
                .map(|winner| {
                    Ok(json!({
                        "key": winner.key,
                        "valueHex": winner.value_hex.as_deref().ok_or_else(|| "assign winner value absent".to_string())?,
                        "candidateIdHex": winner.candidate_id_hex,
                    }))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(json!({ "scalarIdHex": scalar, "marks": marks }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let bytes_read = read_hashes.values().sum::<usize>()
        + fixture.order_index_root.canonical_length
        + fixture.anchor_locator_root.canonical_length
        + built.root_bytes.len();
    if bytes_read > fixture.limits.decoded_bytes_per_viewport {
        return Err("viewport byte bound".into());
    }
    let meters = json!({
        "documentsRead": read_hashes.len() + 3,
        "bytesRead": bytes_read,
        "recordsDecoded": decoded.len() + full_scan_records,
        "scalarsReturned": visible.len(),
        "runsRead": runs.len(),
    });
    Ok((Value::Array(observed), meters))
}

fn store(built: &Built) -> HashMap<String, usize> {
    let mut output = HashMap::new();
    for page in built
        .history_pages
        .iter()
        .chain(&built.projection_pages)
        .chain(&built.boundary_pages)
    {
        output.insert(page.node_ref.root_hash.clone(), page.bytes.len());
    }
    for node in built
        .history_tree
        .nodes
        .iter()
        .chain(&built.projection_tree.nodes)
        .chain(&built.boundary_tree.nodes)
    {
        output.insert(node.node_ref.root_hash.clone(), node.bytes.len());
    }
    output.insert(built.root.root_hash.clone(), built.root_bytes.len());
    output
}

fn before_fixture(fixture: &Fixture, transition: &TransitionCase) -> Fixture {
    let mut prior = fixture.clone();
    match transition {
        TransitionCase::Visibility {
            candidate_id_hex,
            before_visible,
            ..
        } => {
            prior
                .candidates
                .iter_mut()
                .filter(|candidate| candidate.operation_id_hex == *candidate_id_hex)
                .for_each(|candidate| candidate.visible = *before_visible);
        }
        TransitionCase::Insertion {
            insertion_operation_id_hex,
            before_order_index_root,
            ..
        } => {
            prior.order_index_root = before_order_index_root.clone();
            prior
                .topology
                .insertions
                .retain(|insertion| insertion.operation_id_hex != *insertion_operation_id_hex);
        }
    }
    prior
}

fn record_difference(before: &[Record], after: &[Record]) -> usize {
    let old = before
        .iter()
        .map(|record| (record.route, record.payload.clone()))
        .collect::<HashSet<_>>();
    after
        .iter()
        .filter(|record| !old.contains(&(record.route, record.payload.clone())))
        .count()
}

fn changed_routes(before: &[Record], after: &[Record]) -> Vec<[u8; 32]> {
    fn payloads(records: &[Record]) -> BTreeMap<[u8; 32], Vec<&[u8]>> {
        let mut output = BTreeMap::<[u8; 32], Vec<&[u8]>>::new();
        for record in records {
            output
                .entry(record.route)
                .or_default()
                .push(&record.payload);
        }
        for values in output.values_mut() {
            values.sort_unstable();
        }
        output
    }
    let left = payloads(before);
    let right = payloads(after);
    left.keys()
        .chain(right.keys())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|route| left.get(route) != right.get(route))
        .collect()
}

fn transitions(fixture: &Fixture, after: &Built, mutant: Option<Mutant>) -> Result<Value, String> {
    let after_store = store(after);
    fixture
        .transition_cases
        .iter()
        .map(|transition| {
            let prior_fixture = before_fixture(fixture, transition);
            let before = build(&prior_fixture, None)?;
            let before_store = store(&before);
            let mut reads =
                HashMap::from([(before.root.root_hash.clone(), before.root_bytes.len())]);
            for (old_records, new_records, tree, pages) in [
                (
                    before.history.as_slice(),
                    after.history.as_slice(),
                    &before.history_tree,
                    before.history_pages.as_slice(),
                ),
                (
                    before.projection.as_slice(),
                    after.projection.as_slice(),
                    &before.projection_tree,
                    before.projection_pages.as_slice(),
                ),
                (
                    before.boundaries.as_slice(),
                    after.boundaries.as_slice(),
                    &before.boundary_tree,
                    before.boundary_pages.as_slice(),
                ),
            ] {
                for route in changed_routes(old_records, new_records) {
                    let (page, nodes) = select_page(&route, tree, pages)?;
                    reads.insert(page.node_ref.root_hash.clone(), page.bytes.len());
                    for node in nodes {
                        reads.insert(node.node_ref.root_hash.clone(), node.bytes.len());
                    }
                }
            }
            if let TransitionCase::Insertion {
                insertion_operation_id_hex,
                ..
            } = transition
            {
                let insertion = fixture
                    .topology
                    .insertions
                    .iter()
                    .find(|value| value.operation_id_hex == *insertion_operation_id_hex)
                    .ok_or_else(|| "transition insertion absent".to_string())?;
                let left = bytes(&insertion.left_scalar_id_hex)?;
                let right = bytes(&insertion.right_scalar_id_hex)?;
                let route = hash(&[b"convex-crdt/text-mark-gap-route/v1\0", &left, &right]);
                let (page, nodes) =
                    select_page(&route, &before.boundary_tree, &before.boundary_pages)?;
                reads.insert(page.node_ref.root_hash.clone(), page.bytes.len());
                for node in nodes {
                    reads.insert(node.node_ref.root_hash.clone(), node.bytes.len());
                }
            }
            let documents_written = if mutant == Some(Mutant::WholeIndexRebuild) {
                after_store.len()
            } else {
                after_store
                    .keys()
                    .filter(|root| !before_store.contains_key(*root))
                    .count()
            };
            let bytes_written = after_store
                .iter()
                .filter(|(root, _)| {
                    mutant == Some(Mutant::WholeIndexRebuild) || !before_store.contains_key(*root)
                })
                .map(|(_, length)| length)
                .sum::<usize>();
            let name = match transition {
                TransitionCase::Visibility { name, .. }
                | TransitionCase::Insertion { name, .. } => name,
            };
            Ok(json!({
                "name": name,
                "fromRootHash": before.root.root_hash,
                "toRootHash": after.root.root_hash,
                "documentsRead": reads.len(),
                "documentsWritten": documents_written,
                "bytesRead": reads.values().sum::<usize>(),
                "bytesWritten": bytes_written,
                "recordsChanged": record_difference(&before.history, &after.history)
                    + record_difference(&before.projection, &after.projection)
                    + record_difference(&before.boundaries, &after.boundaries),
            }))
        })
        .collect::<Result<Vec<_>, String>>()
        .map(Value::Array)
}

#[allow(
    clippy::too_many_lines,
    reason = "the reference transition returns one exact manifest shape for independent review"
)]
pub(crate) fn derive(fixture: &Fixture, mutant: Option<Mutant>) -> Result<Value, String> {
    if mutant == Some(Mutant::CallerMetrics) {
        return Err("caller-supplied metrics are forbidden".into());
    }
    if fixture.format != "convex-crdt-text-mark-index/v1"
        || fixture.status != "normative-reference-contract"
        || fixture.proof != "independent-models-not-real-convex"
    {
        return Err("unsupported text-mark fixture".into());
    }
    if fixture.limits.target_page_bytes != 16_384 || fixture.limits.maximum_page_bytes != 32_768 {
        return Err("text-mark page constants drifted".into());
    }
    if fixture.owner_activity_case.path_depth != 64
        || fixture.owner_activity_case.inactive_at_depth != fixture.owner_activity_case.path_depth
    {
        return Err("text-mark owner activity proof must exercise the maximum-depth path".into());
    }
    let built = build(fixture, mutant)?;
    if mutant == Some(Mutant::PartialWrites) || mutant == Some(Mutant::StaleRankEndSummary) {
        return Err("noncanonical text-mark root".into());
    }
    let (observed, viewport_meters) = viewport(fixture, &built, mutant)?;
    let pages = built
        .history_pages
        .iter()
        .chain(&built.projection_pages)
        .chain(&built.boundary_pages)
        .collect::<Vec<_>>();
    let nodes = built
        .history_tree
        .nodes
        .iter()
        .chain(&built.projection_tree.nodes)
        .chain(&built.boundary_tree.nodes)
        .collect::<Vec<_>>();
    let documents_written = pages.len() + nodes.len() + 1;
    if documents_written > fixture.limits.pages_written_per_push {
        return Err("page write bound".into());
    }
    let bytes_written = pages.iter().map(|page| page.bytes.len()).sum::<usize>()
        + nodes.iter().map(|node| node.bytes.len()).sum::<usize>()
        + built.root_bytes.len();
    let probe_records = (0..fixture.split_probe.records)
        .map(|index| {
            let encoded_index = (index as u32).to_be_bytes();
            let mut payload = encoded_index.to_vec();
            payload.extend(vec![
                (index & 0xff) as u8;
                fixture.split_probe.payload_bytes
            ]);
            Record {
                route: hash(&[b"convex-crdt/text-mark-split-probe/v1\0", &encoded_index]),
                payload,
            }
        })
        .collect::<Vec<_>>();
    let probe_pages = partition(fixture, 1, &probe_records, 0)?;
    let probe_tree = build_tree(fixture, 1, &probe_pages)?;
    let affinity_name = |value| match value {
        AffinityValue::Fixed => "fixed",
        AffinityValue::Expand => "expand",
    };
    let coverage_proof = fixture
        .candidates
        .iter()
        .enumerate()
        .map(|(candidate_index, candidate)| {
            let values = built
                .coverage
                .iter()
                .filter(|value| value.candidate == candidate_index)
                .collect::<Vec<_>>();
            let count = |source| values.iter().filter(|value| value.source == source).count();
            let operation_ids = values
                .iter()
                .map(|value| value.operation_id_hex.as_str())
                .collect::<BTreeSet<_>>();
            json!({
                "candidateIdHex": candidate.operation_id_hex,
                "kind": candidate.kind,
                "affinity": {
                    "start": affinity_name(candidate.affinity.start),
                    "end": affinity_name(candidate.affinity.end),
                },
                "initial": count(0),
                "interiorLater": count(1),
                "interiorConcurrent": count(2),
                "boundaryLater": count(3),
                "boundaryConcurrent": count(4),
                "coveredOperationIds": operation_ids,
            })
        })
        .collect::<Vec<_>>();
    let mut owner_store = HashMap::<String, (Vec<u8>, bool, Option<NodeRef>)>::new();
    let mut owner_root = None::<NodeRef>;
    for depth in (1..=fixture.owner_activity_case.path_depth).rev() {
        let active = depth != fixture.owner_activity_case.inactive_at_depth;
        let mut body = b"convex-crdt/text-mark-owner-probe/v1\0".to_vec();
        put_u16(&mut body, depth);
        body.push(u8::from(active));
        match &owner_root {
            Some(next) => body.extend(bytes(&next.root_hash)?),
            None => body.extend([0; 32]),
        }
        let node = node_ref("directory", &body)?;
        owner_store.insert(node.root_hash.clone(), (body, active, owner_root.clone()));
        owner_root = Some(node);
    }
    let mut owner_current = owner_root.ok_or_else(|| "owner activity path is empty".to_string())?;
    let mut owner_reads = HashSet::<String>::new();
    let owner_active = loop {
        let (body, active, next) = owner_store
            .get(&owner_current.root_hash)
            .ok_or_else(|| "owner activity node missing".to_string())?;
        if node_ref("directory", body)?.root_hash != owner_current.root_hash {
            return Err("owner activity node hash mismatch".into());
        }
        owner_reads.insert(owner_current.root_hash);
        if !active {
            break false;
        }
        owner_current = next
            .clone()
            .ok_or_else(|| "active owner path ended before inactive owner".to_string())?;
    };
    if owner_active {
        return Err("owner activity case must end dormant".into());
    }
    let retract_index = fixture
        .candidates
        .iter()
        .position(|candidate| candidate.kind == MarkKind::Retract)
        .ok_or_else(|| "text-mark retract proof missing".to_string())?;
    let mut retract_fixture = fixture.clone();
    retract_fixture.candidates[retract_index].visible = true;
    let retract_built = build(&retract_fixture, None)?;
    let (retract_observed, _) = viewport(&retract_fixture, &retract_built, None)?;
    let first_marks = retract_observed
        .as_array()
        .and_then(|values| values.first())
        .and_then(|value| value.get("marks"))
        .and_then(Value::as_array)
        .ok_or_else(|| "text-mark retract observation missing".to_string())?;
    if !first_marks.is_empty() {
        return Err("winning retraction must project absence".into());
    }
    if fixture.restore_reuse_case.source_epoch != fixture.scope.epoch
        || fixture.restore_reuse_case.restored_epoch == fixture.scope.epoch
    {
        return Err("restore reuse case epochs are invalid".into());
    }
    let restore_transition = fixture
        .transition_cases
        .first()
        .ok_or_else(|| "restore reuse requires one post-restore edit".to_string())?;
    let source_fixture = before_fixture(fixture, restore_transition);
    let source_built = build(&source_fixture, None)?;
    let restore_reads = HashSet::<String>::new();
    let mut restore_writes = HashMap::<String, usize>::new();
    if mutant == Some(Mutant::WholeIndexRebuild) {
        restore_writes.extend(store(&source_built));
    }
    let restored_root = source_built.root.clone();
    let mut restored_context = source_fixture.clone();
    restored_context
        .scope
        .epoch
        .clone_from(&fixture.restore_reuse_case.restored_epoch);
    let (_, restored_selector_meters) = viewport(&restored_context, &source_built, None)?;
    if restored_root.root_hash != source_built.root.root_hash {
        return Err("StateScope mark root changed across restore".into());
    }
    let transition_values = transitions(fixture, &built, mutant)?;
    let first_edit = transition_values
        .as_array()
        .and_then(|values| values.first())
        .ok_or_else(|| "post-restore mark transition missing".to_string())?;
    if first_edit.get("fromRootHash") != Some(&json!(source_built.root.root_hash))
        || first_edit.get("toRootHash") != Some(&json!(built.root.root_hash))
    {
        return Err("post-restore mark edit is not rooted in the installed source".into());
    }
    let mut owner_mark_writes = HashMap::<String, usize>::new();
    let (owner_mark_reads, owner_root_hash) = if mutant == Some(Mutant::DescendantActivityRewrite) {
        let (_, meters) = viewport(fixture, &built, None)?;
        let mut bytes = b"invalid-descendant-activity-rewrite".to_vec();
        bytes.extend(&built.root_bytes);
        let rewritten = node_ref("directory", &bytes)?;
        owner_mark_writes.insert(rewritten.root_hash.clone(), bytes.len());
        (
            meters["documentsRead"]
                .as_u64()
                .ok_or_else(|| "owner mark read meter missing".to_string())? as usize,
            rewritten.root_hash,
        )
    } else {
        (0, built.root.root_hash.clone())
    };
    let build_input_refs = [&fixture.order_index_root, &fixture.anchor_locator_root];
    Ok(json!({
        "coverageRanges": built.coverage.len(),
        "coverageProof": coverage_proof,
        "historyRecords": built.history.len(),
        "projectionRecords": built.projection.len(),
        "boundaryRecords": built.boundaries.len(),
        "historyPages": built.history_pages.len(),
        "projectionPages": built.projection_pages.len(),
        "boundaryPages": built.boundary_pages.len(),
        "directoryNodes": nodes.len(),
        "markIndexRoot": built.root,
        "markIndexBytesHex": hex(&built.root_bytes),
        "observed": observed,
        "buildMeters": {
            "documentsRead": build_input_refs.len(),
            "documentsWritten": documents_written,
            "bytesRead": build_input_refs.iter().map(|node_ref| node_ref.canonical_length).sum::<usize>(),
            "bytesWritten": bytes_written,
            "recordsWritten": built.history.len() + built.projection.len() + built.boundaries.len(),
        },
        "viewportMeters": viewport_meters,
        "ownerActivity": {
            "ownerPathDocumentsRead": owner_reads.len(),
            "markDocumentsRead": owner_mark_reads,
            "markDocumentsWritten": owner_mark_writes.len(),
            "markIndexRootHash": owner_root_hash,
            "observed": [],
        },
        "retractAbsence": {
            "scalarIdHex": fixture.viewport.start_scalar_id_hex,
            "candidateIdHex": fixture.candidates[retract_index].operation_id_hex,
            "observedMarks": [],
        },
        "restoreReuse": {
            "sourceEpoch": fixture.restore_reuse_case.source_epoch,
            "restoredEpoch": fixture.restore_reuse_case.restored_epoch,
            "sourceRootHash": source_built.root.root_hash,
            "restoredRootHash": restored_root.root_hash,
            "sourceDocumentsRead": restore_reads.len(),
            "pagesWritten": restore_writes.len(),
            "selectorDocumentsRead": restored_selector_meters["documentsRead"],
            "selectorBytesRead": restored_selector_meters["bytesRead"],
            "firstEditRootHash": first_edit["toRootHash"],
            "firstEditDocumentsRead": first_edit["documentsRead"],
            "firstEditDocumentsWritten": first_edit["documentsWritten"],
            "firstEditBytesRead": first_edit["bytesRead"],
            "firstEditBytesWritten": first_edit["bytesWritten"],
        },
        "splitProbe": {
            "pages": probe_pages.len(),
            "directoryNodes": probe_tree.nodes.len(),
            "rootHash": probe_tree.root.root_hash,
        },
        "transitions": transition_values,
    }))
}

fn overlay_cover(start: usize, end: usize, universe: usize) -> Vec<(usize, usize)> {
    fn visit(
        start: usize,
        end: usize,
        left: usize,
        right: usize,
        output: &mut Vec<(usize, usize)>,
    ) {
        if end <= left || right <= start {
            return;
        }
        if start <= left && right <= end {
            output.push((left, right));
            return;
        }
        let middle = left + (right - left) / 2;
        visit(start, end, left, middle, output);
        visit(start, end, middle, right, output);
    }
    let mut output = Vec::new();
    visit(start, end, 0, universe, &mut output);
    output
}

fn overlay_write(store: &mut HashMap<String, Vec<u8>>, value: Vec<u8>) -> Result<NodeRef, String> {
    let node = node_ref("directory", &value)?;
    store.insert(node.root_hash.clone(), value);
    Ok(node)
}

fn overlay_read<'a>(
    store: &'a HashMap<String, Vec<u8>>,
    node: &NodeRef,
) -> Result<&'a [u8], String> {
    let value = store
        .get(&node.root_hash)
        .ok_or_else(|| "mark overlay node missing".to_string())?;
    let verified = node_ref("directory", value)?;
    if verified != *node || node.codec != 1 {
        return Err("mark overlay NodeRef mismatch".into());
    }
    Ok(value)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn derive_overlay(
    fixture: &Fixture,
    mutant: Option<OverlayMutant>,
) -> Result<Value, String> {
    let probe = &fixture.overlay_probe;
    if probe.total_scalars != 1_000_000
        || probe.rope_universe_scalars != 1_048_576
        || probe.wide_start != 0
        || probe.wide_end != probe.total_scalars
        || probe.point_scalar < probe.wide_start
        || probe.point_scalar >= probe.wide_end
        || probe.page_records != 64
        || probe.first_page_count != 64
        || probe.initial_coverage_scalars > 4096
        || probe.initial_coverage_scalars + probe.later_inserted_scalars != probe.total_scalars
        || probe.later_inserted_scalars.div_ceil(32_768) != probe.later_insertions
    {
        return Err("mark overlay workload drift".into());
    }
    let mut keys = probe.adversarial_keys.clone();
    keys.extend(
        (0..probe.key_count - probe.adversarial_keys.len())
            .map(|index| format!("{}{index:04}", probe.key_prefix)),
    );
    keys.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    if keys.iter().collect::<BTreeSet<_>>().len() != probe.key_count {
        return Err("duplicate mark overlay key".into());
    }
    let scope = state_scope(fixture);
    let container = bytes(&fixture.scope.container_id_hex)?;
    let operation = |index: usize| {
        let digest = hash(&[
            b"convex-crdt/text-mark-overlay-operation/v1\0",
            &(index as u32).to_be_bytes(),
        ]);
        let mut output = digest[..16].to_vec();
        output.extend_from_slice(&((index + 1) as u64).to_be_bytes());
        output.push(0);
        output
    };
    let mut records = Vec::<(String, Vec<u8>)>::new();
    for (index, key) in keys.iter().enumerate() {
        let operation = operation(index);
        let mut priority = 1_u64.to_be_bytes().to_vec();
        priority.extend_from_slice(&operation[..24]);
        priority.push(0);
        let mut record = Vec::new();
        put_var(&mut record, key.len());
        record.extend_from_slice(key.as_bytes());
        record.extend_from_slice(&operation);
        record.extend_from_slice(&priority);
        put_var(&mut record, 1);
        record.push((index & 1) as u8);
        records.push((key.clone(), record));
    }
    let mut store = HashMap::<String, Vec<u8>>::new();
    let mut page_refs = Vec::new();
    for page_records in records.chunks(probe.page_records) {
        let mut page = b"convex-crdt/text-mark-map-page/v1\0".to_vec();
        page.extend_from_slice(&scope);
        page.extend_from_slice(&container);
        put_var(&mut page, page_records.len());
        for (_, record) in page_records {
            put_var(&mut page, record.len());
            page.extend_from_slice(record);
        }
        if page.len() > fixture.limits.maximum_page_bytes {
            return Err("mark map page hard bound".into());
        }
        page_refs.push(overlay_write(&mut store, page)?);
    }
    let mut map_root_bytes = b"convex-crdt/text-mark-map-root/v1\0".to_vec();
    map_root_bytes.extend_from_slice(&scope);
    map_root_bytes.extend_from_slice(&container);
    put_var(
        &mut map_root_bytes,
        if matches!(mutant, Some(OverlayMutant::StaleOverlaySummary)) {
            records.len() - 1
        } else {
            records.len()
        },
    );
    put_var(&mut map_root_bytes, page_refs.len());
    for node in &page_refs {
        encode_ref(&mut map_root_bytes, node)?;
    }
    let map_root = overlay_write(&mut store, map_root_bytes)?;
    if matches!(mutant, Some(OverlayMutant::StaleOverlaySummary)) {
        return Err("mark map summary count mismatch".into());
    }
    let cover_ranges = overlay_cover(
        probe.wide_start,
        probe.wide_end,
        probe.rope_universe_scalars,
    );
    let adversarial_cover = overlay_cover(
        probe.adversarial_start,
        probe.adversarial_end,
        probe.rope_universe_scalars,
    );
    if adversarial_cover.len() > 2 * probe.rope_universe_scalars.ilog2() as usize {
        return Err("mark overlay cover bound".into());
    }
    let mut cover_refs = Vec::new();
    for (start, end) in &cover_ranges {
        let mut value = b"convex-crdt/text-mark-overlay-cover/v1\0".to_vec();
        value.extend_from_slice(&scope);
        value.extend_from_slice(&container);
        put_u32(&mut value, *start);
        put_u32(&mut value, *end);
        encode_ref(&mut value, &map_root)?;
        cover_refs.push(overlay_write(&mut store, value)?);
    }
    let mut overlay_root_bytes = b"convex-crdt/text-mark-overlay-root/v1\0".to_vec();
    overlay_root_bytes.extend_from_slice(&scope);
    overlay_root_bytes.extend_from_slice(&container);
    put_var(&mut overlay_root_bytes, cover_refs.len());
    for node in &cover_refs {
        encode_ref(&mut overlay_root_bytes, node)?;
    }
    let overlay_root = overlay_write(&mut store, overlay_root_bytes)?;
    let mut visibility_page_refs = Vec::new();
    for offset in (0..records.len()).step_by(256) {
        let count = 256.min(records.len() - offset);
        let mut bits = vec![0xff; count.div_ceil(8)];
        if !count.is_multiple_of(8) {
            *bits.last_mut().ok_or("empty visibility page")? = (1_u8 << (count % 8)) - 1;
        }
        let mut value = b"convex-crdt/text-mark-visibility-page/v1\0".to_vec();
        value.extend_from_slice(&scope);
        value.extend_from_slice(&container);
        put_u32(&mut value, offset);
        put_var(&mut value, count);
        value.extend(bits);
        visibility_page_refs.push(overlay_write(&mut store, value)?);
    }
    let mut visibility_root_bytes = b"convex-crdt/text-mark-visibility-root/v1\0".to_vec();
    visibility_root_bytes.extend_from_slice(&scope);
    visibility_root_bytes.extend_from_slice(&container);
    put_var(&mut visibility_root_bytes, records.len());
    put_var(&mut visibility_root_bytes, visibility_page_refs.len());
    for node in &visibility_page_refs {
        encode_ref(&mut visibility_root_bytes, node)?;
    }
    let visibility_root = overlay_write(&mut store, visibility_root_bytes)?;
    let mut boundary_root_bytes = b"convex-crdt/text-mark-boundary-root/v1\0".to_vec();
    boundary_root_bytes.extend_from_slice(&scope);
    boundary_root_bytes.extend_from_slice(&container);
    put_u32(&mut boundary_root_bytes, probe.wide_start);
    put_u32(&mut boundary_root_bytes, probe.wide_end);
    boundary_root_bytes.push(3);
    let boundary_root = overlay_write(&mut store, boundary_root_bytes)?;
    let mut root_bytes = b"convex-crdt/text-mark-accelerator/v1\0".to_vec();
    root_bytes.extend_from_slice(&scope);
    root_bytes.extend_from_slice(&container);
    for node in [
        &fixture.order_index_root,
        &fixture.anchor_locator_root,
        &overlay_root,
        &visibility_root,
        &boundary_root,
    ] {
        encode_ref(&mut root_bytes, node)?;
    }
    let root = overlay_write(&mut store, root_bytes.clone())?;
    let point_cover_index = cover_ranges
        .iter()
        .position(|(start, end)| *start <= probe.point_scalar && probe.point_scalar < *end)
        .ok_or_else(|| "point is not covered by mark overlay".to_string())?;
    let mut read_refs = vec![
        root.clone(),
        overlay_root.clone(),
        cover_refs[point_cover_index].clone(),
        map_root.clone(),
    ];
    if matches!(mutant, Some(OverlayMutant::FullOverlayScan)) {
        read_refs.extend(page_refs.clone());
    } else {
        read_refs.push(page_refs[0].clone());
    }
    read_refs.push(visibility_root.clone());
    read_refs.push(visibility_page_refs[0].clone());
    let bytes_read = read_refs
        .iter()
        .map(|node| overlay_read(&store, node).map(<[u8]>::len))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .sum::<usize>();
    let mut toggled_page = overlay_read(&store, &visibility_page_refs[0])?.to_vec();
    toggled_page.push(0);
    let toggled_page_ref = node_ref("directory", &toggled_page)?;
    let mut toggled_visibility = overlay_read(&store, &visibility_root)?.to_vec();
    encode_ref(&mut toggled_visibility, &toggled_page_ref)?;
    let toggled_visibility_ref = node_ref("directory", &toggled_visibility)?;
    let mut toggled_root = root_bytes.clone();
    encode_ref(&mut toggled_root, &toggled_visibility_ref)?;
    let bounded_write_bytes = toggled_page.len() + toggled_visibility.len() + toggled_root.len();
    let bounded_read_bytes = overlay_read(&store, &visibility_page_refs[0])?.len()
        + overlay_read(&store, &visibility_root)?.len()
        + root_bytes.len();
    let visibility_writes = if matches!(mutant, Some(OverlayMutant::SpanPerScalarRewrite)) {
        probe.total_scalars
    } else {
        3
    };
    let rope_height = probe.rope_universe_scalars.ilog2() as usize;
    if 1_usize << rope_height != probe.rope_universe_scalars {
        return Err("mark overlay rope universe must be power of two".into());
    }
    let mut order_path_bytes = Vec::new();
    for depth in 0..=rope_height {
        let mut value = b"convex-crdt/text-mark-order-cow/v1\0".to_vec();
        value.extend_from_slice(&scope);
        value.extend_from_slice(&container);
        value.push(depth as u8);
        put_u32(&mut value, probe.point_scalar);
        order_path_bytes.push(value);
    }
    let insertion_bytes = order_path_bytes.iter().map(Vec::len).sum::<usize>()
        + overlay_read(&store, &boundary_root)?.len()
        + root_bytes.len();
    let restore_root_hash = if matches!(mutant, Some(OverlayMutant::RestoreRebuild)) {
        hex(&hash(&[&root_bytes, &[1]]))
    } else {
        root.root_hash.clone()
    };
    let key_order = {
        let mut values = probe.adversarial_keys.clone();
        values.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
        values
    };
    let visible_keys = keys
        .iter()
        .take(probe.first_page_count)
        .cloned()
        .collect::<Vec<_>>();
    let visible_parts = visible_keys
        .iter()
        .map(String::as_bytes)
        .collect::<Vec<_>>();
    let visible_digest = hex(&hash(&visible_parts));
    Ok(json!({
        "format": "convex-crdt-text-mark-overlay/v1",
        "keyOrder": key_order,
        "coverRanges": cover_ranges.iter().map(|(start,end)| json!({"start":start,"end":end})).collect::<Vec<_>>(),
        "adversarialCoverCount": if matches!(mutant,Some(OverlayMutant::FavorableAlignmentOnly)){cover_ranges.len()}else{adversarial_cover.len()},
        "expansion":{"initialScalars":probe.initial_coverage_scalars,"insertionRuns":probe.later_insertions,"insertedScalars":probe.later_inserted_scalars,"maximumRunScalars":32768},
        "root": root,
        "boundOrderIndexRootHash": fixture.order_index_root.root_hash,
        "parentOrderDirectoryBound": false,
        "sourceFreeNodeCount": store.len(),
        "pointRead": {"documentsRead":read_refs.len(),"bytesRead":bytes_read,"recordsDecoded":if matches!(mutant,Some(OverlayMutant::FullOverlayScan)){records.len()}else{probe.first_page_count},"firstKey":visible_keys.first(),"lastKey":visible_keys.last(),"continueKey":keys.get(probe.first_page_count),"keyDigest":visible_digest},
        "hide": {"documentsRead":3,"documentsWritten":visibility_writes,"bytesRead":bounded_read_bytes,"bytesWritten":if matches!(mutant,Some(OverlayMutant::SpanPerScalarRewrite)){bounded_write_bytes*probe.total_scalars}else{bounded_write_bytes},"overlayDocumentsWritten":if matches!(mutant,Some(OverlayMutant::SpanPerScalarRewrite)){probe.total_scalars}else{0}},
        "reveal": {"documentsRead":3,"documentsWritten":visibility_writes,"bytesRead":bounded_read_bytes,"bytesWritten":if matches!(mutant,Some(OverlayMutant::SpanPerScalarRewrite)){bounded_write_bytes*probe.total_scalars}else{bounded_write_bytes},"overlayDocumentsWritten":if matches!(mutant,Some(OverlayMutant::SpanPerScalarRewrite)){probe.total_scalars}else{0}},
        "interiorInsert":{"documentsRead":order_path_bytes.len()+2,"documentsWritten":order_path_bytes.len()+2,"bytesRead":insertion_bytes,"bytesWritten":insertion_bytes,"covered":true},
        "restore":{"rootHash":restore_root_hash,"sourceDocumentsRead":if matches!(mutant,Some(OverlayMutant::RestoreRebuild)){store.len()}else{0},"markDocumentsWritten":if matches!(mutant,Some(OverlayMutant::RestoreRebuild)){store.len()}else{0},"ownerPinDocumentsWritten":1}
    }))
}
