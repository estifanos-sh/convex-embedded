#![expect(
    dead_code,
    reason = "this integration lane imports only the checkpoint slice of the shared test oracle"
)]

use std::{fs, path::PathBuf};

#[path = "support/checkpoint_candidate.rs"]
mod checkpoint_candidate;
#[path = "support/normalized_checkpoint.rs"]
mod normalized_checkpoint;
#[path = "support/protocol.rs"]
mod protocol;
#[path = "../src/reference.rs"]
mod reference;

use checkpoint_candidate::{
    canonical_empty_hashes, compute_context_root, derive_causal_height, measure_sparse_advance,
    Fixture, StableTokenKind,
};
use normalized_checkpoint::{
    empty_research_roots, find_group, prefix_subject, Checkpoint, Delivery,
    Fixture as NormalizedFixture, NormalizedSubject,
};
use protocol::{CanonicalValue, Container, ContainerKind, Group, Operation, Scenario};

fn protocol_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/crdt/v1")
        .join(relative)
}

fn fixture_bytes() -> Vec<u8> {
    fs::read(protocol_path("maintenance/checkpoint-causal-context.json"))
        .expect("checkpoint candidate fixture is readable")
}

fn fixture() -> Fixture {
    Fixture::decode_json(&fixture_bytes()).expect("strict checkpoint candidate decode")
}

fn normalized_fixture(candidate: &Fixture) -> NormalizedFixture {
    let bytes = fs::read(protocol_path(&candidate.normalization.fixture))
        .expect("normalized fixture is readable");
    NormalizedFixture::decode_json(&bytes).expect("strict normalized fixture decode")
}

#[test]
fn strict_decoder_rejects_unknown_root_field() {
    let mut input: serde_json::Value = serde_json::from_slice(&fixture_bytes()).unwrap();
    input["escapeHatch"] = serde_json::json!(true);
    assert!(Fixture::decode_json(&serde_json::to_vec(&input).unwrap()).is_err());
}

#[test]
fn promoted_source_free_artifact_hashes_match() {
    use sha2::{Digest, Sha256};

    for artifact in fixture().artifacts {
        let bytes = fs::read(protocol_path(&artifact.path)).unwrap();
        let actual = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(actual, artifact.sha256, "{}", artifact.path);
    }
}

#[test]
fn strict_decoder_rejects_unknown_nested_field() {
    let mut input: serde_json::Value = serde_json::from_slice(&fixture_bytes()).unwrap();
    input["contexts"][0]["entryRuns"][0]["heads"] = serde_json::json!([]);
    assert!(Fixture::decode_json(&serde_json::to_vec(&input).unwrap()).is_err());
}

#[test]
fn strict_decoder_rejects_causal_height_over_u64() {
    let mut input: serde_json::Value = serde_json::from_slice(&fixture_bytes()).unwrap();
    input["contexts"][0]["entryRuns"][0]["terminalHeight"] =
        serde_json::json!("18446744073709551616");
    assert!(Fixture::decode_json(&serde_json::to_vec(&input).unwrap()).is_err());
}

#[test]
fn sparse_context_roots_match_lineage_and_epoch_bound_literals() {
    let fixture = fixture();
    let actual = fixture
        .contexts
        .iter()
        .map(|context| compute_context_root(context, &fixture.lineages))
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let expected = fixture
        .contexts
        .iter()
        .map(|context| context.expected_root.clone())
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
}

#[test]
fn sparse_context_roots_preserve_heights_above_u32_and_js_safe_integer() {
    let fixture = fixture();
    for (name, height) in [
        ("height-over-u32", "4294967296"),
        ("height-over-js-safe", "9007199254740993"),
    ] {
        let context = fixture
            .contexts
            .iter()
            .find(|context| context.name == name)
            .unwrap();
        assert_eq!(context.entry_runs[0].terminal_height, height);
        assert_eq!(
            compute_context_root(context, &fixture.lineages).unwrap(),
            context.expected_root
        );
    }
}

#[test]
fn sparse_context_fixes_all_empty_depth_hashes() {
    let fixture = fixture();
    assert_eq!(canonical_empty_hashes(), fixture.sparse_scale.empty_hashes);
}

#[test]
fn sparse_context_advance_has_fixed_path_work_at_scale() {
    let fixture = fixture();
    let measured = measure_sparse_advance(&fixture.sparse_scale, &fixture.lineages, false).unwrap();
    assert_eq!(
        measured.initial_root,
        fixture.sparse_scale.expected_initial_root
    );
    assert_eq!(
        measured.advanced_root,
        fixture.sparse_scale.expected_advanced_root
    );
    assert_eq!(measured.metrics, fixture.sparse_scale.expected_advance);
}

#[test]
fn sparse_context_full_rebuild_mutant_exceeds_fixed_path_work() {
    let fixture = fixture();
    let measured = measure_sparse_advance(&fixture.sparse_scale, &fixture.lineages, true).unwrap();
    assert!(
        measured.metrics.node_reads > fixture.sparse_scale.expected_advance.node_reads
            && measured.metrics.hashes > fixture.sparse_scale.expected_advance.hashes
            && measured.metrics.allocations > fixture.sparse_scale.expected_advance.allocations
    );
}

#[test]
fn causal_height_derives_from_context_and_overflow_refuses_without_writes() {
    let fixture = fixture();
    for derivation in &fixture.height_derivation {
        let context = fixture
            .contexts
            .iter()
            .find(|context| context.name == derivation.context)
            .unwrap();
        assert_eq!(derive_causal_height(context).unwrap(), derivation.expected);
    }
}

#[test]
fn checkpoint_fixture_rejects_caller_supplied_causal_height() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_bytes()).unwrap();
    value["sparseScale"]["causalHeight"] = serde_json::json!("2");
    assert!(Fixture::decode_json(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn sparse_context_root_binds_maximum_height() {
    let fixture = fixture();
    let mut context = fixture
        .contexts
        .iter()
        .find(|context| context.name == "many-heads")
        .unwrap()
        .clone();
    let expected = compute_context_root(&context, &fixture.lineages).unwrap();
    context.entry_runs[0].terminal_height = "2".to_owned();
    assert_ne!(
        compute_context_root(&context, &fixture.lineages).unwrap(),
        expected
    );
}

#[test]
fn sparse_context_root_binds_lineage_and_epoch() {
    let fixture = fixture();
    let mut context = fixture.contexts[0].clone();
    let expected = compute_context_root(&context, &fixture.lineages).unwrap();
    context.lineage = "messages-other".to_owned();
    assert_ne!(
        compute_context_root(&context, &fixture.lineages).unwrap(),
        expected
    );
}

fn set_scenario() -> Scenario {
    Scenario {
        format: "convex-crdt-scenario/v1".to_owned(),
        law: "candidate.checkpoint-integrated".to_owned(),
        name: "rust real coverage".to_owned(),
        epoch: "1".to_owned(),
        containers: vec![Container {
            id: "tags".to_owned(),
            kind: ContainerKind::Set,
        }],
        groups: vec![],
        deliveries: vec![],
        prefixes: vec![],
        expected: serde_json::json!({}),
    }
}

fn set_group(actor: &str, dependencies: Vec<String>, operations: Vec<Operation>) -> Group {
    set_group_at(actor, "0", dependencies, operations)
}

fn set_group_at(
    actor: &str,
    counter: &str,
    dependencies: Vec<String>,
    operations: Vec<Operation>,
) -> Group {
    Group {
        id: format!("{actor}:{counter}"),
        actor_id: actor.to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: dependencies,
        operations,
    }
}

fn set_add_group_at(actor: &str, counter: &str, dependencies: Vec<String>) -> Group {
    let id = format!("{actor}:{counter}");
    set_group_at(
        actor,
        counter,
        dependencies,
        vec![Operation::SetAdd {
            id: format!("{id}:0"),
            container_id: "tags".to_owned(),
            value: CanonicalValue::String { value: id },
        }],
    )
}

#[test]
fn integrated_context_admission_preserves_counter_zero_and_seals_actor_gaps() {
    let scenario = set_scenario();
    let roots = empty_research_roots();
    let mut subject = NormalizedSubject::empty(&scenario, &roots);

    for index in 0..65 {
        let actor = format!("actor{index:03}");
        assert_eq!(
            subject.deliver(set_add_group_at(&actor, "0", vec![])),
            Delivery::Applied
        );
    }

    let first = set_add_group_at("chain", "0", vec![]);
    assert_eq!(subject.deliver(first.clone()), Delivery::Applied);
    assert_eq!(
        subject.deliver(first),
        Delivery::Duplicate {
            outcome: normalized_checkpoint::SettlementOutcome::Applied,
            code: None,
        },
        "an exact settlement wins before actor-clock admission"
    );
    assert_eq!(
        subject.deliver(set_add_group_at("chain", "1", vec![])),
        Delivery::Invalid("actorChainFork".to_owned())
    );
    assert_eq!(
        subject.deliver(set_add_group_at("chain", "1", vec!["chain:0".to_owned()],)),
        Delivery::Applied
    );

    let mut sealed = NormalizedSubject::empty(&scenario, &roots);
    assert_eq!(
        sealed.deliver(set_add_group_at("gap", "5", vec![])),
        Delivery::Applied
    );
    assert_eq!(
        sealed.deliver(set_add_group_at("gap", "3", vec![])),
        Delivery::Invalid("actorGapSealed".to_owned())
    );
}

#[test]
fn integrated_operation_ordinals_are_exactly_u8() {
    let scenario = set_scenario();
    let roots = empty_research_roots();
    let operations = |actor: &str, count: usize| {
        (0..count)
            .map(|ordinal| Operation::SetAdd {
                id: format!("{actor}:0:{ordinal}"),
                container_id: "tags".to_owned(),
                value: CanonicalValue::String {
                    value: format!("value:{ordinal}"),
                },
            })
            .collect::<Vec<_>>()
    };

    let mut exact = NormalizedSubject::empty(&scenario, &roots);
    assert_eq!(
        exact.deliver(set_group("exact", vec![], operations("exact", 256))),
        Delivery::Applied
    );

    let mut overflow = NormalizedSubject::empty(&scenario, &roots);
    assert!(matches!(
        overflow.deliver(set_group(
            "overflow",
            vec![],
            operations("overflow", 257),
        )),
        Delivery::Invalid(message) if message.contains("operation ordinal exceeds u8")
    ));
}

fn seed_set(
    subject: &mut NormalizedSubject,
    count: usize,
    prefix: &str,
    value: &str,
) -> Vec<String> {
    let mut ids = vec![];
    for (batch, offset) in (0..count).step_by(256).enumerate() {
        let actor = format!("{prefix}{batch:03}");
        let group_id = format!("{actor}:0");
        let operations = (0..(count - offset).min(256))
            .map(|ordinal| Operation::SetAdd {
                id: format!("{group_id}:{ordinal}"),
                container_id: "tags".to_owned(),
                value: CanonicalValue::String {
                    value: value.to_owned(),
                },
            })
            .collect();
        assert_eq!(
            subject.deliver(set_group(&actor, vec![], operations)),
            Delivery::Applied
        );
        ids.push(group_id);
    }
    ids
}

fn retract_group(actor: &str, dependencies: Vec<String>) -> Group {
    set_group(
        actor,
        dependencies,
        vec![Operation::SetRetract {
            id: format!("{actor}:0:0"),
            container_id: "tags".to_owned(),
            value: CanonicalValue::String {
                value: "red".to_owned(),
            },
        }],
    )
}

fn retract_values(actor: &str, dependencies: Vec<String>, values: &[&str]) -> Group {
    let id = format!("{actor}:0");
    set_group(
        actor,
        dependencies,
        values
            .iter()
            .enumerate()
            .map(|(ordinal, value)| Operation::SetRetract {
                id: format!("{id}:{ordinal}"),
                container_id: "tags".to_owned(),
                value: CanonicalValue::String {
                    value: (*value).to_owned(),
                },
            })
            .collect(),
    )
}

#[test]
fn integrated_real_coverage_accepts_4096_and_rolls_back_4097() {
    let scenario = set_scenario();
    let roots = empty_research_roots();
    let mut exact = NormalizedSubject::empty(&scenario, &roots);
    let dependencies = seed_set(&mut exact, 4_096, "seed", "red");
    assert_eq!(
        exact.deliver(retract_group("selector", dependencies)),
        Delivery::Applied
    );
    assert_eq!(exact.coverage()["set"][0].as_array().unwrap().len(), 4_096);

    let mut over = NormalizedSubject::empty(&scenario, &roots);
    let dependencies = seed_set(&mut over, 4_097, "over", "red");
    assert_eq!(
        over.deliver(retract_group("selector", dependencies.clone())),
        Delivery::Rejected("limitExceeded")
    );
    assert_eq!(over.coverage(), serde_json::json!({"set": [], "map": []}));
    assert_eq!(
        over.deliver(retract_group("selector", dependencies.clone())),
        Delivery::Duplicate {
            outcome: normalized_checkpoint::SettlementOutcome::Rejected,
            code: Some(normalized_checkpoint::RejectionCode::LimitExceeded),
        }
    );
    let checkpoint_bytes = serde_json::to_vec(&over.checkpoint()).unwrap();
    assert!(String::from_utf8_lossy(&checkpoint_bytes).contains("\"code\":\"limitExceeded\""));
    let checkpoint = normalized_checkpoint::Checkpoint::decode_json(&checkpoint_bytes).unwrap();
    let mut reopened = NormalizedSubject::reopen(checkpoint);
    assert_eq!(
        reopened.deliver(retract_group("selector", dependencies)),
        Delivery::Duplicate {
            outcome: normalized_checkpoint::SettlementOutcome::Rejected,
            code: Some(normalized_checkpoint::RejectionCode::LimitExceeded),
        }
    );
}

#[test]
fn integrated_group_and_push_coverage_bounds_roll_back_atomically() {
    let scenario = set_scenario();
    let roots = empty_research_roots();
    let seed = |subject: &mut NormalizedSubject, include_fifth: bool| {
        let mut dependencies = vec![];
        for (index, value) in ["red", "blue", "green", "yellow"].iter().enumerate() {
            dependencies.push(seed_set(subject, 4_096, &format!("c{index}a"), value));
        }
        if include_fifth {
            dependencies.push(seed_set(subject, 1, "c4a", "purple"));
        }
        dependencies
    };

    let mut exact = NormalizedSubject::empty(&scenario, &roots);
    let exact_dependencies = seed(&mut exact, false);
    assert_eq!(
        exact.deliver_push(vec![
            retract_values(
                "pushA",
                exact_dependencies[0]
                    .iter()
                    .chain(&exact_dependencies[1])
                    .cloned()
                    .collect(),
                &["red", "blue"],
            ),
            retract_values(
                "pushB",
                exact_dependencies[2]
                    .iter()
                    .chain(&exact_dependencies[3])
                    .cloned()
                    .collect(),
                &["green", "yellow"],
            ),
        ]),
        Delivery::Applied
    );
    let exact_edges: usize = exact.coverage()["set"]
        .as_array()
        .unwrap()
        .iter()
        .map(|items| items.as_array().unwrap().len())
        .sum();
    assert_eq!(exact_edges, 16_384);

    let mut over = NormalizedSubject::empty(&scenario, &roots);
    let over_dependencies = seed(&mut over, true);
    let before = serde_json::to_vec(&over.checkpoint()).unwrap();
    assert_eq!(
        over.deliver_push(vec![
            retract_values(
                "pushA",
                over_dependencies[0]
                    .iter()
                    .chain(&over_dependencies[1])
                    .cloned()
                    .collect(),
                &["red", "blue"],
            ),
            retract_values(
                "pushB",
                over_dependencies[2]
                    .iter()
                    .chain(&over_dependencies[3])
                    .cloned()
                    .collect(),
                &["green", "yellow"],
            ),
            retract_values("pushC", over_dependencies[4].clone(), &["purple"]),
        ]),
        Delivery::Rejected("limitExceeded")
    );
    assert_eq!(serde_json::to_vec(&over.checkpoint()).unwrap(), before);
    assert_eq!(over.coverage(), serde_json::json!({"set": [], "map": []}));

    assert_eq!(
        over.deliver(retract_values(
            "groupOver",
            over_dependencies[0]
                .iter()
                .chain(&over_dependencies[1])
                .chain(&over_dependencies[4])
                .cloned()
                .collect(),
            &["red", "blue", "purple"],
        )),
        Delivery::Rejected("limitExceeded")
    );
    assert_eq!(over.coverage(), serde_json::json!({"set": [], "map": []}));
}

#[test]
fn integrated_coverage_includes_earlier_same_group_ordinal() {
    let scenario = set_scenario();
    let roots = empty_research_roots();
    let mut subject = NormalizedSubject::empty(&scenario, &roots);
    let candidate = set_group(
        "same",
        vec![],
        vec![
            Operation::SetAdd {
                id: "same:0:0".to_owned(),
                container_id: "tags".to_owned(),
                value: CanonicalValue::String {
                    value: "red".to_owned(),
                },
            },
            Operation::SetRetract {
                id: "same:0:1".to_owned(),
                container_id: "tags".to_owned(),
                value: CanonicalValue::String {
                    value: "red".to_owned(),
                },
            },
        ],
    );
    assert_eq!(subject.deliver(candidate), Delivery::Applied);
    assert_eq!(subject.coverage()["set"], serde_json::json!([["same:0:0"]]));
}

fn reopened_normalized(candidate: &Fixture) -> (NormalizedFixture, NormalizedSubject) {
    let normalized = normalized_fixture(candidate);
    let prefix = prefix_subject(&normalized, &normalized.prefix_deliveries[0]);
    let bytes = serde_json::to_vec(&prefix.checkpoint()).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(!text.contains("\"operations\""));
    assert!(!text.contains(&candidate.normalization.source_sentinel));
    let checkpoint = Checkpoint::decode_json(&bytes).unwrap();
    (normalized, NormalizedSubject::reopen(checkpoint))
}

#[test]
fn source_free_reopen_preserves_hidden_and_concurrent_frozen_coverage() {
    let candidate = fixture();
    let (normalized, mut subject) = reopened_normalized(&candidate);
    for id in &candidate.normalization.coverage_delivery {
        assert_eq!(
            subject.deliver(find_group(&normalized, id)),
            Delivery::Applied
        );
    }
    let expected = serde_json::to_value(&candidate.normalization.expected_coverage).unwrap();
    assert_eq!(subject.coverage(), expected);
}

#[test]
fn source_free_reopen_retains_every_stable_token_kind() {
    let candidate = fixture();
    let (normalized, mut subject) = reopened_normalized(&candidate);
    for id in &candidate.normalization.coverage_delivery {
        assert_eq!(
            subject.deliver(find_group(&normalized, id)),
            Delivery::Applied
        );
    }
    let anchors = subject.anchor_resolution();
    for token in &candidate.normalization.stable_tokens {
        let actual = anchors
            .as_array()
            .unwrap()
            .iter()
            .find(|anchor| anchor["id"] == token.id)
            .unwrap();
        let expected_kind = match token.kind {
            StableTokenKind::Sequence => "sequence",
            StableTokenKind::Text => "text",
            StableTokenKind::Tree => "tree",
        };
        assert_eq!(actual["kind"], expected_kind);
        assert_eq!(actual["token"], token.token);
        for (key, expected) in &token.expected {
            assert_eq!(actual[key], *expected, "{} {key}", token.id);
        }
    }
}
