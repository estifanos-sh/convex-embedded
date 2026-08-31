use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const FIXTURE_FORMAT: &str = "convex-crdt-checkpoint-candidate/v1";
const CONTEXT_DOMAIN: &[u8] = b"convex-crdt-context/v1";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Fixture {
    pub(crate) format: String,
    pub(crate) name: String,
    pub(crate) limits: Limits,
    pub(crate) artifacts: Vec<Artifact>,
    pub(crate) lineages: Vec<LineageDefinition>,
    pub(crate) contexts: Vec<ContextFixture>,
    pub(crate) sparse_scale: SparseScale,
    pub(crate) height_derivation: Vec<HeightDerivation>,
    pub(crate) normalization: Normalization,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LineageDefinition {
    pub(crate) label: String,
    pub(crate) kind: String,
    pub(crate) table: String,
    pub(crate) hosted_row_id: String,
    pub(crate) field: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Artifact {
    pub(crate) path: String,
    pub(crate) sha256: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Limits {
    pub(crate) implicit_coverage_per_operation: usize,
    pub(crate) coverage_per_group: usize,
    pub(crate) coverage_per_push: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContextFixture {
    pub(crate) name: String,
    pub(crate) lineage: String,
    pub(crate) epoch: String,
    pub(crate) entry_runs: Vec<ContextEntryRun>,
    pub(crate) expected_root: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContextEntryRun {
    pub(crate) start_actor_id: String,
    pub(crate) count: usize,
    pub(crate) through_counter: String,
    pub(crate) terminal_height: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SparseScale {
    pub(crate) lineage: String,
    pub(crate) epoch: String,
    pub(crate) start_actor_id: String,
    pub(crate) actor_count: usize,
    pub(crate) through_counter: String,
    pub(crate) terminal_height: String,
    pub(crate) advance_actor_offset: usize,
    pub(crate) advance_through_counter: String,
    pub(crate) advance_terminal_height: String,
    pub(crate) expected_initial_root: String,
    pub(crate) expected_advanced_root: String,
    pub(crate) empty_hashes: Vec<String>,
    pub(crate) expected_advance: SparseMetrics,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SparseMetrics {
    pub(crate) node_reads: usize,
    pub(crate) hashes: usize,
    pub(crate) allocations: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HeightDerivation {
    pub(crate) name: String,
    pub(crate) context: String,
    pub(crate) expected: HeightExpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum HeightExpected {
    Derived {
        #[serde(rename = "causalHeight")]
        causal_height: String,
    },
    Rejected {
        code: String,
        writes: usize,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FrozenCoverage {
    pub(crate) set: Vec<Vec<String>>,
    pub(crate) map: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StableToken {
    pub(crate) id: String,
    pub(crate) kind: StableTokenKind,
    pub(crate) token: String,
    pub(crate) expected: BTreeMap<String, bool>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum StableTokenKind {
    Sequence,
    Text,
    Tree,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Normalization {
    pub(crate) fixture: String,
    pub(crate) source_sentinel: String,
    pub(crate) coverage_delivery: Vec<String>,
    pub(crate) expected_coverage: FrozenCoverage,
    pub(crate) stable_tokens: Vec<StableToken>,
}

fn canonical_u64(value: &str) -> Option<u64> {
    if value == "0" || (!value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit()))
    {
        value.parse().ok()
    } else {
        None
    }
}

fn valid_actor(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && value.bytes().any(|byte| byte != b'0')
}

fn valid_context_root(value: &str) -> bool {
    value.len() == 68
        && value.starts_with("cc1_")
        && value[4..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn sorted_unique<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    let values = values.into_iter().collect::<Vec<_>>();
    values
        .windows(2)
        .all(|pair| pair[0].as_bytes() < pair[1].as_bytes())
}

fn validate_fixture_header(fixture: &Fixture) -> Result<(), String> {
    if fixture.format != FIXTURE_FORMAT || fixture.name.is_empty() {
        return Err("unsupported checkpoint candidate fixture".to_owned());
    }
    if fixture.limits.implicit_coverage_per_operation != 4096
        || fixture.limits.coverage_per_group != 8192
        || fixture.limits.coverage_per_push != 16384
    {
        return Err("candidate limits do not match".to_owned());
    }
    Ok(())
}

fn validate_fixture_collections(fixture: &Fixture) -> Result<(), String> {
    if !sorted_unique(fixture.contexts.iter().map(|context| context.name.as_str())) {
        return Err("contexts must be sorted and unique".to_owned());
    }
    if !sorted_unique(
        fixture
            .lineages
            .iter()
            .map(|lineage| lineage.label.as_str()),
    ) || fixture.lineages.iter().any(|lineage| {
        lineage.kind != "final"
            || lineage.table.is_empty()
            || lineage.hosted_row_id.is_empty()
            || lineage.field.is_empty()
    }) {
        return Err("lineage definitions must be canonical".to_owned());
    }
    if !sorted_unique(
        fixture
            .artifacts
            .iter()
            .map(|artifact| artifact.path.as_str()),
    ) || fixture
        .artifacts
        .iter()
        .any(|artifact| artifact.path.is_empty() || !valid_hash(&artifact.sha256))
    {
        return Err("artifact hashes must be canonical and path-sorted".to_owned());
    }
    Ok(())
}

fn validate_contexts(fixture: &Fixture) -> Result<(), String> {
    for context in &fixture.contexts {
        if context.lineage.is_empty()
            || !fixture
                .lineages
                .iter()
                .any(|lineage| lineage.label == context.lineage)
            || canonical_u64(&context.epoch).is_none()
            || !valid_context_root(&context.expected_root)
        {
            return Err("context metadata is invalid".to_owned());
        }
        for run in &context.entry_runs {
            let Some(start) = u128::from_str_radix(&run.start_actor_id, 16).ok() else {
                return Err("context actor range is invalid".to_owned());
            };
            if !valid_actor(&run.start_actor_id)
                || run.count == 0
                || run.count > 8192
                || start.checked_add(run.count as u128 - 1).is_none()
                || canonical_u64(&run.through_counter).is_none()
                || canonical_u64(&run.terminal_height).is_none()
            {
                return Err("context entry run is invalid".to_owned());
            }
        }
        expand_entries(context)?;
    }
    Ok(())
}

fn validate_sparse_scale(fixture: &Fixture) -> Result<(), String> {
    let scale = &fixture.sparse_scale;
    let Some(scale_start) = u128::from_str_radix(&scale.start_actor_id, 16).ok() else {
        return Err("sparse scale actor range is invalid".to_owned());
    };
    if !fixture
        .lineages
        .iter()
        .any(|lineage| lineage.label == scale.lineage)
        || canonical_u64(&scale.epoch).is_none()
        || !valid_actor(&scale.start_actor_id)
        || !(4096..=8192).contains(&scale.actor_count)
        || scale.advance_actor_offset >= scale.actor_count
        || scale_start
            .checked_add(scale.actor_count as u128 - 1)
            .is_none()
        || canonical_u64(&scale.through_counter).is_none()
        || canonical_u64(&scale.terminal_height).is_none()
        || canonical_u64(&scale.advance_through_counter).is_none()
        || canonical_u64(&scale.advance_terminal_height).is_none()
        || !valid_context_root(&scale.expected_initial_root)
        || !valid_context_root(&scale.expected_advanced_root)
        || scale.empty_hashes.len() != 129
        || scale.empty_hashes.iter().any(|hash| !valid_hash(hash))
    {
        return Err("sparse scale proof is invalid".to_owned());
    }
    Ok(())
}

fn validate_height_derivation(fixture: &Fixture) -> Result<(), String> {
    if !sorted_unique(
        fixture
            .height_derivation
            .iter()
            .map(|derivation| derivation.name.as_str()),
    ) || fixture.height_derivation.iter().any(|derivation| {
        derivation.name.is_empty()
            || !fixture
                .contexts
                .iter()
                .any(|context| context.name == derivation.context)
            || match &derivation.expected {
                HeightExpected::Derived { causal_height } => canonical_u64(causal_height).is_none(),
                HeightExpected::Rejected { code, writes } => {
                    code != "limitExceeded" || *writes != 0
                }
            }
    }) {
        return Err("height derivation proof is invalid".to_owned());
    }
    Ok(())
}

fn validate_normalization(fixture: &Fixture) -> Result<(), String> {
    if fixture.normalization.fixture.is_empty()
        || fixture.normalization.source_sentinel.is_empty()
        || fixture.normalization.coverage_delivery.is_empty()
        || fixture.normalization.stable_tokens.is_empty()
    {
        return Err("normalization proof metadata is invalid".to_owned());
    }
    for token in &fixture.normalization.stable_tokens {
        let expected = match token.kind {
            StableTokenKind::Text => ["available", "retracted"],
            StableTokenKind::Sequence | StableTokenKind::Tree => ["active", "available"],
        };
        if token.id.is_empty()
            || token.token.is_empty()
            || token.expected.keys().map(String::as_str).ne(expected)
        {
            return Err("stable token witness has the wrong exact shape".to_owned());
        }
    }
    Ok(())
}

impl Fixture {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, String> {
        let fixture: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        validate_fixture_header(&fixture)?;
        validate_fixture_collections(&fixture)?;
        validate_contexts(&fixture)?;
        validate_sparse_scale(&fixture)?;
        validate_height_derivation(&fixture)?;
        validate_normalization(&fixture)?;
        Ok(fixture)
    }
}

#[derive(Clone, Debug)]
struct ContextEntry {
    actor: [u8; 16],
    actor_id: String,
    counter: u64,
    height: u64,
}

fn expand_entries(context: &ContextFixture) -> Result<Vec<ContextEntry>, String> {
    let mut entries = Vec::new();
    for run in &context.entry_runs {
        let start = u128::from_str_radix(&run.start_actor_id, 16)
            .map_err(|_| "actor id is not hexadecimal".to_owned())?;
        let counter = canonical_u64(&run.through_counter)
            .ok_or_else(|| "counter is not canonical".to_owned())?;
        let height = canonical_u64(&run.terminal_height)
            .ok_or_else(|| "height is not canonical".to_owned())?;
        for offset in 0..run.count {
            let actor_value = start
                .checked_add(offset as u128)
                .ok_or_else(|| "actor range overflows".to_owned())?;
            entries.push(ContextEntry {
                actor: actor_value.to_be_bytes(),
                actor_id: format!("{actor_value:032x}"),
                counter,
                height,
            });
        }
    }
    entries.sort_by_key(|entry| entry.actor);
    if entries
        .windows(2)
        .any(|pair| pair[0].actor == pair[1].actor)
    {
        return Err("context actor ranges overlap".to_owned());
    }
    Ok(entries)
}

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn actor_bit(actor: &[u8; 16], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

fn empty_hash(depth: usize) -> [u8; 32] {
    digest(&[&[2, depth as u8]])
}

fn empty_hashes() -> Vec<[u8; 32]> {
    (0..=128).map(empty_hash).collect()
}

fn trie_hash(
    entries: &[ContextEntry],
    depth: usize,
    empty: &[[u8; 32]],
    mut metrics: Option<&mut SparseMetrics>,
) -> Result<([u8; 32], u64), String> {
    if entries.is_empty() {
        return Ok((empty[depth], 0));
    }
    if depth == 128 {
        if entries.len() != 1 {
            return Err("duplicate actor leaf".to_owned());
        }
        if let Some(metrics) = metrics.as_deref_mut() {
            metrics.node_reads += 1;
            metrics.hashes += 1;
            metrics.allocations += 1;
        }
        let entry = &entries[0];
        return Ok((
            digest(&[
                &[0],
                &entry.actor,
                &entry.counter.to_be_bytes(),
                &entry.height.to_be_bytes(),
            ]),
            entry.height,
        ));
    }
    let split = entries.partition_point(|entry| actor_bit(&entry.actor, depth) == 0);
    let (left_hash, left_height) =
        trie_hash(&entries[..split], depth + 1, empty, metrics.as_deref_mut())?;
    let (right_hash, right_height) =
        trie_hash(&entries[split..], depth + 1, empty, metrics.as_deref_mut())?;
    let max_height = left_height.max(right_height);
    if let Some(metrics) = metrics {
        metrics.hashes += 1;
        metrics.allocations += 1;
    }
    Ok((
        digest(&[
            &[1, depth as u8],
            &left_hash,
            &right_hash,
            &max_height.to_be_bytes(),
        ]),
        max_height,
    ))
}

fn lineage_key(lineage: &LineageDefinition) -> [u8; 32] {
    let mut body = Vec::new();
    for part in [&lineage.table, &lineage.hosted_row_id, &lineage.field] {
        body.extend_from_slice(&(part.len() as u32).to_be_bytes());
        body.extend_from_slice(part.as_bytes());
    }
    digest(&[
        b"convex-crdt/field-lineage-key/v1\0",
        &[0],
        &(body.len() as u32).to_be_bytes(),
        &body,
    ])
}

fn context_digest(
    lineage: &LineageDefinition,
    epoch: u64,
    clock_root: &[u8; 32],
    maximum_height: u64,
) -> String {
    let root = digest(&[
        &[3],
        CONTEXT_DOMAIN,
        &lineage_key(lineage),
        &epoch.to_be_bytes(),
        clock_root,
        &maximum_height.to_be_bytes(),
    ]);
    format!("cc1_{}", hex(&root))
}

pub(crate) fn compute_context_root(
    context: &ContextFixture,
    lineages: &[LineageDefinition],
) -> Result<String, String> {
    let entries = expand_entries(context)?;
    let empty = empty_hashes();
    let (clock_root, max_height) = trie_hash(&entries, 0, &empty, None)?;
    let lineage = lineages
        .iter()
        .find(|lineage| lineage.label == context.lineage)
        .ok_or_else(|| "context lineage is not registered".to_owned())?;
    let epoch =
        canonical_u64(&context.epoch).ok_or_else(|| "context epoch is not canonical".to_owned())?;
    Ok(context_digest(lineage, epoch, &clock_root, max_height))
}

pub(crate) fn canonical_empty_hashes() -> Vec<String> {
    empty_hashes().iter().map(|value| hex(value)).collect()
}

#[derive(Clone, Copy)]
struct SparseNode {
    hash: [u8; 32],
    maximum_height: u64,
}

fn actor_path(actor: &[u8; 16]) -> String {
    (0..128)
        .map(|depth| char::from(b'0' + actor_bit(actor, depth)))
        .collect()
}

fn materialize_trie(
    entries: &[ContextEntry],
    depth: usize,
    path: &mut String,
    empty: &[[u8; 32]],
    nodes: &mut BTreeMap<String, SparseNode>,
) -> Result<SparseNode, String> {
    if entries.is_empty() {
        return Ok(SparseNode {
            hash: empty[depth],
            maximum_height: 0,
        });
    }
    if depth == 128 {
        if entries.len() != 1 {
            return Err("duplicate actor leaf".to_owned());
        }
        let entry = &entries[0];
        let node = SparseNode {
            hash: digest(&[
                &[0],
                &entry.actor,
                &entry.counter.to_be_bytes(),
                &entry.height.to_be_bytes(),
            ]),
            maximum_height: entry.height,
        };
        nodes.insert(path.clone(), node);
        return Ok(node);
    }
    let split = entries.partition_point(|entry| actor_bit(&entry.actor, depth) == 0);
    path.push('0');
    let left = materialize_trie(&entries[..split], depth + 1, path, empty, nodes)?;
    path.pop();
    path.push('1');
    let right = materialize_trie(&entries[split..], depth + 1, path, empty, nodes)?;
    path.pop();
    let maximum_height = left.maximum_height.max(right.maximum_height);
    let node = SparseNode {
        hash: digest(&[
            &[1, depth as u8],
            &left.hash,
            &right.hash,
            &maximum_height.to_be_bytes(),
        ]),
        maximum_height,
    };
    nodes.insert(path.clone(), node);
    Ok(node)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SparseAdvance {
    pub(crate) initial_root: String,
    pub(crate) advanced_root: String,
    pub(crate) metrics: SparseMetrics,
}

#[derive(Clone, Copy)]
struct SparseTarget {
    actor: [u8; 16],
    counter: u64,
    height: u64,
}

fn advance_materialized_trie(
    target: SparseTarget,
    nodes: &BTreeMap<String, SparseNode>,
    empty: &[[u8; 32]],
    metrics: &mut SparseMetrics,
) -> Result<SparseNode, String> {
    let path = actor_path(&target.actor);
    metrics.node_reads += 1;
    if !nodes.contains_key(&path) {
        return Err("scale target leaf is missing".to_owned());
    }
    let mut current = SparseNode {
        hash: digest(&[
            &[0],
            &target.actor,
            &target.counter.to_be_bytes(),
            &target.height.to_be_bytes(),
        ]),
        maximum_height: target.height,
    };
    metrics.hashes += 1;
    metrics.allocations += 1;
    for depth in (0..128).rev() {
        let parent = &path[..depth];
        let target_bit = path.as_bytes()[depth];
        let sibling_path = format!("{parent}{}", if target_bit == b'0' { '1' } else { '0' });
        metrics.node_reads += 1;
        let sibling = nodes.get(&sibling_path).copied().unwrap_or(SparseNode {
            hash: empty[depth + 1],
            maximum_height: 0,
        });
        let (left, right) = if target_bit == b'0' {
            (current, sibling)
        } else {
            (sibling, current)
        };
        let maximum_height = left.maximum_height.max(right.maximum_height);
        current = SparseNode {
            hash: digest(&[
                &[1, depth as u8],
                &left.hash,
                &right.hash,
                &maximum_height.to_be_bytes(),
            ]),
            maximum_height,
        };
        metrics.hashes += 1;
        metrics.allocations += 1;
    }
    Ok(current)
}

pub(crate) fn measure_sparse_advance(
    scale: &SparseScale,
    lineages: &[LineageDefinition],
    full_rebuild: bool,
) -> Result<SparseAdvance, String> {
    let context = ContextFixture {
        name: "scale".to_owned(),
        lineage: scale.lineage.clone(),
        epoch: scale.epoch.clone(),
        entry_runs: vec![ContextEntryRun {
            start_actor_id: scale.start_actor_id.clone(),
            count: scale.actor_count,
            through_counter: scale.through_counter.clone(),
            terminal_height: scale.terminal_height.clone(),
        }],
        expected_root: scale.expected_initial_root.clone(),
    };
    let mut entries = expand_entries(&context)?;
    let lineage = lineages
        .iter()
        .find(|lineage| lineage.label == scale.lineage)
        .ok_or_else(|| "scale lineage is not registered".to_owned())?;
    let epoch = canonical_u64(&scale.epoch).ok_or_else(|| "scale epoch is invalid".to_owned())?;
    let empty = empty_hashes();
    let mut nodes = BTreeMap::new();
    let initial_clock = materialize_trie(&entries, 0, &mut String::new(), &empty, &mut nodes)?;
    let initial_root = context_digest(
        lineage,
        epoch,
        &initial_clock.hash,
        initial_clock.maximum_height,
    );
    let target = entries
        .get_mut(scale.advance_actor_offset)
        .ok_or_else(|| "scale target is missing".to_owned())?;
    target.counter = canonical_u64(&scale.advance_through_counter)
        .ok_or_else(|| "scale counter is invalid".to_owned())?;
    target.height = canonical_u64(&scale.advance_terminal_height)
        .ok_or_else(|| "scale height is invalid".to_owned())?;
    let target = SparseTarget {
        actor: target.actor,
        counter: target.counter,
        height: target.height,
    };
    let mut metrics = SparseMetrics {
        node_reads: 0,
        hashes: 0,
        allocations: 0,
    };
    let advanced_clock = if full_rebuild {
        let (hash, maximum_height) = trie_hash(&entries, 0, &empty, Some(&mut metrics))?;
        SparseNode {
            hash,
            maximum_height,
        }
    } else {
        advance_materialized_trie(target, &nodes, &empty, &mut metrics)?
    };
    Ok(SparseAdvance {
        initial_root,
        advanced_root: context_digest(
            lineage,
            epoch,
            &advanced_clock.hash,
            advanced_clock.maximum_height,
        ),
        metrics,
    })
}

pub(crate) fn derive_causal_height(context: &ContextFixture) -> Result<HeightExpected, String> {
    let maximum = expand_entries(context)?
        .iter()
        .map(|entry| entry.height)
        .max()
        .unwrap_or(0);
    Ok(maximum.checked_add(1).map_or_else(
        || HeightExpected::Rejected {
            code: "limitExceeded".to_owned(),
            writes: 0,
        },
        |height| HeightExpected::Derived {
            causal_height: height.to_string(),
        },
    ))
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}
