#![allow(
    clippy::format_collect,
    clippy::manual_is_multiple_of,
    clippy::struct_field_names,
    clippy::too_many_lines,
    clippy::unnecessary_sort_by,
    reason = "the independent full-fold oracle mirrors exact fixture root names and one closed canonical derivation"
)]

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[path = "support/native_order_topology.rs"]
mod native_order_topology;
use native_order_topology::{
    execute_restore_probe, Fixture as OrderFixture, Mutant as OrderMutant,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Fixture {
    format: String,
    status: String,
    canonical_roots: Vec<Vector>,
    split_scope_restore: SplitScopeRestore,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scope {
    lineage: FieldLineage,
    epoch: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum FieldLineage {
    Final {
        table: String,
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        digest_hex: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NodeRef {
    family: String,
    codec: u16,
    canonical_length: usize,
    root_hash: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReusableRoots {
    state_root: NodeRef,
    page_directory_root: NodeRef,
    order_directory_root: NodeRef,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SplitScopeRestore {
    lineage: FieldLineage,
    source_epoch: String,
    restored_epoch: String,
    actor_clock_root_hash_hex: String,
    actor_clock_root_height: String,
    source_roots: ReusableRoots,
    restored_roots: ReusableRoots,
    nested_restore_roots: ReusableRoots,
    bounded_transitions: BoundedTransitions,
    expected: SplitScopeExpected,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BoundedTransitions {
    restore_state_page_order_node_writes: usize,
    first_post_restore_edit: FirstPostRestoreEdit,
    whole_lineage_rewrite_mutant: RewriteMutant,
    stale_old_epoch: StaleOldEpoch,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FirstPostRestoreEdit {
    source_order_directory_root_hex: String,
    restored_order_directory_root_hex: String,
    edited_order_directory_root_hex: String,
    nodes_read: usize,
    nodes_written: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RewriteMutant {
    nodes_written: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StaleOldEpoch {
    presented_epoch: String,
    active_epoch: String,
    disposition: String,
    settlement_causal_scope_hex: String,
    current_causal_scope_writes: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SplitScopeExpected {
    state_scope_hex: String,
    source_causal_scope_hex: String,
    restored_causal_scope_hex: String,
    source_context_digest_hex: String,
    restored_context_digest_hex: String,
    byte_identical_root_reuse: bool,
    nested_overlay_depth: u8,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettlementFact {
    group_id_hex: String,
    outer_owner_hex: String,
    causal_height: String,
    author_context_root_hex: String,
    canonical_group_length: u32,
    group_fingerprint_hex: String,
    disposition: u8,
    applied_kind: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Generator {
    count: usize,
    first_actor_byte: u8,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestoreOrigin {
    rev_id: String,
    source_epoch: String,
    source_through_commit_ts: Option<String>,
    source_entry_count: String,
    source_prefix_digest_hex: String,
    source_context_root_hex: String,
    source_clock_root: NodeRef,
    source_maximum_height: String,
    source_state_root: NodeRef,
    source_page_directory_root: NodeRef,
    source_order_directory_root: NodeRef,
    source_settlement_root: NodeRef,
    source_retention_root_hex: String,
    source_semantic_root_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Vector {
    name: String,
    scope: Scope,
    through_commit_ts: Option<String>,
    entry_count: String,
    prefix_digest_hex: String,
    context_root_hex: String,
    clock_root: NodeRef,
    maximum_height: String,
    state_root: NodeRef,
    page_directory_root: NodeRef,
    order_directory_root: NodeRef,
    settlement_facts: Vec<SettlementFact>,
    generated_settlement_facts: Generator,
    root_kind: u8,
    restore_origin: Option<RestoreOrigin>,
    expected: Roots,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Page {
    prefix_bits: usize,
    prefix_hex: String,
    record_count: usize,
    node_ref: NodeRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TreeNode {
    kind: String,
    prefix_bits: usize,
    prefix_hex: String,
    record_count: usize,
    node_ref: NodeRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Roots {
    settlement_pages: Vec<Page>,
    settlement_tree_nodes: Vec<TreeNode>,
    settlement_tree_root: NodeRef,
    settlement_root_bytes_hex: String,
    settlement_root: NodeRef,
    root_kind_hex: String,
    restore_origin_bytes_hex: String,
    retention_preimage_hex: String,
    retention_root_hex: String,
    semantic_preimage_hex: String,
    semantic_root_hex: String,
}

fn fixture() -> Fixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/crdt/v1/hosted/native-component.json");
    let native: serde_json::Value =
        serde_json::from_slice(&fs::read(path).expect("native fixture")).expect("native JSON");
    serde_json::from_value(native["fullFoldBase"].clone()).expect("strict full fold fixture")
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|value| format!("{value:02x}")).collect()
}
fn raw(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
        .collect()
}
fn vu32(mut value: usize) -> Vec<u8> {
    let mut output = Vec::new();
    loop {
        let mut byte = u8::try_from(value & 0x7f).unwrap();
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        output.push(byte);
        if value == 0 {
            return output;
        }
    }
}
fn u64_value(value: &str) -> u64 {
    value.parse().expect("canonical u64 fixture")
}
fn i64_value(value: &str) -> i64 {
    value.parse().expect("canonical i64 fixture")
}
fn lineage_key(lineage: &FieldLineage) -> Vec<u8> {
    let mut body = Vec::new();
    let kind = match lineage {
        FieldLineage::Final {
            table,
            hosted_row_id,
            field,
        } => {
            for part in [table, hosted_row_id, field] {
                body.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
                body.extend_from_slice(part.as_bytes());
            }
            0
        }
        FieldLineage::Provisional { digest_hex } => {
            let digest = raw(digest_hex);
            assert_eq!(digest.len(), 32);
            body.extend_from_slice(&digest);
            1
        }
    };
    let mut key_preimage = b"convex-crdt/field-lineage-key/v1\0".to_vec();
    key_preimage.push(kind);
    key_preimage.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    key_preimage.extend_from_slice(&body);
    hash(&key_preimage).to_vec()
}
fn scope(value: &Scope) -> Vec<u8> {
    let mut output = lineage_key(&value.lineage);
    output.extend_from_slice(&u64_value(&value.epoch).to_be_bytes());
    output
}
fn family_tag(family: &str) -> u8 {
    match family {
        "clock" => 0,
        "state" => 1,
        "directory" => 2,
        "settlement" => 3,
        "visibility" => 4,
        "register" => 7,
        _ => panic!("unknown node family"),
    }
}
fn encode_ref(value: &NodeRef) -> Vec<u8> {
    let mut output = vec![family_tag(&value.family)];
    output.extend_from_slice(&value.codec.to_be_bytes());
    output.extend_from_slice(&u32::try_from(value.canonical_length).unwrap().to_be_bytes());
    output.extend_from_slice(&raw(&value.root_hash));
    output
}
fn node_ref(family: &str, bytes: &[u8]) -> NodeRef {
    let mut preimage = b"convex-crdt/node-content/v1\0".to_vec();
    preimage.push(family_tag(family));
    preimage.extend_from_slice(&1_u16.to_be_bytes());
    preimage.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    preimage.extend_from_slice(bytes);
    NodeRef {
        family: family.to_owned(),
        codec: 1,
        canonical_length: bytes.len(),
        root_hash: hex(&hash(&preimage)),
    }
}
fn fact_bytes(fact: &SettlementFact) -> Vec<u8> {
    assert_eq!(fact.disposition == 0, fact.applied_kind.is_some());
    assert!(fact.disposition <= 6, "durably reachable disposition");
    let mut output = raw(&fact.outer_owner_hex);
    output.extend_from_slice(&u64_value(&fact.causal_height).to_be_bytes());
    output.extend_from_slice(&raw(&fact.author_context_root_hex));
    output.extend_from_slice(&fact.canonical_group_length.to_be_bytes());
    output.extend_from_slice(&raw(&fact.group_fingerprint_hex));
    output.push(fact.disposition);
    if let Some(kind) = &fact.applied_kind {
        output.push(match kind.as_str() {
            "ordinary" => 0,
            "visibility" => 1,
            _ => panic!("kind"),
        });
    }
    output
}
fn generated_facts(generator: Generator) -> Vec<SettlementFact> {
    (0..generator.count)
        .map(|offset| {
            let actor = u8::try_from(usize::from(generator.first_actor_byte) + offset)
                .expect("actor overflow");
            let index = u16::from(actor).to_be_bytes();
            let context = [
                b"convex-crdt/generated-settlement-context/v1\0".as_slice(),
                &index,
            ]
            .concat();
            let fingerprint = [
                b"convex-crdt/generated-settlement-fingerprint/v1\0".as_slice(),
                &index,
            ]
            .concat();
            let applied = actor % 2 == 0;
            SettlementFact {
                group_id_hex: format!("{}{actor:02x}{}01", "00".repeat(15), "00".repeat(7)),
                outer_owner_hex: format!("{actor:02x}").repeat(32),
                causal_height: actor.to_string(),
                author_context_root_hex: hex(&hash(&context)),
                canonical_group_length: 100 + u32::from(actor),
                group_fingerprint_hex: hex(&hash(&fingerprint)),
                disposition: u8::from(!applied),
                applied_kind: applied.then(|| "ordinary".to_owned()),
            }
        })
        .collect()
}

#[derive(Clone)]
struct Record {
    group_id: Vec<u8>,
    route: [u8; 32],
    frame: Vec<u8>,
}
fn route(group_id: &[u8]) -> [u8; 32] {
    hash(&[b"convex-crdt/page-route/v1\0".as_slice(), &[3], group_id].concat())
}
fn prefix(route: &[u8; 32], bits: usize) -> Vec<u8> {
    let mut output = route[..bits.div_ceil(8)].to_vec();
    if bits % 8 != 0 {
        *output.last_mut().unwrap() &= 0xff << (8 - bits % 8);
    }
    output
}
fn page_bytes(scope_value: &Scope, records: &[Record], bits: usize) -> Vec<u8> {
    let mut output = b"convex-crdt/family-page/v1\0".to_vec();
    output.extend_from_slice(&scope(scope_value));
    output.extend_from_slice(&[3, 0]);
    output.extend_from_slice(&u16::try_from(bits).unwrap().to_be_bytes());
    output.extend_from_slice(&prefix(&records[0].route, bits));
    output.extend_from_slice(&vu32(records.len()));
    let mut offset = 0_u32;
    for record in records {
        output.extend_from_slice(&offset.to_be_bytes());
        offset = offset
            .checked_add(u32::try_from(record.frame.len()).unwrap())
            .unwrap();
    }
    for record in records {
        output.extend_from_slice(&record.frame);
    }
    output
}
fn partition(scope_value: &Scope, records: &[Record], depth: usize) -> Vec<Page> {
    if records.is_empty() {
        return Vec::new();
    }
    let bytes = page_bytes(scope_value, records, depth);
    if bytes.len() <= 16_384 || records.len() == 1 || depth == 256 {
        assert!(bytes.len() <= 32_768);
        return vec![Page {
            prefix_bits: depth,
            prefix_hex: hex(&prefix(&records[0].route, depth)),
            record_count: records.len(),
            node_ref: node_ref("settlement", &bytes),
        }];
    }
    let (left, right): (Vec<_>, Vec<_>) = records
        .iter()
        .cloned()
        .partition(|record| (record.route[depth / 8] >> (7 - depth % 8)) & 1 == 0);
    let mut output = partition(scope_value, &left, depth + 1);
    output.extend(partition(scope_value, &right, depth + 1));
    output
}

fn padded_page_prefix(page: &Page) -> [u8; 32] {
    let prefix = raw(&page.prefix_hex);
    let mut output = [0_u8; 32];
    output[..prefix.len()].copy_from_slice(&prefix);
    output
}

fn route_bit(value: &[u8; 32], depth: usize) -> u8 {
    (value[depth / 8] >> (7 - depth % 8)) & 1
}

fn common_page_prefix(pages: &[Page]) -> usize {
    if pages.len() == 1 {
        return pages[0].prefix_bits;
    }
    let first = padded_page_prefix(&pages[0]);
    let last = padded_page_prefix(pages.last().unwrap());
    let limit = pages.iter().map(|page| page.prefix_bits).min().unwrap();
    (0..limit)
        .take_while(|depth| route_bit(&first, *depth) == route_bit(&last, *depth))
        .count()
}

fn tree_bytes(
    scope_value: &Scope,
    kind: u8,
    prefix_bits: usize,
    prefix_value: &[u8],
    record_count: usize,
    refs: &[NodeRef],
) -> Vec<u8> {
    let mut output = b"convex-crdt/page-tree-node/v1\0".to_vec();
    output.extend_from_slice(&scope(scope_value));
    output.extend_from_slice(&[3, 0, kind]);
    output.extend_from_slice(&u16::try_from(prefix_bits).unwrap().to_be_bytes());
    output.extend_from_slice(prefix_value);
    output.extend_from_slice(&vu32(record_count));
    for reference in refs {
        output.extend_from_slice(&encode_ref(reference));
    }
    output
}

fn build_tree(scope_value: &Scope, pages: &[Page]) -> (NodeRef, Vec<TreeNode>) {
    assert!(!pages.is_empty());
    if pages.len() == 1 {
        let page = &pages[0];
        let bytes = tree_bytes(
            scope_value,
            0,
            page.prefix_bits,
            &raw(&page.prefix_hex),
            page.record_count,
            std::slice::from_ref(&page.node_ref),
        );
        let reference = node_ref("directory", &bytes);
        return (
            reference.clone(),
            vec![TreeNode {
                kind: "leaf".to_owned(),
                prefix_bits: page.prefix_bits,
                prefix_hex: page.prefix_hex.clone(),
                record_count: page.record_count,
                node_ref: reference,
            }],
        );
    }
    let prefix_bits = common_page_prefix(pages);
    let (left_pages, right_pages): (Vec<_>, Vec<_>) = pages
        .iter()
        .cloned()
        .partition(|page| route_bit(&padded_page_prefix(page), prefix_bits) == 0);
    assert!(!left_pages.is_empty() && !right_pages.is_empty());
    let (left_root, mut nodes) = build_tree(scope_value, &left_pages);
    let (right_root, right_nodes) = build_tree(scope_value, &right_pages);
    nodes.extend(right_nodes);
    let first = padded_page_prefix(&pages[0]);
    let prefix_value = prefix(&first, prefix_bits);
    let record_count = pages.iter().map(|page| page.record_count).sum();
    let bytes = tree_bytes(
        scope_value,
        1,
        prefix_bits,
        &prefix_value,
        record_count,
        &[left_root, right_root],
    );
    let reference = node_ref("directory", &bytes);
    nodes.push(TreeNode {
        kind: "branch".to_owned(),
        prefix_bits,
        prefix_hex: hex(&prefix_value),
        record_count,
        node_ref: reference.clone(),
    });
    (reference, nodes)
}

fn derive(vector: &Vector) -> Roots {
    let mut facts = vector.settlement_facts.clone();
    facts.extend(generated_facts(vector.generated_settlement_facts));
    facts.sort_by(|left, right| raw(&left.group_id_hex).cmp(&raw(&right.group_id_hex)));
    let original_len = facts.len();
    facts.dedup_by(|left, right| left.group_id_hex == right.group_id_hex);
    assert_eq!(facts.len(), original_len);
    let mut records = facts
        .iter()
        .map(|fact| {
            let group_id = raw(&fact.group_id_hex);
            let routed = route(&group_id);
            let payload = fact_bytes(fact);
            let mut body = routed.to_vec();
            body.extend_from_slice(&vu32(group_id.len()));
            body.extend_from_slice(&group_id);
            body.extend_from_slice(&[0; 33]);
            body.push(0);
            body.extend_from_slice(&vu32(payload.len()));
            body.extend_from_slice(&payload);
            let mut frame = vu32(body.len());
            frame.extend(body);
            Record {
                group_id,
                route: routed,
                frame,
            }
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        left.route
            .cmp(&right.route)
            .then_with(|| left.group_id.cmp(&right.group_id))
    });
    let pages = partition(&vector.scope, &records, 0);
    let (settlement_tree_root, settlement_tree_nodes) = build_tree(&vector.scope, &pages);
    let mut settlement_bytes = b"convex-crdt/settlement-root/v1\0".to_vec();
    settlement_bytes.extend_from_slice(&scope(&vector.scope));
    settlement_bytes.extend_from_slice(&u64::try_from(facts.len()).unwrap().to_be_bytes());
    settlement_bytes.extend_from_slice(&encode_ref(&settlement_tree_root));
    let settlement_root = node_ref("settlement", &settlement_bytes);
    let restore_bytes = vector
        .restore_origin
        .as_ref()
        .map_or_else(Vec::new, |origin| {
            let mut output = u16::try_from(origin.rev_id.len())
                .unwrap()
                .to_be_bytes()
                .to_vec();
            output.extend_from_slice(origin.rev_id.as_bytes());
            output.extend_from_slice(&u64_value(&origin.source_epoch).to_be_bytes());
            output.push(u8::from(origin.source_through_commit_ts.is_some()));
            if let Some(through) = &origin.source_through_commit_ts {
                output.extend_from_slice(&i64_value(through).to_be_bytes());
            }
            output.extend_from_slice(&u64_value(&origin.source_entry_count).to_be_bytes());
            output.extend_from_slice(&raw(&origin.source_prefix_digest_hex));
            output.extend_from_slice(&raw(&origin.source_context_root_hex));
            output.extend_from_slice(&encode_ref(&origin.source_clock_root));
            output.extend_from_slice(&encode_ref(&origin.source_state_root));
            output.extend_from_slice(&encode_ref(&origin.source_page_directory_root));
            output.extend_from_slice(&encode_ref(&origin.source_order_directory_root));
            output.extend_from_slice(&encode_ref(&origin.source_settlement_root));
            output.extend_from_slice(&u64_value(&origin.source_maximum_height).to_be_bytes());
            output.extend_from_slice(&raw(&origin.source_retention_root_hex));
            output.extend_from_slice(&raw(&origin.source_semantic_root_hex));
            output
        });
    let mut retention = b"convex-crdt/epoch-retention/v1\0".to_vec();
    retention.extend_from_slice(&scope(&vector.scope));
    retention.push(vector.root_kind);
    retention.push(u8::from(vector.restore_origin.is_some()));
    retention.extend_from_slice(&restore_bytes);
    let retention_root = hash(&retention);
    let mut semantic = b"convex-crdt/full-fold-base/v1\0".to_vec();
    semantic.extend_from_slice(&scope(&vector.scope));
    semantic.push(u8::from(vector.through_commit_ts.is_some()));
    if let Some(through) = &vector.through_commit_ts {
        semantic.extend_from_slice(&i64_value(through).to_be_bytes());
    }
    semantic.extend_from_slice(&u64_value(&vector.entry_count).to_be_bytes());
    semantic.extend_from_slice(&raw(&vector.prefix_digest_hex));
    semantic.extend_from_slice(&raw(&vector.context_root_hex));
    semantic.extend_from_slice(&encode_ref(&vector.clock_root));
    semantic.extend_from_slice(&u64_value(&vector.maximum_height).to_be_bytes());
    semantic.extend_from_slice(&encode_ref(&vector.state_root));
    semantic.extend_from_slice(&encode_ref(&vector.page_directory_root));
    semantic.extend_from_slice(&encode_ref(&vector.order_directory_root));
    semantic.extend_from_slice(&encode_ref(&settlement_root));
    semantic.extend_from_slice(&retention_root);
    Roots {
        settlement_pages: pages,
        settlement_tree_nodes,
        settlement_tree_root,
        settlement_root_bytes_hex: hex(&settlement_bytes),
        settlement_root,
        root_kind_hex: format!("{:02x}", vector.root_kind),
        restore_origin_bytes_hex: hex(&restore_bytes),
        retention_preimage_hex: hex(&retention),
        retention_root_hex: hex(&retention_root),
        semantic_preimage_hex: hex(&semantic),
        semantic_root_hex: hex(&hash(&semantic)),
    }
}

fn derive_split_scope(vector: &SplitScopeRestore) -> SplitScopeExpected {
    let state_scope = lineage_key(&vector.lineage);
    let mut source_scope = state_scope.clone();
    source_scope.extend_from_slice(&u64_value(&vector.source_epoch).to_be_bytes());
    let mut restored_scope = state_scope.clone();
    restored_scope.extend_from_slice(&u64_value(&vector.restored_epoch).to_be_bytes());
    let context = |scope: &[u8]| {
        let mut preimage = vec![3];
        preimage.extend_from_slice(b"convex-crdt-context/v1");
        preimage.extend_from_slice(scope);
        preimage.extend_from_slice(&raw(&vector.actor_clock_root_hash_hex));
        preimage.extend_from_slice(&u64_value(&vector.actor_clock_root_height).to_be_bytes());
        hex(&hash(&preimage))
    };
    SplitScopeExpected {
        state_scope_hex: hex(&state_scope),
        source_causal_scope_hex: hex(&source_scope),
        restored_causal_scope_hex: hex(&restored_scope),
        source_context_digest_hex: context(&source_scope),
        restored_context_digest_hex: context(&restored_scope),
        byte_identical_root_reuse: vector.source_roots == vector.restored_roots
            && vector.source_roots == vector.nested_restore_roots,
        nested_overlay_depth: 0,
    }
}

fn derive_stale_old_epoch(vector: &SplitScopeRestore) -> StaleOldEpoch {
    assert_ne!(vector.source_epoch, vector.restored_epoch);
    let mut old_scope = lineage_key(&vector.lineage);
    old_scope.extend_from_slice(&u64_value(&vector.source_epoch).to_be_bytes());
    StaleOldEpoch {
        presented_epoch: vector.source_epoch.clone(),
        active_epoch: vector.restored_epoch.clone(),
        disposition: "staleEpoch".to_owned(),
        settlement_causal_scope_hex: hex(&old_scope),
        current_causal_scope_writes: 0,
    }
}

#[test]
fn independent_rust_subject_derives_registered_full_fold_bytes() {
    let fixture = fixture();
    assert_eq!(fixture.format, "convex-crdt-full-fold-base/v1");
    assert_eq!(fixture.status, "reference-contract");
    for vector in &fixture.canonical_roots {
        assert_eq!(derive(vector), vector.expected, "{}", vector.name);
        assert!(vector.expected.settlement_pages.len() > 1);
        assert_eq!(vector.root_kind, 5);
    }
}

#[test]
fn strict_decoder_rejects_removed_toy_scenario_surface() {
    let fixture = fixture();
    let mut value = serde_json::to_value(&fixture.canonical_roots[0].expected).unwrap();
    value["labelHash"] = serde_json::json!("forbidden");
    assert!(serde_json::from_value::<Roots>(value).is_err());
}

#[test]
fn split_scope_restore_reuses_state_roots_and_changes_causal_context() {
    let fixture = fixture();
    let actual = derive_split_scope(&fixture.split_scope_restore);
    assert_eq!(actual, fixture.split_scope_restore.expected);
    assert_ne!(
        actual.source_context_digest_hex,
        actual.restored_context_digest_hex
    );
    assert!(actual.byte_identical_root_reuse);
    assert_eq!(actual.nested_overlay_depth, 0);
    assert_eq!(
        fixture
            .split_scope_restore
            .bounded_transitions
            .restore_state_page_order_node_writes,
        0
    );
    assert_eq!(
        derive_stale_old_epoch(&fixture.split_scope_restore),
        fixture
            .split_scope_restore
            .bounded_transitions
            .stale_old_epoch
    );
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/crdt/v1/hosted/native-component.json");
    let native: serde_json::Value =
        serde_json::from_slice(&fs::read(path).expect("native fixture")).expect("native JSON");
    let order: OrderFixture =
        serde_json::from_value(native["orderTopology"].clone()).expect("strict order fixture");
    let state_scope = &fixture.split_scope_restore.expected.state_scope_hex;
    let proof = execute_restore_probe(state_scope, order.limits, None).expect("restore COW proof");
    let expected = &fixture
        .split_scope_restore
        .bounded_transitions
        .first_post_restore_edit;
    assert_eq!(proof.source_root, expected.source_order_directory_root_hex);
    assert_eq!(
        proof.restored_root,
        expected.restored_order_directory_root_hex
    );
    assert_eq!(proof.edited_root, expected.edited_order_directory_root_hex);
    assert_eq!(proof.edit_reads, expected.nodes_read);
    assert_eq!(proof.edit_writes, expected.nodes_written);
    assert_eq!(proof.restore_writes, 0);
    let mutant = execute_restore_probe(
        state_scope,
        order.limits,
        Some(OrderMutant::WholeTreeRebuild),
    )
    .expect("whole-lineage rewrite mutant");
    assert_eq!(
        mutant.edit_writes,
        fixture
            .split_scope_restore
            .bounded_transitions
            .whole_lineage_rewrite_mutant
            .nodes_written
    );
    assert!(mutant.edit_writes > proof.edit_writes);
}
