use std::{fs, path::PathBuf};

use crate::protocol::{CanonicalValue, Operation, Scenario};

#[path = "support/normalized_checkpoint.rs"]
mod normalized_checkpoint;
#[path = "support/protocol.rs"]
mod protocol;

use normalized_checkpoint::{
    corrected_late_group, creator_hide_scenario, empty_normalized_roots, find_group,
    late_invalid_group, normalized_group_fingerprint, normalized_sha256, prefix_oracle,
    prefix_subject, visible_json_collision_scenarios, Checkpoint, Delivery, Fixture,
    NormalizedSubject, RejectionCode, SettlementOutcome, SourceBodyOracle, SourceLookupMutant,
};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/maintenance/checkpoint-normalized-source-free.json")
}

fn fixture_bytes() -> Vec<u8> {
    fs::read(fixture_path()).expect("fixture is readable")
}

fn ts_adversarial() -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/maintenance/checkpoint-normalized-adversarial.json");
    serde_json::from_slice(&fs::read(path).expect("TS adversarial artifact is readable"))
        .expect("TS adversarial artifact is JSON")
}

fn ts_canonical_output() -> serde_json::Value {
    serde_json::from_slice(
        &fs::read(canonical_output_path()).expect("TS canonical output is readable"),
    )
    .expect("TS canonical output is JSON")
}

fn canonical_output_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/maintenance/checkpoint-normalized-canonical-output.json")
}

fn fixture() -> Fixture {
    Fixture::decode_json(&fixture_bytes()).expect("strict fixture decode")
}

fn text_scenario(path: &str) -> Scenario {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge")
        .join(path);
    Scenario::decode_json(&fs::read(path).expect("text scenario is readable"))
        .expect("strict text scenario decode")
}

fn normalized_after(
    scenario: &Scenario,
    delivery: &[&str],
    checkpoint_after: usize,
) -> NormalizedSubject {
    let mut subject = NormalizedSubject::empty(scenario, &empty_normalized_roots());
    for (index, id) in delivery.iter().enumerate() {
        let group = scenario
            .groups
            .iter()
            .find(|group| group.id == *id)
            .expect("known text group");
        assert_eq!(subject.deliver(group.clone()), Delivery::Applied);
        if index + 1 == checkpoint_after {
            let bytes =
                serde_json::to_vec(&subject.checkpoint()).expect("checkpoint serialization");
            subject = NormalizedSubject::reopen(
                Checkpoint::decode_json(&bytes).expect("strict checkpoint decode"),
            );
        }
    }
    subject
}

#[test]
fn all_text_mark_affinities_survive_source_free_reopen_and_future_suffix() {
    let scenario = text_scenario("cases/text/marks-affinity.json");
    let delivery = [
        "seed:1", "alice:1", "bob:1", "carol:1", "alice:2", "alice:3",
    ];
    let reopened = normalized_after(&scenario, &delivery, 2);
    let live = normalized_after(&scenario, &delivery, delivery.len());
    assert_eq!(reopened.observe(), scenario.expected);
    assert_eq!(reopened.observe(), live.observe());
    assert!(!serde_json::to_string(&reopened.checkpoint())
        .expect("checkpoint serialization")
        .contains("\"operations\""));
}

#[test]
fn known_retracted_scalar_stays_unmarked_after_source_free_reveal() {
    let scenario = text_scenario("cases/text/marks-concurrent-visibility.json");
    let delivery = [
        "seed:1", "bob:1", "dave:1", "dave:2", "alice:1", "carol:1", "bob:2", "dave:3",
    ];
    let reopened = normalized_after(&scenario, &delivery, 5);
    assert_eq!(reopened.observe(), scenario.expected);
    assert!(reopened.observe()["body"]["marks"]
        .as_array()
        .expect("marks array")
        .iter()
        .all(|mark| mark["item"] != "seed:1:0/1" && mark["item"] != "dave:1:0/0"));
}

fn reopened(fixture: &Fixture) -> NormalizedSubject {
    let checkpoint = prefix_subject(fixture, &fixture.prefix_deliveries[0]).checkpoint();
    let bytes = serde_json::to_vec(&checkpoint).expect("checkpoint serialization");
    assert!(!String::from_utf8_lossy(&bytes).contains("\"operations\""));
    NormalizedSubject::reopen(Checkpoint::decode_json(&bytes).expect("strict checkpoint decode"))
}

fn checkpoint_for_vector(fixture: &Fixture, name: &str, delivery: Vec<String>) -> Checkpoint {
    if name.starts_with("prefix-") {
        prefix_subject(fixture, &delivery).checkpoint()
    } else if name == "restore" {
        let mut subject = reopened(fixture);
        for id in &fixture.restore_flow.before_restore {
            assert_eq!(subject.deliver(find_group(fixture, id)), Delivery::Applied);
        }
        subject.restore(
            &fixture.restore_flow.revision,
            &fixture.restore_flow.next_epoch,
        );
        for id in &fixture.restore_flow.after_restore {
            assert_eq!(subject.deliver(find_group(fixture, id)), Delivery::Applied);
        }
        subject.checkpoint()
    } else {
        let mut subject = reopened(fixture);
        for id in delivery {
            assert_eq!(subject.deliver(find_group(fixture, &id)), Delivery::Applied);
        }
        subject.checkpoint()
    }
}

fn regenerate_canonical_output() -> serde_json::Value {
    let fixture = fixture();
    let mut output = ts_canonical_output();
    for expected in output["groupFingerprint"]["groups"]
        .as_array_mut()
        .expect("group fingerprints")
    {
        let group = find_group(&fixture, expected["id"].as_str().expect("group id"));
        expected["fingerprint"] = normalized_group_fingerprint(&group).into();
    }
    for expected in output["checkpoints"].as_array_mut().expect("checkpoints") {
        let name = expected["name"].as_str().expect("checkpoint name");
        let delivery: Vec<String> =
            serde_json::from_value(expected["delivery"].clone()).expect("checkpoint delivery");
        let bytes = serde_json::to_vec(&checkpoint_for_vector(&fixture, name, delivery))
            .expect("checkpoint serialization");
        expected["byteLength"] = bytes.len().into();
        expected["sha256"] = normalized_sha256(&bytes).into();
    }
    output
}

#[test]
fn canonical_checkpoint_output_is_current() {
    assert_eq!(regenerate_canonical_output(), ts_canonical_output());
}

#[test]
#[ignore = "run to atomically refresh derived normalized checkpoint output"]
fn regenerate_canonical_checkpoint_output() {
    let path = canonical_output_path();
    let current = ts_canonical_output();
    let regenerated = regenerate_canonical_output();
    if regenerated == current {
        return;
    }
    let temporary = path.with_extension("json.next");
    fs::write(
        &temporary,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&regenerated).expect("canonical output JSON")
        ),
    )
    .expect("temporary canonical output");
    fs::rename(temporary, path).expect("atomic canonical output replacement");
}

#[test]
fn strict_source_free_checkpoint_is_canonical_across_prefix_orders() {
    let fixture = fixture();
    assert!(!fixture.name.is_empty());
    let bytes = fixture
        .prefix_deliveries
        .iter()
        .map(|delivery| {
            serde_json::to_vec(&prefix_subject(&fixture, delivery).checkpoint()).unwrap()
        })
        .collect::<Vec<_>>();
    assert!(bytes.windows(2).all(|pair| pair[0] == pair[1]));
    let text = String::from_utf8(bytes[0].clone()).unwrap();
    assert!(!text.contains("operations"));
    assert!(!text.contains("sourceBodies"));
    assert!(!text.contains("\"frontier\""));
    assert!(!text.contains("dependencyGroupIds"));
    assert!(!text.contains("originGroups"));
    assert!(!text.contains("SOURCE_BODY_SENTINEL_Ω😀"));
    assert_eq!(
        Checkpoint::decode_json(text.as_bytes()).unwrap(),
        prefix_subject(&fixture, &fixture.prefix_deliveries[0]).checkpoint()
    );
}

#[test]
fn suffix_delivery_orders_produce_identical_canonical_checkpoint_bytes() {
    let fixture = fixture();
    let bytes = [["carol:1", "bob:1"], ["bob:1", "carol:1"]].map(|delivery| {
        let mut subject = reopened(&fixture);
        for id in delivery {
            assert_eq!(subject.deliver(find_group(&fixture, id)), Delivery::Applied);
        }
        serde_json::to_vec(&subject.checkpoint()).unwrap()
    });
    assert_eq!(bytes[0], bytes[1]);
}

#[test]
fn rust_fingerprints_and_checkpoint_bytes_match_canonical_vectors() {
    let fixture = fixture();
    let vector = ts_canonical_output();
    for expected in vector["groupFingerprint"]["groups"].as_array().unwrap() {
        let group = find_group(&fixture, expected["id"].as_str().unwrap());
        assert_eq!(
            normalized_group_fingerprint(&group),
            expected["fingerprint"].as_str().unwrap()
        );
    }

    for expected in vector["checkpoints"].as_array().unwrap() {
        let name = expected["name"].as_str().unwrap();
        let delivery: Vec<String> = serde_json::from_value(expected["delivery"].clone()).unwrap();
        let checkpoint = checkpoint_for_vector(&fixture, name, delivery);
        let bytes = serde_json::to_vec(&checkpoint).unwrap();
        assert_eq!(
            bytes.len(),
            usize::try_from(expected["byteLength"].as_u64().unwrap()).unwrap(),
            "Rust checkpoint length differs for {name}"
        );
        assert_eq!(
            normalized_sha256(&bytes),
            expected["sha256"].as_str().unwrap(),
            "Rust checkpoint digest differs for {name}"
        );
    }
}

#[test]
fn every_future_suffix_matches_the_independent_source_body_oracle() {
    let fixture = fixture();
    for suffix in &fixture.suffixes {
        let mut oracle = prefix_oracle(&fixture, &fixture.prefix_deliveries[0]);
        let mut normalized = reopened(&fixture);
        assert_eq!(oracle.source_body_count(), 4);
        for id in &suffix.delivery {
            let group = find_group(&fixture, id);
            assert_eq!(
                normalized.deliver(group.clone()),
                oracle.deliver(group),
                "{}: {id}",
                suffix.name
            );
        }
        assert_eq!(
            normalized.observe(),
            oracle.observe(),
            "{} oracle",
            suffix.name
        );
        assert_eq!(
            normalized.observe(),
            suffix.expected,
            "{} literal",
            suffix.name
        );
    }
}

#[test]
fn retraction_coverage_and_retracted_topology_remain_future_addressable() {
    let fixture = fixture();
    let mut subject = reopened(&fixture);
    for id in ["carol:1", "bob:1", "remover:1", "after:1"] {
        assert_eq!(subject.deliver(find_group(&fixture, id)), Delivery::Applied);
    }
    assert_eq!(
        subject.coverage(),
        serde_json::json!({"set":[["seed:1:2"]],"map":[["seed:1:3"]]})
    );
    assert_eq!(
        subject.anchor_resolution(),
        serde_json::json!([
            {"id":"anchor:sequence","kind":"sequence","token":"seed:1:5","available":true,"active":false},
            {"id":"anchor:text","kind":"text","token":"seed:1:6/1","available":true,"retracted":true},
            {"id":"anchor:tree","kind":"tree","token":"seed:1:12","available":true,"active":true}
        ])
    );
    assert!(subject.observe()["setup:1:2"]["text"]
        .as_str()
        .unwrap()
        .contains('Z'));
}

#[test]
fn late_failure_is_atomic_and_corrected_retry_applies_once() {
    let fixture = fixture();
    let mut oracle = prefix_oracle(&fixture, &fixture.prefix_deliveries[0]);
    let mut normalized = reopened(&fixture);
    let before = serde_json::to_vec(&normalized.checkpoint()).unwrap();
    let observed = normalized.observe();
    let source_count = oracle.source_body_count();
    let oracle_observed = oracle.observe();
    assert!(matches!(
        normalized.deliver(late_invalid_group()),
        Delivery::Invalid(_)
    ));
    assert!(matches!(
        oracle.deliver(late_invalid_group()),
        Delivery::Invalid(_)
    ));
    assert_eq!(
        serde_json::to_vec(&normalized.checkpoint()).unwrap(),
        before
    );
    assert_eq!(normalized.observe(), observed);
    assert_eq!(oracle.source_body_count(), source_count);
    assert_eq!(oracle.observe(), oracle_observed);

    let corrected = corrected_late_group();
    assert_eq!(normalized.deliver(corrected.clone()), Delivery::Applied);
    assert_eq!(oracle.deliver(corrected.clone()), Delivery::Applied);
    assert_eq!(normalized.observe(), oracle.observe());
    assert_eq!(
        normalized.deliver(corrected),
        Delivery::Duplicate {
            outcome: SettlementOutcome::Applied,
            code: None
        }
    );
}

#[test]
fn restore_accepts_stable_references_and_reproduces_stale_settlement_after_reopen() {
    let fixture = fixture();
    let mut oracle = prefix_oracle(&fixture, &fixture.prefix_deliveries[0]);
    let mut normalized = reopened(&fixture);
    for id in &fixture.restore_flow.before_restore {
        let group = find_group(&fixture, id);
        assert_eq!(normalized.deliver(group.clone()), oracle.deliver(group));
    }
    oracle.restore(
        &fixture.restore_flow.revision,
        &fixture.restore_flow.next_epoch,
    );
    normalized.restore(
        &fixture.restore_flow.revision,
        &fixture.restore_flow.next_epoch,
    );
    for id in &fixture.restore_flow.after_restore {
        let group = find_group(&fixture, id);
        assert_eq!(normalized.deliver(group.clone()), oracle.deliver(group));
    }
    assert_eq!(normalized.observe(), oracle.observe());
    assert_eq!(normalized.observe(), fixture.restore_flow.expected);

    let stale = find_group(&fixture, &fixture.restore_flow.stale);
    assert_eq!(
        normalized.deliver(stale.clone()),
        Delivery::Rejected("staleEpoch")
    );
    assert_eq!(
        oracle.deliver(stale.clone()),
        Delivery::Rejected("staleEpoch")
    );
    assert_eq!(
        normalized.deliver(stale.clone()),
        Delivery::Duplicate {
            outcome: SettlementOutcome::Rejected,
            code: Some(RejectionCode::StaleEpoch)
        }
    );
    let bytes = serde_json::to_vec(&normalized.checkpoint()).unwrap();
    let mut reopened = NormalizedSubject::reopen(Checkpoint::decode_json(&bytes).unwrap());
    assert_eq!(
        reopened.deliver(stale),
        Delivery::Duplicate {
            outcome: SettlementOutcome::Rejected,
            code: Some(RejectionCode::StaleEpoch)
        }
    );
}

#[test]
fn identity_is_checked_before_epoch_and_visibility_is_constrained() {
    let fixture = fixture();
    let mut subject = reopened(&fixture);
    let exact = find_group(&fixture, "seed:1");
    assert_eq!(
        subject.deliver(exact.clone()),
        Delivery::Duplicate {
            outcome: SettlementOutcome::Applied,
            code: None
        }
    );
    let mut changed = exact;
    let Operation::RegisterAssign { value, .. } = &mut changed.operations[0] else {
        panic!("fixture literal")
    };
    *value = CanonicalValue::String {
        value: "changed".to_owned(),
    };
    assert_eq!(
        subject.deliver(changed),
        Delivery::Rejected("identityConflict")
    );

    let before = serde_json::to_vec(&subject.checkpoint()).unwrap();
    let mut invalid = find_group(&fixture, "alice:2");
    invalid.id = "mallory:1".to_owned();
    invalid.actor_id = "mallory".to_owned();
    invalid.counter = "1".to_owned();
    invalid.dependency_group_ids = vec!["alice:1".to_owned()];
    invalid.operations = vec![Operation::GroupVisibilityAssign {
        id: "mallory:1:0".to_owned(),
        group_id: "alice:1".to_owned(),
        visible: false,
    }];
    assert!(matches!(subject.deliver(invalid), Delivery::Invalid(_)));
    assert_eq!(serde_json::to_vec(&subject.checkpoint()).unwrap(), before);
}

#[test]
fn normalized_delivery_rejects_noncanonical_and_cross_container_groups_atomically() {
    let fixture = fixture();
    let mut subject = reopened(&fixture);
    let before = serde_json::to_vec(&subject.checkpoint()).unwrap();

    let mut noncanonical = find_group(&fixture, "carol:1");
    noncanonical.id = "carol:01".to_owned();
    noncanonical.counter = "01".to_owned();
    for (ordinal, operation) in noncanonical.operations.iter_mut().enumerate() {
        match operation {
            Operation::SetRetract { id, .. }
            | Operation::MapRetract { id, .. }
            | Operation::SequenceInsert { id, .. }
            | Operation::TextMarkAssign { id, .. } => {
                *id = format!("carol:01:{ordinal}");
            }
            _ => unreachable!("carol fixture operations"),
        }
    }
    assert!(matches!(
        subject.deliver(noncanonical),
        Delivery::Invalid(_)
    ));
    assert_eq!(serde_json::to_vec(&subject.checkpoint()).unwrap(), before);

    let mut cross_container = find_group(&fixture, "carol:1");
    let Operation::SequenceInsert { container_id, .. } = &mut cross_container.operations[2] else {
        unreachable!("carol fixture sequence insertion")
    };
    *container_id = "setup:1:10".to_owned();
    assert!(matches!(
        subject.deliver(cross_container),
        Delivery::Invalid(_)
    ));
    assert_eq!(serde_json::to_vec(&subject.checkpoint()).unwrap(), before);
}

#[test]
fn selective_visibility_of_creator_does_not_resurrect_moved_sequence_or_tree_values() {
    let (scenario, roots) = creator_hide_scenario();
    scenario.validate().unwrap();
    let mut oracle = SourceBodyOracle::new(&scenario, &roots);
    let mut subject = NormalizedSubject::empty(&scenario, &roots);
    for group in &scenario.groups {
        assert_eq!(oracle.deliver(group.clone()), Delivery::Applied);
        assert_eq!(subject.deliver(group.clone()), Delivery::Applied);
    }
    assert_eq!(subject.observe(), oracle.observe());
    assert_eq!(
        subject.observe(),
        serde_json::json!({
            "page": {
                "kind": "map",
                "entries": [
                    {"key":"items","value":{"type":"container","containerId":"setup:1:0","kind":"sequence"}},
                    {"key":"outline","value":{"type":"container","containerId":"setup:1:2","kind":"tree"}}
                ]
            },
            "setup:1:0":{"kind":"sequence","elements":[]},
            "setup:1:2":{"kind":"tree","roots":[]}
        })
    );
}

#[test]
fn rust_subject_and_oracle_consume_the_ts_adversarial_creator_artifact() {
    let artifact = ts_adversarial();
    let case = &artifact["creatorHidden"];
    let scenario = Scenario::decode_json(&serde_json::to_vec(&case["scenario"]).unwrap()).unwrap();
    let prefix: Vec<String> = serde_json::from_value(case["prefixDelivery"].clone()).unwrap();
    let suffix: Vec<String> = serde_json::from_value(case["suffixDelivery"].clone()).unwrap();
    let roots = empty_normalized_roots();
    let mut oracle = SourceBodyOracle::new(&scenario, &roots);
    let mut subject = NormalizedSubject::empty(&scenario, &roots);

    for id in &prefix {
        let group = scenario
            .groups
            .iter()
            .find(|group| group.id == *id)
            .unwrap();
        assert_eq!(oracle.deliver(group.clone()), Delivery::Applied);
        assert_eq!(subject.deliver(group.clone()), Delivery::Applied);
    }
    assert_eq!(subject.observe(), case["expectedBefore"]);
    for id in &suffix {
        let group = scenario
            .groups
            .iter()
            .find(|group| group.id == *id)
            .unwrap();
        assert_eq!(oracle.deliver(group.clone()), Delivery::Applied);
        assert_eq!(subject.deliver(group.clone()), Delivery::Applied);
    }
    assert_eq!(subject.observe(), oracle.observe());
    assert_eq!(subject.observe(), case["expectedAfter"]);
}

#[test]
fn strict_decoders_reject_unknown_fields_ranges_and_noncanonical_literals() {
    let bytes = fixture_bytes();
    let mut extra: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    extra["extra"] = serde_json::json!(true);
    assert!(Fixture::decode_json(&serde_json::to_vec(&extra).unwrap()).is_err());
    let mut overflow: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    overflow["roots"]["replicas"][0]["epoch"] = serde_json::json!("18446744073709551616");
    assert!(Fixture::decode_json(&serde_json::to_vec(&overflow).unwrap()).is_err());
    let mut removed_horizon: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    removed_horizon["roots"]["visibilityHorizons"] = serde_json::json!([]);
    assert!(Fixture::decode_json(&serde_json::to_vec(&removed_horizon).unwrap()).is_err());

    let fixture = fixture();
    let checkpoint = prefix_subject(&fixture, &fixture.prefix_deliveries[0]).checkpoint();
    let mut unknown = serde_json::to_value(&checkpoint).unwrap();
    unknown["values"][0]["extra"] = serde_json::json!(true);
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&unknown).unwrap()).is_err());
    let mut ordinal = serde_json::to_value(&checkpoint).unwrap();
    ordinal["values"][0]["priority"]["ordinal"] = serde_json::json!(65_536);
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&ordinal).unwrap()).is_err());
    let mut root = serde_json::to_value(&checkpoint).unwrap();
    root["epoch"] = serde_json::json!("01");
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&root).unwrap()).is_err());
    let mut removed_horizon = serde_json::to_value(&checkpoint).unwrap();
    removed_horizon["roots"]["visibilityHorizons"] = serde_json::json!([]);
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&removed_horizon).unwrap()).is_err());

    let mut settlements = serde_json::to_value(&checkpoint).unwrap();
    settlements["settled"].as_array_mut().unwrap().reverse();
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&settlements).unwrap()).is_err());

    let mut roots = serde_json::to_value(&checkpoint).unwrap();
    roots["roots"]["anchors"].as_array_mut().unwrap().reverse();
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&roots).unwrap()).is_err());

    let mut contributor = serde_json::to_value(&checkpoint).unwrap();
    contributor["values"][0]["contributor"] = serde_json::json!("ghost:1");
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&contributor).unwrap()).is_err());

    let mut height = serde_json::to_value(&checkpoint).unwrap();
    height["settled"][0]["height"] = serde_json::json!("99");
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&height).unwrap()).is_err());

    let mut height_overflow = serde_json::to_value(&checkpoint).unwrap();
    height_overflow["settled"][0]["height"] = serde_json::json!("18446744073709551616");
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&height_overflow).unwrap()).is_err());

    let mut applied_code = serde_json::to_value(&checkpoint).unwrap();
    applied_code["settled"][0]["code"] = serde_json::json!("staleEpoch");
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&applied_code).unwrap()).is_err());

    let mut dangling = serde_json::to_value(&checkpoint).unwrap();
    dangling["sequencePlacements"][0]["after"] = serde_json::json!("ghost:1:0");
    assert!(Checkpoint::decode_json(&serde_json::to_vec(&dangling).unwrap()).is_err());
}

#[test]
fn same_visible_json_can_require_different_results_for_the_same_suffix() {
    let (left_scenario, right_scenario, roots) = visible_json_collision_scenarios();
    left_scenario.validate().unwrap();
    right_scenario.validate().unwrap();
    assert_eq!(&left_scenario.groups[2..], &right_scenario.groups[2..]);

    let mut left = SourceBodyOracle::new(&left_scenario, &roots);
    let mut right = SourceBodyOracle::new(&right_scenario, &roots);
    for group in &left_scenario.groups[..2] {
        assert_eq!(left.deliver(group.clone()), Delivery::Applied);
    }
    for group in &right_scenario.groups[..2] {
        assert_eq!(right.deliver(group.clone()), Delivery::Applied);
    }
    assert_eq!(left.observe(), right.observe());

    for group in &left_scenario.groups[2..] {
        assert_eq!(left.deliver(group.clone()), Delivery::Applied);
        assert_eq!(right.deliver(group.clone()), Delivery::Applied);
    }
    assert_ne!(left.observe(), right.observe());
    assert_eq!(
        (left.observe(), right.observe()),
        (
            serde_json::json!({"tags":{"kind":"set","values":[]}}),
            serde_json::json!({"tags":{"kind":"set","values":[{"type":"string","value":"blue"}]}})
        )
    );
}

#[test]
fn rust_oracle_reproduces_the_ts_visible_json_information_boundary_artifact() {
    let artifact = ts_adversarial();
    let witness = &artifact["visibleJsonWitness"];
    let suffix = witness["suffix"].as_str().unwrap();
    let histories = witness["histories"].as_array().unwrap();
    let roots = empty_normalized_roots();
    let mut observations = Vec::new();

    for history in histories {
        let scenario =
            Scenario::decode_json(&serde_json::to_vec(&history["scenario"]).unwrap()).unwrap();
        let prefix: Vec<String> =
            serde_json::from_value(history["prefixDelivery"].clone()).unwrap();
        let mut oracle = SourceBodyOracle::new(&scenario, &roots);
        for id in prefix {
            let group = scenario.groups.iter().find(|group| group.id == id).unwrap();
            assert_eq!(oracle.deliver(group.clone()), Delivery::Applied);
        }
        assert_eq!(oracle.observe(), witness["expectedBefore"]);
        let group = scenario
            .groups
            .iter()
            .find(|group| group.id == suffix)
            .unwrap();
        assert_eq!(oracle.deliver(group.clone()), Delivery::Applied);
        assert_eq!(oracle.observe(), history["expectedAfter"]);
        observations.push(oracle.observe());
    }
    assert_ne!(observations[0], observations[1]);
}

#[test]
fn source_lookup_mutant_fails_after_checkpoint_deletes_source_bodies() {
    let fixture = fixture();
    let mut correct = reopened(&fixture);
    let group = find_group(&fixture, "carol:1");
    let mut source = SourceLookupMutant::new(correct.checkpoint());
    assert_eq!(correct.deliver(group.clone()), Delivery::Applied);
    assert_eq!(
        source.deliver(group).unwrap_err(),
        "covered source body seed:1 is absent"
    );
}
