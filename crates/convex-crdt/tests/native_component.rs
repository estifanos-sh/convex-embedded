use std::{fs, path::PathBuf};

use sha2::{Digest, Sha256};

#[path = "support/native_component.rs"]
mod native_component;
#[path = "support/native_order_topology.rs"]
mod native_order_topology;
#[path = "support/native_page_codec.rs"]
mod native_page_codec;
#[path = "support/native_receipt_proof.rs"]
mod native_receipt_proof;

use native_component::{
    derive_genesis_prefix, derive_layout_trace_encoding, derive_native_schema,
    derive_node_trace_encoding, derive_store_trace_encoding, execute_layout_measurements,
    execute_node_case, execute_schema_restore_survival, execute_store_case, Fixture,
    InputDisposition, LayoutDocumentStatus, LayoutMutant, LayoutRowKind, LayoutWriteStatus,
    NativeSchema, NodeFamily, NodeMutant, StoreMutant, TerminalDisposition,
    RUST_LAYOUT_PAGE_CODEC_CREDIT, RUST_LAYOUT_SIZING_ORACLE_CREDIT,
};
use native_order_topology::{
    derive_order_codec, derive_vector as derive_order_vector, execute as execute_order_case,
    execute_cap_probe, execute_cycle_probe, execute_measure_overflow_probe,
    execute_order_codec_mutant, execute_order_directory_split_probe, execute_owner_gate_probe,
    execute_restore_probe, execute_split_probe, execute_tree_move_probe,
    execute_tree_resolution_probe, fold_hosted_prefix, fold_hosted_prefix_proof,
    primary_state_root_for_order, trace_hash as order_trace_hash, Fixture as OrderFixture,
    Mutant as OrderMutant, TreeNode as OrderTreeNode,
};
use native_page_codec::{
    execute_boundary_matrix, execute_page_codec, execute_selector_probe, PageCodec,
};
use native_receipt_proof::{
    execute_occ_cases, execute_receipt_case, CommitTsWitness, OccCases, OccClockMutant,
    ReceiptProof,
};

fn fixture_bytes() -> Vec<u8> {
    fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../protocol/crdt/v1/hosted/native-component.json"),
    )
    .expect("native component fixture is readable")
}

fn fixture_value() -> serde_json::Value {
    serde_json::from_slice(&fixture_bytes()).expect("fixture is JSON")
}

fn rehash_capsule(capsule: &mut native_receipt_proof::Capsule) {
    let bytes = capsule
        .bytes_hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("fixture capsule hex is ASCII");
            u8::from_str_radix(text, 16).expect("fixture capsule hex is valid")
        })
        .collect::<Vec<_>>();
    capsule.canonical_length = bytes.len();
    let mut preimage = b"convex-crdt/node-content/v1\0".to_vec();
    preimage.push(5);
    preimage.extend_from_slice(&1_u16.to_be_bytes());
    preimage.extend_from_slice(
        &u32::try_from(bytes.len())
            .expect("capsule fits u32")
            .to_be_bytes(),
    );
    preimage.extend_from_slice(&bytes);
    capsule.root_hash = format!("{:x}", Sha256::digest(preimage));
}

#[test]
fn native_schema_closes_tables_validators_indexes_and_restore_owned_base() {
    let root = fixture_value();
    let schema: NativeSchema =
        serde_json::from_value(root["schema"].clone()).expect("strict native schema fixture");
    assert_eq!(
        derive_native_schema(&schema, None).expect("native schema derives"),
        schema.expected
    );
    assert_eq!(
        execute_schema_restore_survival(&schema, None).expect("restore base survives"),
        schema.restore_survival_case.expected
    );
    for mutant in &schema.restore_survival_case.mutants {
        assert_eq!(
            execute_schema_restore_survival(&schema, Some(mutant.name)).unwrap_err(),
            mutant.expected,
            "{:?}",
            mutant.name
        );
    }
    for mutant in &schema.mutants {
        assert_eq!(
            derive_native_schema(&schema, Some(mutant.name)).unwrap_err(),
            mutant.expected,
            "{:?}",
            mutant.name
        );
    }
}

#[test]
fn order_topology_has_exact_vectors_bounded_reads_and_no_source_dependency() {
    let root = fixture_value();
    let fixture: OrderFixture = serde_json::from_value(root["orderTopology"].clone())
        .expect("strict order-topology fixture");
    assert_eq!(fixture.format, "convex-crdt-order-topology/v1");
    assert_eq!(fixture.status, "reference-contract");
    assert_eq!(fixture.limits.leaf_maximum_bytes, 32_768);
    assert_eq!(fixture.limits.branch_maximum_children, 64);
    assert_eq!(fixture.limits.branch_split_children, 32);
    let limits: serde_json::Value = serde_json::from_slice(
        &fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/crdt/v1/limits.json"),
        )
        .expect("shared limits are readable"),
    )
    .expect("shared limits are JSON");
    assert_eq!(
        fixture.limits.order_measure_component_maximum.to_string(),
        limits["limits"]["orderMeasureComponent"]["maximum"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        fixture.limits.dynamic_container_owner_depth,
        limits["limits"]["dynamicContainerOwnerDepth"]["maximum"]
            .as_u64()
            .unwrap() as usize
    );
    for vector in &fixture.vectors {
        assert_eq!(
            derive_order_vector(vector).unwrap(),
            vector.expected,
            "{}",
            vector.name
        );
    }
    assert_eq!(
        native_order_topology::encode_measure(&fixture.measure_bounds.zero.measure).unwrap(),
        [0; 40]
    );
    assert_eq!(fixture.measure_bounds.zero.expected_hex, "00".repeat(40));
    assert_eq!(
        native_order_topology::encode_measure(&fixture.measure_bounds.maximum.measure).unwrap(),
        [u8::MAX; 40]
    );
    assert_eq!(fixture.measure_bounds.maximum.expected_hex, "ff".repeat(40));
    assert_eq!(
        execute_measure_overflow_probe(
            &fixture.measure_bounds.overflow.left,
            &fixture.measure_bounds.overflow.right,
        ),
        fixture.measure_bounds.overflow.expected
    );
    for case in &fixture.cases {
        let trace = execute_order_case(case, &fixture, None).unwrap();
        assert_eq!(trace.source_reads, 0);
        assert_eq!(trace.descendant_writes, 0);
        assert!(!trace.partial_publication);
        assert!(trace.height <= fixture.limits.maximum_height);
        assert!(trace.pages_read <= trace.height.max(1) * 8);
    }
    let sequence = execute_order_case(&fixture.cases[0], &fixture, None).unwrap();
    assert_eq!(sequence.viewport_ids.len(), 64);
    assert_eq!(sequence.exact_retry_writes, 0);
    let text = execute_order_case(&fixture.cases[1], &fixture, None).unwrap();
    assert_eq!(text.measure.historical_anchors, "131076");
    assert_eq!(text.measure.unicode_scalars, "98304");
    assert_eq!(text.measure.utf8_bytes, "229376");
    assert_eq!(text.measure.utf16_units, "131072");
    let tree = execute_order_case(&fixture.cases[2], &fixture, None).unwrap();
    assert_eq!(tree.cycle_suppressed, ["c"]);
    assert_eq!(tree.viewport_ids, ["c", "d"]);
}

#[test]
fn order_topology_executes_exact_page_and_metadata_codecs_in_rust() {
    let root = fixture_value();
    let fixture: OrderFixture = serde_json::from_value(root["orderTopology"].clone())
        .expect("strict order-topology fixture");
    assert_eq!(
        derive_order_codec(&fixture.codec).expect("Rust order codec derives"),
        fixture.codec.expected
    );
    for mutant in &fixture.codec.mutants {
        assert_eq!(
            execute_order_codec_mutant(&fixture.codec, mutant.name).unwrap_err(),
            mutant.expected,
            "{:?}",
            mutant.name
        );
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one shared order proof executes every manifest-hashed transition without helper-side expected values"
)]
fn order_topology_executes_manifest_hashed_boundary_and_transition_proofs() {
    let root = fixture_value();
    let fixture: OrderFixture =
        serde_json::from_value(root["orderTopology"].clone()).expect("strict order fixture");
    for proof in &fixture.proofs.cycle_cases {
        if proof.generated_length > 0 {
            let (outcome, suppressed, writes) =
                execute_cycle_probe(proof.generated_length, fixture.limits.cycle_walk_steps);
            assert_eq!(outcome, proof.expected.outcome, "{}", proof.name);
            assert_eq!(suppressed, proof.expected.suppressed, "{}", proof.name);
            assert_eq!(writes, proof.expected.writes, "{}", proof.name);
        } else {
            let (suppressed, parents, selected) =
                execute_tree_resolution_probe(&proof.nodes, fixture.limits.cycle_walk_steps)
                    .expect("tree proof executes");
            assert_eq!(proof.expected.outcome, "accepted", "{}", proof.name);
            assert_eq!(proof.expected.writes, 0, "{}", proof.name);
            assert_eq!(suppressed, proof.expected.suppressed, "{}", proof.name);
            assert_eq!(Some(parents), proof.expected.parents, "{}", proof.name);
            assert_eq!(Some(selected), proof.expected.selected, "{}", proof.name);
        }
    }
    for proof in &fixture.proofs.owner_gate_cases {
        let actual = execute_owner_gate_probe(
            proof.depth,
            proof.descendants,
            fixture.limits.dynamic_container_owner_depth,
        );
        assert_eq!(actual.0, proof.expected.outcome);
        assert_eq!(actual.1, proof.expected.owner_rows_read);
        assert_eq!(actual.2, proof.expected.container_gate_writes);
        assert_eq!(actual.3, proof.expected.descendant_writes);
        assert_eq!(actual.4, proof.expected.descendants);
    }
    let split = execute_split_probe(&fixture.proofs.split.state_scope_hex, fixture.limits)
        .expect("split proof executes");
    assert_eq!(
        split.leaf_before_bytes,
        fixture.proofs.split.expected.leaf_before_bytes
    );
    assert_eq!(
        split.leaf_after_bytes,
        fixture.proofs.split.expected.leaf_after_bytes
    );
    assert_eq!(split.leaf_split, fixture.proofs.split.expected.leaf_split);
    assert_eq!(
        split.branch_split,
        fixture.proofs.split.expected.branch_split
    );
    assert_eq!(
        split.root_children,
        fixture.proofs.split.expected.root_children
    );
    assert_eq!(split.writes, fixture.proofs.split.expected.writes);
    let cap = execute_cap_probe(&fixture.proofs.cap.state_scope_hex, fixture.limits, false)
        .expect("cap proof executes");
    assert_eq!(cap.outcome, fixture.proofs.cap.expected.outcome);
    assert_eq!(cap.writes, fixture.proofs.cap.expected.writes);
    assert_eq!(
        cap.attempted_writes,
        fixture.proofs.cap.expected.attempted_writes
    );
    let cap_mutant = execute_cap_probe(&fixture.proofs.cap.state_scope_hex, fixture.limits, true)
        .expect("cap mutant executes");
    assert_eq!(
        cap_mutant.outcome,
        fixture.proofs.cap.partial_write_mutant.outcome
    );
    assert_eq!(
        cap_mutant.writes,
        fixture.proofs.cap.partial_write_mutant.writes
    );
    assert_eq!(
        cap_mutant.attempted_writes,
        fixture.proofs.cap.partial_write_mutant.attempted_writes
    );
    let restore = execute_restore_probe(
        &fixture.proofs.restore.state_scope_hex,
        fixture.limits,
        None,
    )
    .expect("restore proof executes");
    assert_eq!(
        restore.source_root,
        fixture.proofs.restore.expected.source_root
    );
    assert_eq!(
        restore.restored_root,
        fixture.proofs.restore.expected.restored_root
    );
    assert_eq!(
        restore.edited_root,
        fixture.proofs.restore.expected.edited_root
    );
    assert_eq!(
        restore.restore_writes,
        fixture.proofs.restore.expected.restore_writes
    );
    assert_eq!(
        restore.edit_reads,
        fixture.proofs.restore.expected.edit_reads
    );
    assert_eq!(
        restore.edit_writes,
        fixture.proofs.restore.expected.edit_writes
    );
    assert_eq!(
        restore.edit_read_set,
        fixture.proofs.restore.expected.edit_read_set
    );
    assert_eq!(
        restore.edit_write_set,
        fixture.proofs.restore.expected.edit_write_set
    );
    assert_eq!(
        restore.source_metadata_roots,
        fixture.proofs.restore.expected.source_metadata_roots
    );
    assert_eq!(
        restore.edited_metadata_roots,
        fixture.proofs.restore.expected.edited_metadata_roots
    );
    assert_eq!(
        restore.nested_overlay_depth,
        fixture.proofs.restore.expected.nested_overlay_depth
    );
    assert_eq!(
        restore.source_reads,
        fixture.proofs.restore.expected.source_reads
    );
    let rewrite = execute_restore_probe(
        &fixture.proofs.restore.state_scope_hex,
        fixture.limits,
        Some(OrderMutant::WholeTreeRebuild),
    )
    .expect("restore rewrite mutant executes");
    assert!(
        rewrite.edit_writes
            >= fixture
                .proofs
                .restore
                .whole_lineage_rewrite_mutant
                .minimum_edit_writes
    );
    let prefix = &fixture.proofs.prefix;
    let canonical = fold_hosted_prefix_proof(
        prefix,
        &prefix.feed,
        &prefix.groupings[0],
        None,
        fixture.limits,
        None,
    )
    .expect("prefix proof executes");
    assert_eq!(canonical.0, prefix.expected.order_directory_root);
    assert_eq!(canonical.1, prefix.expected.identity_set_projection);
    for grouping in &prefix.groupings[1..] {
        assert_eq!(
            fold_hosted_prefix_proof(prefix, &prefix.feed, grouping, None, fixture.limits, None)
                .expect("alternate grouping executes"),
            canonical
        );
    }
    assert_eq!(
        fold_hosted_prefix_proof(
            prefix,
            &prefix.feed,
            &[prefix.feed.len()],
            Some(&prefix.physical_delivery_order),
            fixture.limits,
            None,
        )
        .expect("physical permutation executes"),
        canonical
    );
    let alternate = fold_hosted_prefix_proof(
        prefix,
        &prefix.alternate_feed,
        &prefix.groupings[1],
        None,
        fixture.limits,
        None,
    )
    .expect("alternate commit order executes");
    assert_eq!(alternate.0, prefix.expected.alternate_order_directory_root);
    assert_eq!(alternate.1, prefix.expected.identity_set_projection);
    assert_eq!(
        execute_tree_move_probe(&fixture.proofs.tree_move.state_scope_hex, fixture.limits)
            .expect("tree move proof executes"),
        fixture.proofs.tree_move.expected
    );
    let directory = &fixture.proofs.directory;
    assert_eq!(
        execute_order_directory_split_probe(
            &directory.state_scope_hex,
            directory.index_count,
            false,
        )
        .expect("paged order-directory proof executes"),
        directory.expected
    );
    assert_eq!(
        execute_order_directory_split_probe(
            &directory.state_scope_hex,
            directory.index_count,
            true,
        )
        .expect_err("flat order-directory exceeds the leaf cap"),
        "order-directory-leaf-cap"
    );
}

#[test]
fn order_topology_accepts_exact_cycle_cap_and_rejects_one_over_without_writes() {
    assert_eq!(
        execute_cycle_probe(4096, 4096),
        ("accepted".to_owned(), vec!["g4095".to_owned()], 0)
    );
    assert_eq!(
        execute_cycle_probe(4097, 4096),
        ("limitExceeded".to_owned(), Vec::new(), 0)
    );
}

#[test]
fn order_topology_suppresses_disjoint_cycles_and_selects_fallbacks() {
    let node = |id: &str,
                placement: &str,
                parent: Option<&str>,
                priority: usize,
                visible: bool,
                retracted: bool| OrderTreeNode {
        id: id.to_owned(),
        placement_id: Some(placement.to_owned()),
        parent: parent.map(str::to_owned),
        priority,
        visible,
        retracted: Some(retracted),
    };
    let disjoint = execute_tree_resolution_probe(
        &[
            node("a", "a9", Some("b"), 9, true, false),
            node("b", "b8", Some("a"), 8, true, false),
            node("c", "c7", Some("d"), 7, true, false),
            node("d", "d6", Some("c"), 6, true, false),
        ],
        4096,
    )
    .unwrap();
    assert_eq!(disjoint.0, ["b8", "d6"]);
    let byte_ordered = execute_tree_resolution_probe(
        &[
            node("a", "\u{e000}", Some("b"), 1, true, false),
            node("b", "b", Some("a"), 2, true, false),
            node("c", "\u{10000}", Some("d"), 1, true, false),
            node("d", "d", Some("c"), 2, true, false),
        ],
        4096,
    )
    .unwrap();
    assert_eq!(byte_ordered.0, ["\u{e000}", "\u{10000}"]);
    let fallback = execute_tree_resolution_probe(
        &[
            node("a", "a7-cycle", Some("c"), 7, true, false),
            node("a", "a6-root", None, 6, true, false),
            node("b", "b9", Some("a"), 9, true, false),
            node("c", "c8", Some("b"), 8, true, false),
            node("e", "e10-hidden", Some("a"), 10, false, false),
            node("e", "e5-root", None, 5, true, false),
            node("f", "f10-retracted", Some("a"), 10, true, true),
            node("f", "f5-root", None, 5, true, false),
        ],
        4096,
    )
    .unwrap();
    assert_eq!(fallback.0, ["a7-cycle"]);
    assert_eq!(fallback.1.get("a"), Some(&None));
    assert_eq!(fallback.2.get("a"), Some(&"a6-root".to_owned()));
    assert_eq!(fallback.2.get("e"), Some(&"e5-root".to_owned()));
    assert_eq!(fallback.2.get("f"), Some(&"f5-root".to_owned()));
}

#[test]
fn order_topology_owner_gate_is_depth_bounded_not_descendant_bounded() {
    assert_eq!(
        execute_owner_gate_probe(64, 100_000, 64),
        ("accepted", 64, 1, 0, 100_000)
    );
    assert_eq!(
        execute_owner_gate_probe(65, 100_000, 64),
        ("limitExceeded", 65, 0, 0, 100_000)
    );
}

#[test]
fn order_topology_reuses_state_scope_root_across_restore_then_cows_first_edit() {
    let root = fixture_value();
    let fixture: OrderFixture =
        serde_json::from_value(root["orderTopology"].clone()).expect("order fixture");
    let proof = execute_restore_probe(&fixture.vectors[0].state_scope_hex, fixture.limits, None)
        .expect("restore proof");
    let transition = &root["fullFoldBase"]["splitScopeRestore"]["boundedTransitions"];
    assert_eq!(proof.restored_root, proof.source_root);
    assert_ne!(proof.edited_root, proof.source_root);
    assert_eq!(proof.restore_writes, 0);
    assert_eq!(proof.nested_overlay_depth, 0);
    assert_eq!(proof.source_reads, 0);
    assert_eq!(
        proof.source_root,
        transition["firstPostRestoreEdit"]["sourceOrderDirectoryRootHex"]
    );
    assert_eq!(
        proof.restored_root,
        transition["firstPostRestoreEdit"]["restoredOrderDirectoryRootHex"]
    );
    assert_eq!(
        proof.edited_root,
        transition["firstPostRestoreEdit"]["editedOrderDirectoryRootHex"]
    );
    assert_eq!(
        proof.edit_reads,
        transition["firstPostRestoreEdit"]["nodesRead"]
            .as_u64()
            .unwrap() as usize
    );
    assert_eq!(
        proof.edit_writes,
        transition["firstPostRestoreEdit"]["nodesWritten"]
            .as_u64()
            .unwrap() as usize
    );
    let mutant = execute_restore_probe(
        &fixture.vectors[0].state_scope_hex,
        fixture.limits,
        Some(OrderMutant::WholeTreeRebuild),
    )
    .expect("whole-lineage rewrite mutant");
    assert_eq!(
        mutant.edit_writes,
        transition["wholeLineageRewriteMutant"]["nodesWritten"]
            .as_u64()
            .unwrap() as usize
    );
    assert!(mutant.edit_writes > proof.edit_writes);
}

#[test]
fn order_topology_fixed_prefix_is_independent_of_receipt_grouping_and_delivery_order() {
    let root = fixture_value();
    let fixture: OrderFixture =
        serde_json::from_value(root["orderTopology"].clone()).expect("order fixture");
    let scope = fixture.vectors[0].state_scope_hex.clone();
    let feed = vec![
        (10, vec!["a".to_owned(), "b".to_owned()]),
        (20, vec!["c".to_owned()]),
        (30, vec!["d".to_owned(), "e".to_owned()]),
        (40, vec!["f".to_owned()]),
    ];
    let one = fold_hosted_prefix(&scope, &feed, &[1, 1, 1, 1], fixture.limits).unwrap();
    let grouped = fold_hosted_prefix(&scope, &feed, &[2, 2], fixture.limits).unwrap();
    let checkpoint_cut = fold_hosted_prefix(&scope, &feed, &[1, 3], fixture.limits).unwrap();
    let permuted = fold_hosted_prefix(
        &scope,
        &[
            feed[2].clone(),
            feed[0].clone(),
            feed[3].clone(),
            feed[1].clone(),
        ],
        &[4],
        fixture.limits,
    )
    .unwrap();
    assert_eq!(grouped, one);
    assert_eq!(checkpoint_cut, one);
    assert_eq!(permuted, one);
    let alternate = fold_hosted_prefix(
        &scope,
        &[
            (40, vec!["a".to_owned(), "b".to_owned()]),
            (10, vec!["c".to_owned()]),
            (30, vec!["d".to_owned(), "e".to_owned()]),
            (20, vec!["f".to_owned()]),
        ],
        &[2, 2],
        fixture.limits,
    )
    .unwrap();
    assert_eq!(alternate.1, one.1);
    assert_ne!(alternate.0, one.0);
    assert_eq!(
        primary_state_root_for_order(&one.1, &one.0, false).unwrap(),
        primary_state_root_for_order(&alternate.1, &alternate.0, false).unwrap()
    );
    assert_ne!(
        primary_state_root_for_order(&one.1, &one.0, true).unwrap(),
        primary_state_root_for_order(&alternate.1, &alternate.0, true).unwrap()
    );
}

#[test]
fn order_topology_splits_exact_boundaries_and_rejects_before_partial_write() {
    let root = fixture_value();
    let fixture: OrderFixture =
        serde_json::from_value(root["orderTopology"].clone()).expect("order fixture");
    let scope = &fixture.vectors[0].state_scope_hex;
    let split = execute_split_probe(scope, fixture.limits).expect("split proof");
    assert!(split.leaf_before_bytes <= fixture.limits.leaf_maximum_bytes);
    assert!(split.leaf_after_bytes > fixture.limits.leaf_maximum_bytes);
    let expected = &fixture.proofs.split.expected;
    assert_eq!(split.leaf_before_bytes, expected.leaf_before_bytes);
    assert_eq!(split.leaf_after_bytes, expected.leaf_after_bytes);
    assert_eq!(split.leaf_split, expected.leaf_split);
    assert_eq!(split.branch_split, expected.branch_split);
    assert_eq!(split.root_children, expected.root_children);
    assert_eq!(split.writes, expected.writes);
    let accepted = execute_cap_probe(scope, fixture.limits, false).unwrap();
    assert_eq!(accepted.outcome, "limitExceeded");
    assert_eq!(accepted.writes, 0);
    assert_eq!(accepted.attempted_writes, 0);
    let mutant = execute_cap_probe(scope, fixture.limits, true).unwrap();
    assert_eq!(mutant.outcome, "limitExceeded");
    assert_eq!(mutant.writes, 0);
    assert_eq!(mutant.attempted_writes, 1);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "each closed order mutant executes its dedicated failing path"
)]
fn order_topology_kills_every_registered_shortcut() {
    let root = fixture_value();
    let fixture: OrderFixture = serde_json::from_value(root["orderTopology"].clone())
        .expect("strict order-topology fixture");
    assert_eq!(fixture.mutants.len(), 26);
    let mut caller_metrics = root["orderTopology"].clone();
    caller_metrics["metrics"] = serde_json::json!({ "pagesRead": 0 });
    assert!(serde_json::from_value::<OrderFixture>(caller_metrics).is_err());
    for mutant in &fixture.mutants {
        if *mutant == OrderMutant::CallerMetrics {
            continue;
        }
        if *mutant == OrderMutant::PartialWriteBeforeCap {
            let accepted =
                execute_cap_probe(&fixture.vectors[0].state_scope_hex, fixture.limits, false)
                    .unwrap();
            let changed =
                execute_cap_probe(&fixture.vectors[0].state_scope_hex, fixture.limits, true)
                    .unwrap();
            assert_eq!(changed.writes, 0);
            assert!(changed.attempted_writes > accepted.attempted_writes);
            continue;
        }
        if *mutant == OrderMutant::FlatOrderDirectory {
            assert_eq!(
                execute_order_directory_split_probe(
                    &fixture.proofs.directory.state_scope_hex,
                    fixture.proofs.directory.index_count,
                    true,
                )
                .expect_err("flat directory must exceed the canonical leaf cap"),
                "order-directory-leaf-cap"
            );
            continue;
        }
        if matches!(
            mutant,
            OrderMutant::FeedCountPriority
                | OrderMutant::ReceiptBoundaryTransition
                | OrderMutant::ArrivalOrderFold
        ) {
            let prefix = &fixture.proofs.prefix;
            let canonical = fold_hosted_prefix_proof(
                prefix,
                &prefix.feed,
                &prefix.groupings[0],
                None,
                fixture.limits,
                None,
            )
            .expect("canonical prefix mutant baseline");
            let arrival_grouping = [prefix.feed.len()];
            let grouping = if *mutant == OrderMutant::ArrivalOrderFold {
                arrival_grouping.as_slice()
            } else {
                prefix.groupings[0].as_slice()
            };
            let changed = fold_hosted_prefix_proof(
                prefix,
                &prefix.feed,
                grouping,
                (*mutant == OrderMutant::ArrivalOrderFold)
                    .then_some(prefix.physical_delivery_order.as_slice()),
                fixture.limits,
                Some(*mutant),
            );
            if *mutant == OrderMutant::ArrivalOrderFold {
                assert!(changed.is_err(), "{mutant:?}");
            } else {
                assert_ne!(changed.expect("prefix mutant executes").0, canonical.0);
            }
            continue;
        }
        if *mutant == OrderMutant::UnsafeCommitTsNumber {
            let mut changed = root["orderTopology"].clone();
            changed["proofs"]["prefix"]["feed"][0]["committedAt"] =
                serde_json::json!(9_223_372_036_854_775_790_f64);
            assert!(serde_json::from_value::<OrderFixture>(changed).is_err());
            continue;
        }
        let mut case = if matches!(
            mutant,
            OrderMutant::WholeTreeRebuild | OrderMutant::SubtreeAncestorCounts
        ) {
            fixture.cases[2].clone()
        } else if matches!(
            mutant,
            OrderMutant::ScalarPerRowLocator | OrderMutant::PerScalarRewrite
        ) {
            fixture.cases[1].clone()
        } else {
            fixture.cases[0].clone()
        };
        match &mut case {
            native_order_topology::Case::Sequence(value)
            | native_order_topology::Case::Text(value) => {
                value.item_count = 512;
                value.viewport_start = 100;
            }
            native_order_topology::Case::TreeChildren(_) => {}
        }
        let canonical = execute_order_case(&case, &fixture, None).unwrap();
        match execute_order_case(&case, &fixture, Some(*mutant)) {
            Ok(changed) => assert_ne!(
                order_trace_hash(&canonical),
                order_trace_hash(&changed),
                "{mutant:?}"
            ),
            Err(error) => assert!(!error.is_empty(), "{mutant:?}"),
        }
    }
}

fn decode_value(value: &serde_json::Value) -> Result<Fixture, native_component::DecodeError> {
    Fixture::decode_json(&serde_json::to_vec(value).expect("mutated fixture is JSON"))
}

#[test]
fn literal_sparse_receipts_survive_crash_and_exact_retry() {
    let root = fixture_value();
    let proof: ReceiptProof =
        serde_json::from_value(root["receiptProof"].clone()).expect("strict receipt proof");
    assert_eq!(proof.limits.feed_entries_per_receipt, 8);
    assert_eq!(proof.limits.feed_members_per_receipt, 256);
    assert_eq!(proof.limits.applied_actors_per_receipt, 64);
    assert_eq!(proof.limits.decoded_capsule_bytes_per_receipt, 1_048_576);
    assert_eq!(proof.limits.clock_patricia_nodes_per_receipt, 136);
    assert_eq!(proof.limits.clock_semantic_hash_work_per_receipt, 8_256);
    assert!(
        proof.limits.clock_patricia_nodes_per_receipt
            < proof.limits.clock_semantic_hash_work_per_receipt
    );
    for case in &proof.cases {
        let (traces, final_prefix) =
            execute_receipt_case(case, proof.limits).expect("receipt proof executes");
        assert_eq!(
            traces.iter().map(|trace| trace.outcome).collect::<Vec<_>>(),
            case.attempts
                .iter()
                .map(|attempt| attempt.expected_outcome)
                .collect::<Vec<_>>(),
            "{}",
            case.name
        );
        assert_eq!(final_prefix, case.expected_final, "{}", case.name);
        assert_eq!(
            (traces[0].documents_written, traces[0].outcome),
            (0, native_receipt_proof::Outcome::CrashedBeforePublication)
        );
        assert_eq!(
            (
                traces[1].documents_written,
                traces[1].immutable_clock_nodes_written
            ),
            (8, 1)
        );
        assert_eq!(
            (traces[3].documents_written, traces[3].outcome),
            (0, native_receipt_proof::Outcome::ClaimMismatch)
        );
        assert_eq!(
            (
                traces[4].documents_written,
                traces[4].immutable_clock_nodes_written
            ),
            (3, 2)
        );
        assert_eq!(traces[0].records_decoded, 2);
        assert_eq!(traces[1].immutable_clock_nodes_read, 0);
        assert_eq!(traces[4].immutable_clock_nodes_read, 1);

        let mut changed = case.clone();
        changed.feed[0].members[0]
            .settlement
            .fact_payload_hex
            .replace_range(..2, "00");
        assert!(execute_receipt_case(&changed, proof.limits).is_err());
        let mut truncated = case.clone();
        let capsule = &mut truncated.feed[0].members[0].capsule;
        capsule.bytes_hex.truncate(capsule.bytes_hex.len() - 2);
        rehash_capsule(capsule);
        assert_eq!(
            execute_receipt_case(&truncated, proof.limits).unwrap_err(),
            "truncated capsule record"
        );
        assert_eq!(
            native_receipt_proof::execute_receipt_case_with_mutant(
                case,
                proof.limits,
                Some(native_receipt_proof::ReceiptClockMutant::SyntheticClockWriteLabels),
            )
            .unwrap_err(),
            "clock writes must be content-addressed canonical nodes"
        );
        assert_eq!(
            native_receipt_proof::execute_receipt_case_with_mutant(
                case,
                proof.limits,
                Some(native_receipt_proof::ReceiptClockMutant::SemanticHashWorkAsPhysicalWrites,),
            )
            .unwrap_err(),
            "clock writes must be content-addressed canonical nodes"
        );
        let (full_rebuild, _) = native_receipt_proof::execute_receipt_case_with_mutant(
            case,
            proof.limits,
            Some(native_receipt_proof::ReceiptClockMutant::FullClockRebuild),
        )
        .expect("full-rebuild mutant executes");
        assert!(
            full_rebuild[4].immutable_clock_nodes_written > traces[4].immutable_clock_nodes_written
        );
    }
}

#[test]
fn receipt_rejects_corrupt_patricia_path_bytes() {
    let root = fixture_value();
    let proof: ReceiptProof =
        serde_json::from_value(root["receiptProof"].clone()).expect("strict receipt proof");
    let error = native_receipt_proof::execute_receipt_case_with_mutant(
        &proof.cases[0],
        proof.limits,
        Some(native_receipt_proof::ReceiptClockMutant::CorruptClockPath),
    )
    .expect_err("corrupt clock path must fail canonical Patricia decoding");
    assert!(
        error.contains("clock") || error.contains("content-addressed"),
        "unexpected error: {error}"
    );
}

#[test]
fn receipt_rejects_every_commit_timestamp_above_positive_i64() {
    let root = fixture_value();
    let proof: ReceiptProof =
        serde_json::from_value(root["receiptProof"].clone()).expect("strict receipt proof");
    let overflow = "9223372036854775808".to_owned();
    let mut initial = proof.cases[0].clone();
    initial.initial.through_commit_ts = Some(overflow.clone());
    assert!(execute_receipt_case(&initial, proof.limits).is_err());

    let mut feed = proof.cases[0].clone();
    feed.feed[0].committed_at = overflow.clone();
    assert!(execute_receipt_case(&feed, proof.limits).is_err());

    let mut upper = proof.cases[0].clone();
    upper.claims.get_mut("first").unwrap().upper_commit_ts = overflow;
    assert!(execute_receipt_case(&upper, proof.limits).is_err());
}

#[test]
fn hosted_occ_sets_and_feed_coalescing_are_derived() {
    let root = fixture_value();
    let cases: OccCases =
        serde_json::from_value(root["occCases"].clone()).expect("strict OCC fixture");
    let (transactions, conflicts) = execute_occ_cases(&cases, None).expect("OCC fixture executes");
    assert_eq!(
        conflicts,
        cases
            .comparisons
            .iter()
            .map(|comparison| comparison.expected_conflicts.clone())
            .collect::<Vec<_>>()
    );
    let multi = transactions
        .iter()
        .find(|transaction| transaction.id == "multi-field")
        .unwrap();
    assert_eq!(multi.feed_writes, cases.expected_multi_field_feed_writes);
    assert_eq!(multi.immutable_clock_nodes_read, 1);
    assert_eq!(multi.immutable_clock_nodes_written, 3);
    assert_eq!(multi.documents_written, 21);
    assert!(multi
        .immutable_clock_node_write_keys
        .iter()
        .all(|key| key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())));
    assert_eq!(
        execute_occ_cases(&cases, Some(OccClockMutant::SyntheticClockWriteFormula)).unwrap_err(),
        "OCC clock writes must be content-addressed canonical nodes"
    );
}

#[test]
fn commit_timestamp_witness_cannot_claim_local_evidence() {
    let root = fixture_value();
    let witness: CommitTsWitness = serde_json::from_value(root["commitTsWitness"].clone())
        .expect("strict CommitTs witness descriptor");
    assert_eq!(witness.status, "requires-real-deployment");
    assert_eq!(witness.convex_version, "1.45.0");
    assert_eq!(witness.waves, [384, 384]);
    assert_eq!(witness.namespaces, ["component", "root"]);
    assert_eq!(witness.baton, "one-deployment-owned-row");
    assert!(witness
        .assertions
        .iter()
        .any(|assertion| assertion == "wave-two-exactly-equals-gt-wave-one-cut"));
    assert_eq!(
        witness.forbidden_clocks,
        ["_creationTime", "response-arrival", "wall-clock"]
    );
    assert_eq!(witness.row_fields.len(), 5);
}

#[test]
fn immutable_page_bytes_partition_and_pair_independently_in_rust() {
    let root = fixture_value();
    let codec: PageCodec =
        serde_json::from_value(root["pageCodec"].clone()).expect("strict page codec fixture");
    let actual = execute_page_codec(&codec, None).expect("page codec executes");
    assert_eq!(actual, codec.expected);
    assert_eq!(actual.selector.records_decoded, 1);
    assert_eq!(actual.selector.payload_hex, "76697369626c65");
    assert_eq!(
        actual
            .history
            .iter()
            .map(|leaf| leaf.record_count)
            .sum::<usize>(),
        4
    );
    assert_eq!(
        actual
            .projection
            .iter()
            .map(|leaf| leaf.record_count)
            .sum::<usize>(),
        3
    );
    assert_eq!(
        execute_selector_probe(&codec).expect("selector probe"),
        (1, 1, 1, 1),
    );
    assert_eq!(
        execute_boundary_matrix(&codec).expect("boundary matrix"),
        [
            (16_384, 16_384, 16_385, true, true),
            (32_768, 32_768, 32_769, true, false),
            (65_536, 65_536, 65_537, false, false),
            (131_072, 131_072, 131_073, false, false),
        ]
    );
    assert_eq!(
        codec.mutants,
        [
            "firstPriorityFalseWinner",
            "wholeHistoryDecode",
            "staleStateDirectory",
            "arrivalDependentSplit"
        ]
    );
    for mutant in &codec.mutants {
        if let Ok(mutated) = execute_page_codec(&codec, Some(mutant)) {
            assert_ne!(mutated, actual, "{mutant} must diverge");
        }
    }
}

#[test]
fn strict_decoder_accepts_the_reference_envelope() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict native component fixture");

    assert_eq!(
        (
            fixture.format.as_str(),
            fixture.status.as_str(),
            fixture.proof.as_str(),
            fixture.feed_cases.len(),
            fixture.node_cases.len(),
            fixture.store_cases.len(),
        ),
        (
            "convex-crdt-native-component/v1",
            "reference-contract",
            "test-only-not-real-convex",
            8,
            8,
            5,
        )
    );
}

#[test]
fn store_cases_reproduce_results_accesses_meters_and_trace_commitments() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let mut mutant_modes = [false; 3];

    for case in &fixture.store_cases {
        let actual = execute_store_case(case, None).expect("store case executes");
        assert_eq!(actual, case.expected.trace(), "{}", case.name);

        let (trace_bytes, trace_hash) =
            derive_store_trace_encoding(&actual).expect("store trace encodes");
        assert_eq!(trace_bytes, case.expected.trace_hex.0, "{}", case.name);
        assert_eq!(trace_hash, case.expected.trace_hash, "{}", case.name);

        for mutant in &case.mutants {
            let actual =
                execute_store_case(case, Some(mutant.mode)).expect("mutant store case executes");
            let (_, trace_hash) =
                derive_store_trace_encoding(&actual).expect("mutant store trace encodes");
            assert_eq!(trace_hash, mutant.trace_hash, "{}", case.name);
            assert_ne!(trace_hash, case.expected.trace_hash, "{}", case.name);
            mutant_modes[match mutant.mode {
                StoreMutant::AllReplica => 0,
                StoreMutant::AllHistory => 1,
                StoreMutant::SharedHead => 2,
            }] = true;
        }
    }

    assert_eq!(
        mutant_modes,
        [true, true, true],
        "all registered store-access mutants must have fixture commitments"
    );
}

#[test]
fn node_cases_reproduce_operations_accesses_meters_nodes_and_trace_commitments() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let mut mutant_modes = [false; 4];

    for case in &fixture.node_cases {
        let actual = execute_node_case(case, None).expect("node case executes");
        assert_eq!(actual, case.expected.trace(), "{}", case.name);

        let (trace_bytes, trace_hash) =
            derive_node_trace_encoding(&actual).expect("node trace encodes");
        assert_eq!(trace_bytes, case.expected.trace_hex.0, "{}", case.name);
        assert_eq!(trace_hash, case.expected.trace_hash, "{}", case.name);

        for mutant in &case.mutants {
            let actual =
                execute_node_case(case, Some(mutant.mode)).expect("mutant node case executes");
            let (_, trace_hash) =
                derive_node_trace_encoding(&actual).expect("mutant node trace encodes");
            assert_eq!(trace_hash, mutant.trace_hash, "{}", case.name);
            assert_ne!(trace_hash, case.expected.trace_hash, "{}", case.name);
            mutant_modes[match mutant.mode {
                NodeMutant::UniqueIndex => 0,
                NodeMutant::ScanPastCorrupt => 1,
                NodeMutant::DeleteLast => 2,
                NodeMutant::DoubleDelete => 3,
            }] = true;
        }
    }

    assert_eq!(
        mutant_modes,
        [true, true, true, true],
        "all registered node-access mutants must have fixture commitments"
    );
}

#[test]
fn layout_measurements_recompute_the_matrix_arithmetic_and_trace_commitment() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let layout = &fixture.layout_measurements;
    let actual = execute_layout_measurements(layout, None).expect("layout arithmetic");

    assert_eq!(actual.measurements, layout.expected.measurements);
    let (trace_bytes, trace_hash) =
        derive_layout_trace_encoding(&actual).expect("layout trace encodes");
    assert_eq!(trace_bytes, layout.expected.trace_hex.0);
    assert_eq!(trace_hash, layout.expected.trace_hash);
    assert_eq!(layout.targets, [16_384, 32_768, 65_536, 131_072]);
    assert_eq!(
        layout
            .rows
            .iter()
            .map(|row| (row.kind, row.family, row.codec, row.root_hash_hex.0))
            .collect::<Vec<_>>(),
        [
            (LayoutRowKind::State, NodeFamily::State, 1, [0x11; 32]),
            (
                LayoutRowKind::Directory,
                NodeFamily::Directory,
                1,
                [0x22; 32]
            ),
            (LayoutRowKind::Text, NodeFamily::Text, 1, [0x33; 32]),
            (LayoutRowKind::Value, NodeFamily::Value, 1, [0x44; 32]),
        ]
    );
    assert_eq!(actual.measurements.len(), 16);
    assert!(actual
        .measurements
        .iter()
        .all(|measurement| measurement.copy_leaves == 256));
    for target_bytes in &layout.targets {
        let matching = actual
            .measurements
            .iter()
            .filter(|measurement| measurement.target_bytes == *target_bytes)
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 4);
        assert!(matching
            .iter()
            .all(|measurement| measurement.row_bytes == target_bytes + 202));
    }
}

#[test]
fn layout_decoder_rejects_unknown_fields_and_registered_constant_drift() {
    let mut unknown = fixture_value();
    unknown["layoutMeasurements"]["metrics"] = serde_json::json!({ "callerSupplied": true });
    let error = decode_value(&unknown).expect_err("caller-supplied layout metrics must fail");
    assert!(error.to_string().contains("metrics"), "{error}");

    let mut target = fixture_value();
    target["layoutMeasurements"]["targets"][0] = serde_json::json!(16_383);
    let error = decode_value(&target).expect_err("layout target drift must fail");
    assert!(
        error.to_string().contains("targets must be exactly"),
        "{error}"
    );

    let mut status = fixture_value();
    status["layoutMeasurements"]["status"] = serde_json::json!("semantic-page-codec");
    let error = decode_value(&status).expect_err("layout evidence status drift must fail");
    assert!(error.to_string().contains("evidence status"), "{error}");
}

#[test]
fn layout_decoder_rejects_legacy_rows_and_incomplete_measurements() {
    let mut legacy_row = fixture_value();
    legacy_row["layoutMeasurements"]["rows"][0]["lineage"] = serde_json::json!("notes/row-1/body");
    let error = decode_value(&legacy_row).expect_err("legacy keyed row must fail");
    assert!(error.to_string().contains("lineage"), "{error}");

    let mut wrong_family = fixture_value();
    wrong_family["layoutMeasurements"]["rows"][0]["family"] = serde_json::json!("text");
    let error = decode_value(&wrong_family).expect_err("row family mismatch must fail");
    assert!(
        error
            .to_string()
            .contains("registered unified-node family in order"),
        "{error}"
    );

    let mut missing = fixture_value();
    missing["layoutMeasurements"]["expected"]["measurements"][0]
        .as_object_mut()
        .expect("measurement object")
        .remove("rowOverheadBytes");
    let error = decode_value(&missing).expect_err("incomplete measurement must fail");
    assert!(error.to_string().contains("rowOverheadBytes"), "{error}");
}

#[test]
fn layout_decoder_rejects_matrix_arithmetic_and_trace_drift() {
    let mut matrix = fixture_value();
    matrix["layoutMeasurements"]["expected"]["measurements"][0]["rowKind"] =
        serde_json::json!("textNode");
    let error = decode_value(&matrix).expect_err("layout matrix order drift must fail");
    assert!(error.to_string().contains("matrix in order"), "{error}");

    let mut arithmetic = fixture_value();
    arithmetic["layoutMeasurements"]["expected"]["measurements"][0]["copyBytes"] =
        serde_json::json!(4_246_015);
    let error = decode_value(&arithmetic).expect_err("layout arithmetic drift must fail");
    assert!(
        error.to_string().contains("arithmetic does not reproduce"),
        "{error}"
    );

    let mut trace = fixture_value();
    trace["layoutMeasurements"]["expected"]["traceHex"] = serde_json::json!("00");
    let error = decode_value(&trace).expect_err("layout trace drift must fail");
    assert!(error.to_string().contains("trace commitment"), "{error}");
}

#[test]
fn layout_mutants_diverge_without_claiming_a_rust_sizing_or_page_codec_oracle() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let layout = &fixture.layout_measurements;

    assert_eq!(layout.oracle, "convex@1.45.0/getDocumentSize");
    assert_eq!(
        layout.status,
        "measurement-only-no-semantic-page-codec-credit"
    );
    assert_eq!(
        RUST_LAYOUT_SIZING_ORACLE_CREDIT,
        "none-rust-consumes-typescript-explicit-measurements"
    );
    assert_eq!(RUST_LAYOUT_PAGE_CODEC_CREDIT, "none-measurement-only");
    assert_eq!(
        layout
            .mutants
            .iter()
            .map(|mutant| mutant.mode)
            .collect::<Vec<_>>(),
        [
            LayoutMutant::IgnoreConvexRowOverhead,
            LayoutMutant::ScalarPerRowText,
            LayoutMutant::OneMiBHotTarget,
        ]
    );

    for mutant in &layout.mutants {
        let actual = execute_layout_measurements(layout, Some(mutant.mode))
            .expect("layout mutant arithmetic");
        let (_, trace_hash) =
            derive_layout_trace_encoding(&actual).expect("layout mutant trace encodes");
        assert_eq!(trace_hash, mutant.trace_hash);
        assert_ne!(trace_hash, layout.expected.trace_hash);

        match mutant.mode {
            LayoutMutant::IgnoreConvexRowOverhead => {
                assert!(actual
                    .measurements
                    .iter()
                    .all(|measurement| measurement.row_overhead_bytes == 0));
                assert!(actual
                    .measurements
                    .iter()
                    .filter(|measurement| measurement.target_bytes == 65_536)
                    .all(|measurement| {
                        measurement.write_status == LayoutWriteStatus::ConsumesBudget
                    }));
            }
            LayoutMutant::ScalarPerRowText => assert!(actual
                .measurements
                .iter()
                .filter(|measurement| measurement.row_kind == LayoutRowKind::Text)
                .all(|measurement| {
                    measurement.copy_documents > 256
                        && measurement.write_status == LayoutWriteStatus::ExceedsBudget
                })),
            LayoutMutant::OneMiBHotTarget => assert!(actual
                .measurements
                .iter()
                .all(|measurement| measurement.document_status == LayoutDocumentStatus::Exceeds)),
        }
    }
}

#[test]
fn node_case_decoder_requires_all_six_meter_keys() {
    let mut value = fixture_value();
    value["nodeCases"][0]["expected"]["meters"]
        .as_object_mut()
        .expect("meters object")
        .remove("nodesDeleted");

    let error = decode_value(&value).expect_err("missing node meter must fail");

    assert!(error.to_string().contains("nodesDeleted"), "{error}");
}

#[test]
fn node_case_decoder_rejects_widened_accesses() {
    let mut value = fixture_value();
    value["nodeCases"][0]["expected"]["accesses"][0]["scan"] = serde_json::json!(true);

    let error = decode_value(&value).expect_err("unknown node access field must fail");

    assert!(error.to_string().contains("scan"), "{error}");
}

#[test]
fn node_case_decoder_rejects_trace_bytes_not_matching_the_hash() {
    let mut value = fixture_value();
    value["nodeCases"][0]["expected"]["traceHex"] = serde_json::json!("00");

    let error = decode_value(&value).expect_err("uncommitted node trace bytes must fail");

    assert!(error.to_string().contains("commitment"), "{error}");
}

#[test]
fn store_case_decoder_rejects_unknown_request_fields() {
    let mut value = fixture_value();
    value["storeCases"][0]["request"]["cursor"] = serde_json::json!("opaque");

    let error = decode_value(&value).expect_err("unknown store request field must fail");

    assert!(error.to_string().contains("cursor"), "{error}");
}

#[test]
fn store_case_decoder_requires_all_eleven_meter_keys() {
    let mut value = fixture_value();
    value["storeCases"][0]["expected"]["meters"]
        .as_object_mut()
        .expect("meters object")
        .remove("hashesComputed");

    let error = decode_value(&value).expect_err("missing store meter must fail");

    assert!(error.to_string().contains("hashesComputed"), "{error}");
}

#[test]
fn store_case_decoder_rejects_trace_bytes_not_matching_the_hash() {
    let mut value = fixture_value();
    value["storeCases"][0]["expected"]["traceHex"] = serde_json::json!("00");

    let error = decode_value(&value).expect_err("uncommitted trace bytes must fail");

    assert!(error.to_string().contains("traceHash"), "{error}");
}

#[test]
fn strict_decoder_rejects_an_unknown_top_level_field() {
    let mut value = fixture_value();
    value["metrics"] = serde_json::json!({ "callerSupplied": true });

    let error = decode_value(&value).expect_err("unknown fixture field must fail");

    assert!(error.to_string().contains("metrics"), "{error}");
}

#[test]
fn strict_decoder_rejects_an_unknown_operation_field() {
    let mut value = fixture_value();
    value["feedCases"][0]["operations"][0]["cursor"] = serde_json::json!("native-cursor");

    let error = decode_value(&value).expect_err("unknown operation field must fail");

    assert!(error.to_string().contains("cursor"), "{error}");
}

#[test]
fn entry_count_rejects_a_json_number() {
    let mut value = fixture_value();
    value["vectors"]["genesis"]["entryCount"] = serde_json::json!(0);

    let error = decode_value(&value).expect_err("entryCount must be a decimal string");

    assert!(error.to_string().contains("string"), "{error}");
}

#[test]
fn entry_count_rejects_a_leading_zero() {
    let mut value = fixture_value();
    value["vectors"]["genesis"]["entryCount"] = serde_json::json!("00");

    let error = decode_value(&value).expect_err("entryCount must be canonical");

    assert!(error.to_string().contains("not canonical"), "{error}");
}

#[test]
fn entry_count_rejects_a_value_above_u64() {
    let mut value = fixture_value();
    value["vectors"]["genesis"]["entryCount"] = serde_json::json!("18446744073709551616");

    let error = decode_value(&value).expect_err("entryCount must fit u64");

    assert!(error.to_string().contains("number too large"), "{error}");
}

#[test]
fn every_epoch_requires_a_canonical_u64_decimal_string() {
    for path in [
        &["vectors", "genesis", "epoch"][..],
        &["vectors", "feedEntries", "0", "epoch"][..],
        &["feedCases", "0", "epoch"][..],
        &["storeCases", "0", "request", "epoch"][..],
        &[
            "storeCases",
            "0",
            "initialRows",
            "checkpoints",
            "0",
            "epoch",
        ][..],
    ] {
        let mut value = fixture_value();
        let mut field = &mut value;
        for key in path {
            field = if let Ok(index) = key.parse::<usize>() {
                &mut field[index]
            } else {
                &mut field[*key]
            };
        }
        *field = serde_json::json!(0);

        let error = decode_value(&value).expect_err("numeric epoch must fail");
        assert!(error.to_string().contains("string"), "{error}");
    }
}

#[test]
fn epoch_rejects_noncanonical_and_overflowing_decimals() {
    for epoch in ["01", "18446744073709551616"] {
        let mut value = fixture_value();
        value["feedCases"][0]["epoch"] = serde_json::json!(epoch);

        let error = decode_value(&value).expect_err("invalid epoch must fail");
        assert!(
            error.to_string().contains(if epoch == "01" {
                "not canonical"
            } else {
                "number too large"
            }),
            "{error}"
        );
    }
}

#[test]
fn lineage_rejects_malformed_provisional_digests() {
    for digest in [String::new(), "xx".repeat(32), "00".repeat(31)] {
        let mut value = fixture_value();
        value["vectors"]["feedEntries"][0]["lineage"] =
            serde_json::json!({ "kind": "provisional", "digestHex": digest });

        let error = decode_value(&value).expect_err("invalid lineage must fail");
        assert!(
            error.to_string().contains("digest") || error.to_string().contains("hex"),
            "{error}"
        );
    }
}

#[test]
fn canonical_feed_identifiers_enforce_exact_widths() {
    let mutations = [
        (
            "outerOwnerHex",
            "11".repeat(31),
            "digest must contain 32 bytes",
        ),
        (
            "groupIdHex",
            "01".repeat(23),
            "group id must contain 24 bytes",
        ),
        (
            "capsuleDigestHex",
            "22".repeat(31),
            "digest must contain 32 bytes",
        ),
    ];
    for (field, replacement, message) in mutations {
        let mut value = fixture_value();
        if field == "outerOwnerHex" {
            value["vectors"]["feedEntries"][0][field] = serde_json::json!(replacement);
        } else {
            value["vectors"]["feedEntries"][0]["members"][0][field] =
                serde_json::json!(replacement);
        }

        let error = decode_value(&value).expect_err("wrong-width canonical identity must fail");
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn canonical_group_id_rejects_a_zero_actor() {
    let mut value = fixture_value();
    value["vectors"]["feedEntries"][0]["members"][0]["groupIdHex"] =
        serde_json::json!(format!("{}0000000000000001", "00".repeat(16)));

    let error = decode_value(&value).expect_err("zero actor group id must fail");

    assert!(error.to_string().contains("nonzero actor"), "{error}");
}

#[test]
fn canonical_feed_members_reject_empty_and_duplicate_lists() {
    let mut empty = fixture_value();
    empty["vectors"]["feedEntries"][0]["members"] = serde_json::json!([]);
    let empty_error = decode_value(&empty).expect_err("empty member list must fail");

    let mut duplicate = fixture_value();
    let member = duplicate["vectors"]["feedEntries"][0]["members"][0].clone();
    duplicate["vectors"]["feedEntries"][0]["members"] = serde_json::json!([member.clone(), member]);
    let duplicate_error = decode_value(&duplicate).expect_err("duplicate member must fail");

    assert!(
        empty_error.to_string().contains("between 1 and 65535")
            && duplicate_error
                .to_string()
                .contains("duplicate terminal group id"),
        "empty={empty_error}; duplicate={duplicate_error}"
    );
}

#[test]
fn node_reference_rejects_width_overflow_and_noncanonical_hex() {
    let mutations = [
        ("codec", serde_json::json!(65_536), "u16"),
        (
            "canonicalLength",
            serde_json::json!(4_294_967_296_u64),
            "u32",
        ),
        (
            "rootHash",
            serde_json::json!("AA".repeat(32)),
            "lowercase hex",
        ),
    ];
    for (field, replacement, message) in mutations {
        let mut value = fixture_value();
        value["vectors"]["nodeRefEncoding"][0]["ref"][field] = replacement;

        let error = decode_value(&value).expect_err("invalid NodeRef field must fail");
        assert!(error.to_string().contains(message), "{error}");
    }
}

#[test]
fn node_reference_rejects_a_non_39_byte_encoding() {
    let mut value = fixture_value();
    value["vectors"]["nodeRefEncoding"][0]["expectedHex"] = serde_json::json!("00".repeat(38));

    let error = decode_value(&value).expect_err("wrong-width NodeRef bytes must fail");

    assert!(error.to_string().contains("39 bytes"), "{error}");
}

#[test]
fn static_vector_rejects_a_hash_that_does_not_match_its_preimage() {
    let mut value = fixture_value();
    value["vectors"]["feedEntries"][0]["expected"]["d1"] = serde_json::json!("00".repeat(32));

    let error = decode_value(&value).expect_err("mismatched static digest must fail");

    assert!(error.to_string().contains("does not reproduce"), "{error}");
}

#[test]
fn node_family_rejects_an_unregistered_tag() {
    let mut value = fixture_value();
    value["vectors"]["nodeRefEncoding"][0]["ref"]["family"] = serde_json::json!("object");

    let error = decode_value(&value).expect_err("unregistered family must fail");

    assert!(error.to_string().contains("unknown variant"), "{error}");
}

#[test]
fn registered_node_family_tags_are_exact() {
    let tags = [
        NodeFamily::Clock,
        NodeFamily::State,
        NodeFamily::Directory,
        NodeFamily::Settlement,
        NodeFamily::Visibility,
        NodeFamily::Capsule,
        NodeFamily::Container,
        NodeFamily::Register,
        NodeFamily::Count,
        NodeFamily::Set,
        NodeFamily::Map,
        NodeFamily::Sequence,
        NodeFamily::Text,
        NodeFamily::Tree,
        NodeFamily::Value,
    ]
    .map(NodeFamily::tag);

    assert_eq!(tags, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
}

#[test]
fn terminal_disposition_codes_are_exact() {
    let codes = [
        TerminalDisposition::Applied,
        TerminalDisposition::IdentityConflict,
        TerminalDisposition::StaleEpoch,
        TerminalDisposition::LimitExceeded,
        TerminalDisposition::DependencyCycle,
        TerminalDisposition::DependencyRejected,
        TerminalDisposition::DependencyExcluded,
        TerminalDisposition::InvalidGroup,
        TerminalDisposition::BundleRejected,
    ]
    .map(TerminalDisposition::code);

    assert_eq!(codes, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn duplicate_has_no_terminal_disposition_byte() {
    let error = TerminalDisposition::try_from(InputDisposition::Duplicate)
        .expect_err("duplicate must stay an input classification");

    assert!(error.to_string().contains("no terminal byte"), "{error}");
}

#[test]
fn genesis_prefix_matches_all_registered_canonical_vectors() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let expected = &fixture.vectors.genesis;

    let actual = derive_genesis_prefix(&expected.lineage, expected.epoch.value())
        .expect("genesis canonical derivation");

    assert_eq!(actual, *expected);
}

#[test]
fn feed_entry_vectors_reproduce_every_static_preimage_and_hash() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let actual = fixture
        .vectors
        .feed_entries
        .iter()
        .map(|vector| vector.derived_expected().expect("feed vector derivation"))
        .collect::<Vec<_>>();
    let expected = fixture
        .vectors
        .feed_entries
        .iter()
        .map(|vector| vector.expected.clone())
        .collect::<Vec<_>>();

    assert_eq!(actual, expected);
}

#[test]
fn node_content_vectors_reproduce_hashes_and_reference_bytes() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let actual = fixture
        .vectors
        .node_content
        .iter()
        .map(|vector| {
            let node_ref = vector.derived_ref().expect("node content derivation");
            (node_ref.clone(), node_ref.canonical_bytes())
        })
        .collect::<Vec<_>>();
    let expected = fixture
        .vectors
        .node_content
        .iter()
        .map(|vector| (vector.expected.node_ref(), vector.expected.ref_hex.0))
        .collect::<Vec<_>>();

    assert_eq!(actual, expected);
}

#[test]
fn node_reference_vectors_cover_all_family_and_width_bytes() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");
    let actual = fixture
        .vectors
        .node_ref_encoding
        .iter()
        .map(|vector| vector.node_ref.canonical_bytes())
        .collect::<Vec<_>>();
    let expected = fixture
        .vectors
        .node_ref_encoding
        .iter()
        .map(|vector| vector.expected_hex.0)
        .collect::<Vec<_>>();

    assert_eq!(actual, expected);
}

#[test]
fn integer_bound_vectors_reach_the_complete_domains() {
    let fixture = Fixture::decode_json(&fixture_bytes()).expect("strict fixture");

    assert_eq!(
        (
            fixture.vectors.integer_bounds.commit_ts.value(),
            fixture.vectors.integer_bounds.entry_count.value(),
        ),
        (i64::MAX, u64::MAX)
    );
}
