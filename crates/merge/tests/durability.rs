use std::{fs, path::PathBuf};

#[path = "support/durability.rs"]
mod durability;

use durability::{
    classify_outer_retry, decode_fixture, derive_clock_patricia, derive_representation_gc,
    execute_batch, execute_feed_fold, execute_local_transition, execute_transaction, OrderingStep,
    OrderingSubject,
};

fn fixture_bytes() -> Vec<u8> {
    fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../protocol/merge/hosted/durability.json"),
    )
    .expect("durability fixture")
}

#[test]
fn durability_subject_rejects_an_unknown_context_root() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    let mut frame = value["orderingCases"][0]["envelopes"][0]["fullHex"]
        .as_str()
        .expect("fixture group frame")
        .to_owned();
    frame.replace_range(72..136, &"00".repeat(32));
    value["orderingCases"][0]["envelopes"][0]["fullHex"] = frame.into();

    let fixture = decode_fixture(&serde_json::to_vec(&value).expect("fixture JSON bytes"))
        .expect("strict mutated fixture");
    let subject = OrderingSubject::new(&fixture.ordering_cases[0], &fixture.lineages);
    assert!(!subject.eligible().contains(&"alice-five".to_owned()));
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one end-to-end test keeps the ordered durability state machine auditable"
)]
fn rust_subject_executes_durable_replay_contract() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict durability fixture");
    for test_case in &fixture.ordering_cases {
        let mut subject = OrderingSubject::new(test_case, &fixture.lineages);
        for step in &test_case.steps {
            match step {
                OrderingStep::Eligible { expected } => {
                    assert_eq!(subject.eligible(), *expected, "case: {}", test_case.name);
                }
                OrderingStep::Submit { envelope, expected } => {
                    assert_eq!(
                        subject.submit(envelope),
                        *expected,
                        "case: {}",
                        test_case.name
                    );
                }
                OrderingStep::Offer {
                    envelope,
                    lose_response,
                    expected,
                } => {
                    assert_eq!(
                        subject.offer(envelope, *lose_response),
                        *expected,
                        "case: {}",
                        test_case.name
                    );
                }
                OrderingStep::InstallReceipt { envelope, expected } => {
                    assert_eq!(
                        subject.install_receipt(envelope),
                        *expected,
                        "case: {}",
                        test_case.name
                    );
                }
                OrderingStep::InstallRefusal { envelope, expected } => {
                    assert_eq!(
                        subject.install_refusal(envelope),
                        *expected,
                        "case: {}",
                        test_case.name
                    );
                }
                OrderingStep::HostState { expected } => {
                    assert_eq!(subject.host_state(), *expected, "case: {}", test_case.name);
                }
                OrderingStep::SchedulerState { expected } => {
                    assert_eq!(
                        subject.scheduler_state(),
                        *expected,
                        "case: {}",
                        test_case.name
                    );
                }
                OrderingStep::Reopen => subject = subject.reopen(),
            }
        }
    }

    for test_case in &fixture.transaction_cases {
        assert_eq!(
            execute_transaction(test_case, fixture.fixture_limits, &fixture.lineages),
            test_case.expected,
            "case: {}",
            test_case.name
        );
    }
    for test_case in &fixture.local_transition_cases {
        assert_eq!(
            execute_local_transition(test_case),
            test_case.expected,
            "case: {}",
            test_case.name
        );
    }
    for test_case in &fixture.outer_retry_cases {
        assert_eq!(
            classify_outer_retry(test_case),
            test_case.expected,
            "case: {}",
            test_case.name
        );
    }
    for test_case in &fixture.feed_fold_cases {
        let (attempts, final_state) = execute_feed_fold(test_case).expect("feed fold executes");
        assert_eq!(
            attempts,
            test_case
                .attempts
                .iter()
                .map(|attempt| attempt.expected.clone())
                .collect::<Vec<_>>(),
            "case: {}",
            test_case.name
        );
        assert_eq!(
            final_state, test_case.expected_final,
            "case: {}",
            test_case.name
        );
    }
    assert_eq!(
        derive_representation_gc(&fixture.representation_gc_case, None)
            .expect("representation GC executes"),
        fixture.representation_gc_case.expected,
        "case: {}",
        fixture.representation_gc_case.name
    );
    for mutant in &fixture.representation_gc_case.mutants {
        if matches!(
            mutant.as_str(),
            "malformedRemovalCursor"
                | "preorderDeletesParent"
                | "cursorDepthOverflow"
                | "ignorePins"
                | "missConcurrentPin"
        ) {
            assert!(
                derive_representation_gc(&fixture.representation_gc_case, Some(mutant)).is_err(),
                "invalid representation GC mutant survived: {mutant}"
            );
        } else {
            assert_ne!(
                derive_representation_gc(&fixture.representation_gc_case, Some(mutant))
                    .expect("representation GC mutant executes"),
                fixture.representation_gc_case.expected,
                "representation GC mutant survived: {mutant}"
            );
        }
    }
    assert_eq!(
        derive_clock_patricia(&fixture.clock_patricia_case, None).expect("Patricia subject"),
        fixture.clock_patricia_case.expected,
        "case: {}",
        fixture.clock_patricia_case.name
    );
    for mutant in &fixture.clock_patricia_case.mutants {
        match mutant.as_str() {
            "fakeSummary" | "corruptNode" | "corruptDeepNode" => assert!(
                derive_clock_patricia(&fixture.clock_patricia_case, Some(mutant)).is_err(),
                "Patricia corruption mutant survived: {mutant}"
            ),
            _ => assert_ne!(
                derive_clock_patricia(&fixture.clock_patricia_case, Some(mutant))
                    .expect("Patricia mutant executes"),
                fixture.clock_patricia_case.expected,
                "Patricia mutant survived: {mutant}"
            ),
        }
    }
    assert_eq!(
        execute_batch(&fixture.batch_case),
        fixture.batch_case.expected_remaining,
        "case: {}",
        fixture.batch_case.name
    );
}

#[test]
fn feed_fold_never_removes_an_entry_beyond_the_complete_base() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict durability fixture");
    let mut test_case = fixture.feed_fold_cases[0].clone();
    test_case.initial.feed[0].committed_at = "3".into();
    test_case.attempts.truncate(1);
    let (attempts, _) = execute_feed_fold(&test_case).expect("unsafe deletion is skipped");
    assert_eq!(attempts[0].outcome, "compactionSkipped");
    assert_eq!(attempts[0].read_feed_ids, ["feed-1"]);
    assert!(attempts[0].removed_record_kinds.is_empty());
    assert_eq!(attempts[0].documents_written, 0);
    assert_eq!(attempts[0].documents_deleted, 0);
}

#[test]
fn feed_fold_rejects_a_second_removal_choice() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    value["feedFoldCases"][0]["attempts"][0]["checkpointRemovalId"] =
        serde_json::Value::String("checkpoint-1".into());
    let error = decode_fixture(&serde_json::to_vec(&value).unwrap())
        .expect_err("second removal target must be rejected");
    assert!(
        error.contains("checkpointRemovalId"),
        "unexpected error: {error}"
    );
}

#[test]
fn commit_timestamps_must_fit_positive_convex_int64() {
    for (pointer, value) in [
        ("/feedFoldCases/0/initial/feed/0/committedAt", "0"),
        (
            "/feedFoldCases/0/attempts/0/checkpoint/throughCommitTs",
            "9223372036854775808",
        ),
        (
            "/representationGcCase/pins/0/cutCommitTs",
            "9223372036854775808",
        ),
    ] {
        let mut fixture: serde_json::Value =
            serde_json::from_slice(&fixture_bytes()).expect("fixture JSON");
        *fixture.pointer_mut(pointer).expect("fixture pointer") = value.into();
        let error = decode_fixture(&serde_json::to_vec(&fixture).unwrap())
            .expect_err("invalid commitTs must fail");
        assert!(error.contains("commitTs"), "unexpected error: {error}");
    }
}

#[test]
fn feed_fold_exact_retry_is_derived_from_committed_state() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict durability fixture");
    let mut test_case = fixture.feed_fold_cases[0].clone();
    test_case.attempts[2].checkpoint.root_hashes.reverse();
    let error = execute_feed_fold(&test_case).expect_err("mismatched exact retry must fail");
    assert!(error.contains("does not match committed publication"));
}

#[test]
fn feed_fold_requires_every_base_root_and_member_settlement() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict durability fixture");
    let mut missing_root = fixture.feed_fold_cases[0].clone();
    missing_root.initial.available_root_hashes.pop();
    missing_root.attempts.truncate(1);
    let (attempts, _) = execute_feed_fold(&missing_root).expect("missing root skips removal");
    assert_eq!(attempts[0].documents_deleted, 0);

    let mut missing_settlement = fixture.feed_fold_cases[0].clone();
    missing_settlement.initial.settlement_ids.remove(0);
    missing_settlement.attempts.truncate(1);
    let (attempts, _) =
        execute_feed_fold(&missing_settlement).expect("missing settlement skips removal");
    assert_eq!(attempts[0].documents_deleted, 0);
}

#[test]
fn decoder_rejects_supplied_metrics_identity_and_owner() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    value["transactionCases"][0]["bundle"]["metrics"] = serde_json::json!({
        "members": 0,
        "bodyBytes": 0,
        "distinctContainers": 0
    });
    let error = decode_fixture(&serde_json::to_vec(&value).unwrap()).expect_err("metrics rejected");
    assert!(error.contains("metrics"), "unexpected error: {error}");

    let mut auth: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    auth["transactionCases"][0]["bundle"]["authenticatedAs"] =
        serde_json::Value::String("https://issuer.example|user:forged".into());
    let error = decode_fixture(&serde_json::to_vec(&auth).unwrap()).expect_err("auth rejected");
    assert!(
        error.contains("authenticatedAs"),
        "unexpected error: {error}"
    );

    let mut identity: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    identity["transactionCases"][0]["bundle"]["identityKey"] =
        serde_json::Value::String("ik_forged".into());
    let error =
        decode_fixture(&serde_json::to_vec(&identity).unwrap()).expect_err("identity rejected");
    assert!(error.contains("identityKey"), "unexpected error: {error}");

    let mut owner: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    owner["transactionCases"][0]["bundle"]["outerOwner"] =
        serde_json::Value::String("oo_forged".into());
    let error = decode_fixture(&serde_json::to_vec(&owner).unwrap()).expect_err("owner rejected");
    assert!(error.contains("outerOwner"), "unexpected error: {error}");
}

#[test]
fn canonical_group_bytes_are_not_replaceable_by_declared_container_lists() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    value["transactionCases"][0]["bundle"]["members"][0]["containers"] =
        serde_json::json!(["forged"]);
    let error =
        decode_fixture(&serde_json::to_vec(&value).unwrap()).expect_err("containers rejected");
    assert!(error.contains("containers"), "unexpected error: {error}");
}

#[test]
fn batch_join_uses_intent_identity_instead_of_position() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict durability fixture");
    assert_eq!(fixture.batch_case.responses[0].intent, "intent-b");
    assert_eq!(fixture.batch_case.responses[1].intent, "intent-a");
    assert_eq!(execute_batch(&fixture.batch_case), vec!["intent-b"]);
}

#[test]
fn reordered_handler_members_roll_back_every_speculative_effect() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict durability fixture");
    let mut test_case = fixture.transaction_cases[0].clone();
    test_case.bundle.handler.reached.reverse();
    let result = execute_transaction(&test_case, fixture.fixture_limits, &fixture.lineages);
    assert_eq!(result.outcome, "applicationRefused");
    assert_eq!(result.state.groups, 0);
    assert_eq!(result.state.actors, 0);
    assert_eq!(result.state.ordinary_writes, 0);
    assert_eq!(result.state.schedules, 0);
    assert_eq!(result.state.uploads, 0);
}
