#![allow(
    clippy::format_collect,
    clippy::struct_field_names,
    clippy::too_many_lines,
    reason = "the fixture adapter mirrors exact fixture root names around the promoted derivation"
)]

use std::{fs, path::PathBuf};

use convex_crdt::checkpoint::{
    self, AppliedKind, CausalScope, ClockRoot, EpochRetention, FeedPrefix, FieldLineage,
    FullFoldBase, NodeFamily, SettlementDisposition,
};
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
    lineage: FixtureLineage,
    epoch: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum FixtureLineage {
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
    lineage: FixtureLineage,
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|value| format!("{value:02x}")).collect()
}
fn raw(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
        .collect()
}
fn raw32(value: &str) -> [u8; 32] {
    raw(value).try_into().expect("32-byte fixture hex")
}
fn u64_value(value: &str) -> u64 {
    value.parse().expect("canonical u64 fixture")
}
fn i64_value(value: &str) -> i64 {
    value.parse().expect("canonical i64 fixture")
}
fn lineage(value: &FixtureLineage) -> FieldLineage {
    match value {
        FixtureLineage::Final {
            table,
            hosted_row_id,
            field,
        } => FieldLineage::Final {
            table: table.clone(),
            hosted_row_id: hosted_row_id.clone(),
            field: field.clone(),
        },
        FixtureLineage::Provisional { digest_hex } => FieldLineage::Provisional {
            digest: raw32(digest_hex),
        },
    }
}
fn scope(value: &Scope) -> CausalScope {
    CausalScope::new(&lineage(&value.lineage), u64_value(&value.epoch))
}
fn family(name: &str) -> NodeFamily {
    match name {
        "clock" => NodeFamily::Clock,
        "state" => NodeFamily::State,
        "directory" => NodeFamily::Directory,
        "settlement" => NodeFamily::Settlement,
        "visibility" => NodeFamily::Visibility,
        "register" => NodeFamily::Register,
        _ => panic!("unknown node family"),
    }
}
fn family_name(value: NodeFamily) -> &'static str {
    match value {
        NodeFamily::Clock => "clock",
        NodeFamily::State => "state",
        NodeFamily::Directory => "directory",
        NodeFamily::Settlement => "settlement",
        NodeFamily::Visibility => "visibility",
        NodeFamily::Register => "register",
        _ => panic!("family outside fixture surface"),
    }
}
fn node_ref(value: &NodeRef) -> checkpoint::NodeRef {
    checkpoint::NodeRef {
        family: family(&value.family),
        codec: value.codec,
        canonical_length: u32::try_from(value.canonical_length).expect("bounded length"),
        root_hash: raw32(&value.root_hash),
    }
}
fn fixture_ref(value: checkpoint::NodeRef) -> NodeRef {
    NodeRef {
        family: family_name(value.family).to_owned(),
        codec: value.codec,
        canonical_length: value.canonical_length as usize,
        root_hash: hex(&value.root_hash),
    }
}
fn fact(value: &SettlementFact) -> checkpoint::SettlementFact {
    assert_eq!(value.disposition == 0, value.applied_kind.is_some());
    let disposition = match (value.disposition, value.applied_kind.as_deref()) {
        (0, Some("ordinary")) => SettlementDisposition::Applied(AppliedKind::Ordinary),
        (0, Some("visibility")) => SettlementDisposition::Applied(AppliedKind::Visibility),
        (1, None) => SettlementDisposition::StaleEpoch,
        (2, None) => SettlementDisposition::LimitExceeded,
        (3, None) => SettlementDisposition::DependencyRejected,
        (4, None) => SettlementDisposition::DependencyExcluded,
        (5, None) => SettlementDisposition::InvalidGroup,
        (6, None) => SettlementDisposition::BundleRejected,
        _ => panic!("durably reachable disposition"),
    };
    checkpoint::SettlementFact {
        group_id: raw(&value.group_id_hex)
            .try_into()
            .expect("24-byte group id"),
        outer_owner: raw32(&value.outer_owner_hex),
        causal_height: u64_value(&value.causal_height),
        author_context_root: raw32(&value.author_context_root_hex),
        canonical_group_length: value.canonical_group_length,
        group_fingerprint: raw32(&value.group_fingerprint_hex),
        disposition,
    }
}
fn generated_facts(generator: Generator) -> Vec<checkpoint::SettlementFact> {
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
            let mut group_id = [0_u8; 24];
            group_id[15] = actor;
            group_id[23] = 1;
            checkpoint::SettlementFact {
                group_id,
                outer_owner: [actor; 32],
                causal_height: u64::from(actor),
                author_context_root: Sha256::digest(&context).into(),
                canonical_group_length: 100 + u32::from(actor),
                group_fingerprint: Sha256::digest(&fingerprint).into(),
                disposition: if applied {
                    SettlementDisposition::Applied(AppliedKind::Ordinary)
                } else {
                    SettlementDisposition::StaleEpoch
                },
            }
        })
        .collect()
}
fn restore_origin(value: &RestoreOrigin) -> checkpoint::RestoreOrigin {
    checkpoint::RestoreOrigin {
        rev_id: value.rev_id.clone(),
        source_epoch: u64_value(&value.source_epoch),
        source_through_commit_ts: value.source_through_commit_ts.as_deref().map(i64_value),
        source_entry_count: u64_value(&value.source_entry_count),
        source_prefix_digest: raw32(&value.source_prefix_digest_hex),
        source_context_root: raw32(&value.source_context_root_hex),
        source_clock_root: node_ref(&value.source_clock_root),
        source_state_root: node_ref(&value.source_state_root),
        source_page_directory_root: node_ref(&value.source_page_directory_root),
        source_order_directory_root: node_ref(&value.source_order_directory_root),
        source_settlement_root: node_ref(&value.source_settlement_root),
        source_maximum_height: u64_value(&value.source_maximum_height),
        source_retention_root: raw32(&value.source_retention_root_hex),
        source_semantic_root: raw32(&value.source_semantic_root_hex),
    }
}

fn facts_of(vector: &Vector) -> Vec<checkpoint::SettlementFact> {
    let mut facts = vector.settlement_facts.iter().map(fact).collect::<Vec<_>>();
    facts.extend(generated_facts(vector.generated_settlement_facts));
    facts
}

fn derive(vector: &Vector) -> (checkpoint::Fold, Roots) {
    derive_from(vector, &facts_of(vector))
}

fn derive_from(vector: &Vector, facts: &[checkpoint::SettlementFact]) -> (checkpoint::Fold, Roots) {
    let retention = EpochRetention {
        root_kind: vector.root_kind,
        restore_origin: vector.restore_origin.as_ref().map(restore_origin),
    };
    let restore_origin_bytes_hex = retention
        .restore_origin
        .as_ref()
        .map_or_else(String::new, |origin| hex(&origin.encode()));
    let derived_scope = scope(&vector.scope);
    let fold = checkpoint::fold(
        derived_scope,
        FeedPrefix {
            through_commit_ts: vector.through_commit_ts.as_deref().map(i64_value),
            entry_count: u64_value(&vector.entry_count),
            prefix_digest: raw32(&vector.prefix_digest_hex),
            context_root: raw32(&vector.context_root_hex),
            state_root: node_ref(&vector.state_root),
            page_directory_root: node_ref(&vector.page_directory_root),
            order_directory_root: node_ref(&vector.order_directory_root),
        },
        node_ref(&vector.clock_root),
        u64_value(&vector.maximum_height),
        facts,
        retention,
    )
    .expect("promoted fold");
    let roots = Roots {
        settlement_pages: fold
            .settlement
            .pages
            .iter()
            .map(|page| Page {
                prefix_bits: page.prefix_bits,
                prefix_hex: hex(&page.prefix),
                record_count: page.record_count,
                node_ref: fixture_ref(page.node_ref),
            })
            .collect(),
        settlement_tree_nodes: fold
            .settlement
            .tree_nodes
            .iter()
            .map(|node| TreeNode {
                kind: if node.branch { "branch" } else { "leaf" }.to_owned(),
                prefix_bits: node.prefix_bits,
                prefix_hex: hex(&node.prefix),
                record_count: node.record_count,
                node_ref: fixture_ref(node.node_ref),
            })
            .collect(),
        settlement_tree_root: fixture_ref(fold.settlement.tree_root),
        settlement_root_bytes_hex: hex(&fold.settlement.root_bytes),
        settlement_root: fixture_ref(fold.settlement.root),
        root_kind_hex: format!("{:02x}", fold.base.retention.root_kind),
        restore_origin_bytes_hex,
        retention_preimage_hex: hex(&fold.base.retention.preimage(&derived_scope)),
        retention_root_hex: hex(&fold.base.retention_root),
        semantic_preimage_hex: hex(&fold.base.semantic_preimage()),
        semantic_root_hex: hex(&fold.base.semantic_root),
    };
    (fold, roots)
}

fn derive_split_scope(vector: &SplitScopeRestore) -> SplitScopeExpected {
    let field = lineage(&vector.lineage);
    let source_scope = CausalScope::new(&field, u64_value(&vector.source_epoch));
    let restored_scope = CausalScope::new(&field, u64_value(&vector.restored_epoch));
    let clock = ClockRoot {
        hash: raw32(&vector.actor_clock_root_hash_hex),
        maximum_height: u64_value(&vector.actor_clock_root_height),
    };
    SplitScopeExpected {
        state_scope_hex: hex(&source_scope.state_scope()),
        source_causal_scope_hex: hex(&source_scope.encode()),
        restored_causal_scope_hex: hex(&restored_scope.encode()),
        source_context_digest_hex: hex(&checkpoint::context_digest(&source_scope, &clock)),
        restored_context_digest_hex: hex(&checkpoint::context_digest(&restored_scope, &clock)),
        byte_identical_root_reuse: vector.source_roots == vector.restored_roots
            && vector.source_roots == vector.nested_restore_roots,
        nested_overlay_depth: 0,
    }
}

fn derive_stale_old_epoch(vector: &SplitScopeRestore) -> StaleOldEpoch {
    assert_ne!(vector.source_epoch, vector.restored_epoch);
    let old_scope = CausalScope::new(&lineage(&vector.lineage), u64_value(&vector.source_epoch));
    StaleOldEpoch {
        presented_epoch: vector.source_epoch.clone(),
        active_epoch: vector.restored_epoch.clone(),
        disposition: "staleEpoch".to_owned(),
        settlement_causal_scope_hex: hex(&old_scope.encode()),
        current_causal_scope_writes: 0,
    }
}

#[test]
fn independent_rust_subject_derives_registered_full_fold_bytes() {
    let fixture = fixture();
    assert_eq!(fixture.format, "convex-crdt-full-fold-base/v1");
    assert_eq!(fixture.status, "reference-contract");
    for vector in &fixture.canonical_roots {
        let (fold, roots) = derive(vector);
        assert_eq!(roots, vector.expected, "{}", vector.name);
        assert!(vector.expected.settlement_pages.len() > 1);
        assert_eq!(vector.root_kind, 5);
        let emitted = fold.base.emit();
        let admitted = FullFoldBase::admit(&emitted).expect("emitted base admits");
        assert_eq!(admitted, fold.base, "{}", vector.name);
        assert!(FullFoldBase::admit(&emitted[..emitted.len() - 1]).is_err());
        assert!(FullFoldBase::admit(&[emitted.as_slice(), &[0]].concat()).is_err());
    }
}

#[test]
fn delivery_order_of_the_same_fact_set_folds_to_identical_bytes() {
    for vector in &fixture().canonical_roots {
        let forward = facts_of(vector);
        assert!(forward.len() > 1, "{}", vector.name);
        let mut reversed = forward.clone();
        reversed.reverse();
        assert_ne!(forward, reversed, "{}", vector.name);
        let (canonical, canonical_roots) = derive_from(vector, &forward);
        let (shuffled, shuffled_roots) = derive_from(vector, &reversed);
        assert_eq!(canonical_roots, shuffled_roots, "{}", vector.name);
        assert_eq!(
            canonical.base.emit(),
            shuffled.base.emit(),
            "{}",
            vector.name
        );
    }
}

#[test]
fn a_repeated_settlement_group_is_refused_rather_than_folded_twice() {
    for vector in &fixture().canonical_roots {
        let mut facts = facts_of(vector);
        facts.push(facts[0].clone());
        assert!(
            checkpoint::settlement_build(&scope(&vector.scope), &facts).is_err(),
            "{}",
            vector.name
        );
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
