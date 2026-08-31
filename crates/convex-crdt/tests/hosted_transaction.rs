use std::{fs, path::PathBuf};

#[path = "support/hosted_transaction.rs"]
mod hosted_transaction;

use hosted_transaction::{
    decode_fixture, derive_identity_key, derive_outer_owner, AttemptOutcome, DependencyContext,
    DependencyKind, DependencyProvenance, GroupCode, GroupRow, Handler, NonterminalCause,
    RejectionScope, SettlementOutcome, Step, Subject,
};

fn fixture_bytes() -> Vec<u8> {
    fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../protocol/crdt/v1/hosted/transaction.json"),
    )
    .expect("hosted transaction fixture")
}

fn fixture_value() -> serde_json::Value {
    serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value")
}

fn decode_value(value: &serde_json::Value) -> Result<hosted_transaction::Fixture, String> {
    decode_fixture(&serde_json::to_vec(value).expect("mutated fixture JSON"))
}

#[test]
fn hosted_reference_fixture_executes_every_step() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    assert_eq!(fixture.format, "convex-crdt-hosted-transaction/v2");
    assert_eq!(fixture.status, "reference-contract");
    assert_eq!(fixture.proof, "test-only-not-real-convex");
    for case in &fixture.cases {
        let mut subject = Subject::new(case);
        for step in &case.steps {
            match step {
                Step::Attempt {
                    authenticated_as,
                    bundle,
                    expected,
                } => {
                    assert_eq!(
                        subject.attempt(bundle, authenticated_as),
                        *expected,
                        "case: {}",
                        case.name
                    );
                }
                Step::Acknowledge {
                    authenticated_as,
                    replay_id,
                    fingerprint,
                    expected,
                } => {
                    assert_eq!(
                        subject.acknowledge(authenticated_as, replay_id, fingerprint),
                        *expected,
                        "case: {}",
                        case.name
                    );
                }
                Step::StartRemoval {
                    lineage,
                    expected_epoch,
                    original_field_id,
                    expected,
                } => {
                    assert_eq!(
                        subject.start_removal(lineage, *expected_epoch, original_field_id),
                        *expected,
                        "case: {}",
                        case.name
                    );
                }
                Step::RemovePage {
                    lineage,
                    limit,
                    expected,
                } => {
                    assert_eq!(
                        subject.remove_page(lineage, *limit),
                        *expected,
                        "case: {}",
                        case.name
                    );
                }
                Step::State { expected } => {
                    assert_eq!(subject.state(), *expected, "case: {}", case.name);
                }
            }
        }
    }
}

#[test]
fn hosted_identity_vectors_derive_from_authenticated_inputs() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    for vector in &fixture.identity_vectors {
        assert_eq!(
            derive_identity_key(&vector.token_identifier).expect("identity derivation"),
            vector.identity_key
        );
        assert_eq!(
            derive_outer_owner(&vector.token_identifier, &vector.replay_id)
                .expect("outer-owner derivation"),
            vector.outer_owner
        );
    }
}

#[test]
fn hosted_decoder_rejects_unknown_bundle_identity_field() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    value["cases"][0]["initial"]["bundles"][0]["identityKey"] =
        serde_json::Value::String("ik1_claimed".into());
    let encoded = serde_json::to_vec(&value).expect("mutated fixture JSON");
    let error = decode_fixture(&encoded).expect_err("caller identity must be rejected");
    assert!(error.contains("identityKey"), "unexpected error: {error}");

    let mut auth_value: serde_json::Value =
        serde_json::from_slice(&fixture_bytes()).expect("fixture JSON value");
    auth_value["cases"][0]["initial"]["bundles"][0]["authenticatedAs"] =
        serde_json::Value::String("https://issuer.example|user:claimed".into());
    let encoded = serde_json::to_vec(&auth_value).expect("mutated fixture JSON");
    let error = decode_fixture(&encoded).expect_err("caller auth must be rejected");
    assert!(
        error.contains("authenticatedAs"),
        "unexpected error: {error}"
    );
}

#[test]
fn different_authenticated_identity_cannot_replace_actor_binding() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("authenticated identity"))
        .expect("actor case");
    let mut subject = Subject::new(case);
    let first = subject.attempt("first", "https://issuer.example|user:alpha");
    let second = subject.attempt("second", "https://issuer.example|user:bob");
    assert!(matches!(
        first,
        hosted_transaction::AttemptOutcome::Applied { .. }
    ));
    assert!(matches!(
        second,
        hosted_transaction::AttemptOutcome::Rejected {
            scope: hosted_transaction::RejectionScope::Outer,
            code: hosted_transaction::GroupCode::IdentityConflict,
            ..
        }
    ));
    assert_eq!(subject.state().groups, 1);
    assert_eq!(subject.state().actors, 1);
}

#[test]
fn absent_acknowledgement_target_is_successful_noop() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("settlement duplicate"))
        .expect("settlement case");
    let mut subject = Subject::new(case);
    let fingerprint = &case.initial.bundles[0].fingerprint;
    assert!(
        !subject
            .acknowledge(
                "https://issuer.example|user:alpha",
                "replay:horizon",
                fingerprint,
            )
            .deleted
    );
    assert_eq!(subject.state().settlements, 0);
}

#[test]
fn unauthenticated_bare_and_forged_private_attempts_publish_nothing() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let actor_case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("authenticated identity"))
        .expect("actor case");
    assert_eq!(
        Subject::unauthenticated_attempt(),
        AttemptOutcome::Nonterminal {
            cause: NonterminalCause::Unauthenticated
        }
    );
    assert_eq!(Subject::new(actor_case).state().settlements, 0);

    let missing = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("caught private"))
        .expect("missing case");
    for forged in [false, true] {
        let mut case = missing.clone();
        let bundle = &mut case.initial.bundles[0];
        bundle.members[0].dependencies.clear();
        bundle.scheduled_effects = 1;
        let reached = bundle.handler.reached().to_vec();
        bundle.handler = if forged {
            Handler::ForgedPrivateSignal { reached }
        } else {
            Handler::BareError { reached }
        };
        let mut subject = Subject::new(&case);
        let outcome = subject.attempt("missing", "https://issuer.example|user:alpha");
        assert_eq!(
            outcome,
            AttemptOutcome::Nonterminal {
                cause: if forged {
                    NonterminalCause::ForgedPrivateSignal
                } else {
                    NonterminalCause::BareError
                }
            }
        );
        assert_eq!(subject.state().groups, 0);
        assert_eq!(subject.state().ordinary_effects, 0);
        assert_eq!(subject.scheduled_effects(), 0);
    }
}

#[test]
fn rejected_dependency_is_terminal_and_caught_missing_rolls_schedule_back() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let missing = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("caught private"))
        .expect("missing case");
    let mut caught = missing.clone();
    caught.initial.bundles[0].scheduled_effects = 1;
    let mut caught_subject = Subject::new(&caught);
    assert_eq!(
        caught_subject.attempt("missing", "https://issuer.example|user:alpha"),
        AttemptOutcome::Nonterminal {
            cause: NonterminalCause::MissingDependency
        }
    );
    assert_eq!(caught_subject.scheduled_effects(), 0);

    let mut rejected = missing.clone();
    let dependency = rejected.initial.bundles[0].members[0].dependencies[0].clone();
    rejected.initial.groups.push(GroupRow {
        lineage: dependency.lineage,
        group_id: dependency.group_id,
        actor_id: "a1_00000000000000000000000000000003".into(),
        epoch: 0,
        fingerprint: rejected.initial.bundles[0].members[0].fingerprint.clone(),
        outer_owner: derive_outer_owner("https://issuer.example|user:alpha", "replay:dependency")
            .expect("dependency owner"),
        identity_key: derive_identity_key("https://issuer.example|user:alpha")
            .expect("dependency identity"),
        outcome: SettlementOutcome::Rejected,
        code: Some(GroupCode::InvalidGroup),
        contexts: vec![hosted_transaction::DependencyContext::Current],
    });
    let mut subject = Subject::new(&rejected);
    assert!(matches!(
        subject.attempt("missing", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            scope: RejectionScope::Bundle,
            code: GroupCode::DependencyRejected,
            ..
        }
    ));
    assert_eq!(subject.state().groups, 2);
    assert_eq!(subject.state().ordinary_effects, 0);
}

#[test]
fn application_refusal_omission_and_reorder_publish_no_speculative_rows() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let base = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("authenticated identity"))
        .expect("actor case");
    for omission in [false, true] {
        let mut case = base.clone();
        let reached = if omission {
            Vec::new()
        } else {
            case.initial.bundles[0].handler.reached().to_vec()
        };
        case.initial.bundles[0].handler = if omission {
            Handler::Success { reached }
        } else {
            Handler::ApplicationFailure { reached }
        };
        let mut subject = Subject::new(&case);
        assert!(matches!(
            subject.attempt("first", "https://issuer.example|user:alpha"),
            AttemptOutcome::Rejected {
                scope: RejectionScope::Outer,
                ..
            }
        ));
        assert_eq!(subject.state().groups, 0);
        assert_eq!(subject.state().actors, 0);
        assert_eq!(subject.state().ordinary_effects, 0);
    }

    let mut reordered = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("mixed post horizon"))
        .expect("mixed case")
        .clone();
    let Handler::Success { reached } = &mut reordered.initial.bundles[0].handler else {
        panic!("success handler")
    };
    reached.reverse();
    let mut subject = Subject::new(&reordered);
    assert!(matches!(
        subject.attempt("manual", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            scope: RejectionScope::Outer,
            ..
        }
    ));
    assert_eq!(subject.state().groups, 1);
    assert_eq!(subject.state().ordinary_effects, 1);
}

#[test]
fn provisional_refusal_or_crdt_only_attempt_cannot_first_map_alias() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let base = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("provisional alias"))
        .expect("alias case");
    let mut refused = base.clone();
    let reached = refused.initial.bundles[0].handler.reached().to_vec();
    refused.initial.bundles[0].handler = Handler::ApplicationFailure { reached };
    let mut subject = Subject::new(&refused);
    assert!(matches!(
        subject.attempt("winner", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected { .. }
    ));
    assert_eq!(subject.state().mappings, 0);
    assert_eq!(subject.state().groups, 0);

    let mut orphan = base.clone();
    orphan.initial.bundles[0].inserts.clear();
    let mut subject = Subject::new(&orphan);
    assert!(matches!(
        subject.attempt("winner", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            code: GroupCode::InvalidGroup,
            ..
        }
    ));
    assert_eq!(subject.state().mappings, 0);
    assert_eq!(subject.state().groups, 0);
}

#[test]
fn exact_rejected_group_reproduces_after_horizon_without_ordinary_effect() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let mut case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("terminal member phases"))
        .expect("phase case")
        .clone();
    let original = case.initial.bundles[0].clone();
    let failing = original.members[1].clone();
    let mut manual = original;
    manual.id = "manual-rejected".into();
    manual.fingerprint = case.initial.bundles[0].members[0].fingerprint.clone();
    manual.ordinary_effects = 1;
    manual.members = vec![failing.clone()];
    manual.handler = Handler::Success {
        reached: vec![failing.key()],
    };
    case.initial.bundles.push(manual);
    let mut subject = Subject::new(&case);
    assert!(matches!(
        subject.attempt("phases", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            code: GroupCode::InvalidGroup,
            ..
        }
    ));
    assert!(
        subject
            .acknowledge(
                "https://issuer.example|user:alpha",
                "replay:phases",
                &case.initial.bundles[0].fingerprint,
            )
            .deleted
    );
    assert!(matches!(
        subject.attempt("manual-rejected", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            code: GroupCode::InvalidGroup,
            ..
        }
    ));
    assert_eq!(subject.state().ordinary_effects, 0);
}

#[test]
fn alias_invalid_group_can_coexist_with_later_authenticated_mapping() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let mut case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("provisional alias"))
        .expect("alias case")
        .clone();
    let reached = case.initial.bundles[0].handler.reached().to_vec();
    case.initial.bundles[0].handler = Handler::SemanticFailure {
        reached: reached.clone(),
        failing: reached[0].clone(),
        code: GroupCode::InvalidGroup,
    };
    let mut subject = Subject::new(&case);
    assert!(matches!(
        subject.attempt("winner", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            code: GroupCode::InvalidGroup,
            ..
        }
    ));
    assert_eq!(subject.state().groups, 1);
    assert_eq!(subject.state().mappings, 0);
    assert!(
        subject
            .acknowledge(
                "https://issuer.example|user:alpha",
                "replay:alias-a",
                &case.initial.bundles[0].fingerprint,
            )
            .deleted
    );
    assert!(matches!(
        subject.attempt("loser", "https://issuer.example|user:alpha"),
        AttemptOutcome::Applied { .. }
    ));
    assert_eq!(subject.state().groups, 2);
    assert_eq!(subject.state().mappings, 1);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one strict-decoder mutant table keeps cross-record parity visible"
)]
fn hosted_decoder_rejects_noncanonical_or_incomplete_identity_facts() {
    let mut wrong_length = fixture_value();
    wrong_length["cases"][0]["initial"]["bundles"][0]["members"][0]["fingerprint"]["length"] =
        31.into();
    let error = decode_value(&wrong_length).expect_err("fingerprint length mismatch");
    assert!(
        error.contains("length") || error.contains("bytesHex"),
        "unexpected error: {error}"
    );

    let mut uppercase_bytes = fixture_value();
    uppercase_bytes["cases"][0]["initial"]["bundles"][0]["members"][0]["fingerprint"]["bytesHex"] =
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
    assert!(decode_value(&uppercase_bytes)
        .expect_err("uppercase fingerprint bytes")
        .contains("canonical"));

    let mut actor_mismatch = fixture_value();
    actor_mismatch["cases"][0]["initial"]["bundles"][0]["members"][0]["actorId"] =
        "a1_00000000000000000000000000000002".into();
    assert!(decode_value(&actor_mismatch)
        .expect_err("group actor mismatch")
        .contains("actor differs"));

    let mut duplicate_lineage = fixture_value();
    let mut duplicate = duplicate_lineage["cases"][0]["initial"]["lineages"][0].clone();
    duplicate["id"] = "same-final-address".into();
    duplicate_lineage["cases"][0]["initial"]["lineages"]
        .as_array_mut()
        .expect("lineages")
        .push(duplicate);
    assert!(decode_value(&duplicate_lineage)
        .expect_err("duplicate canonical lineage")
        .contains("canonical lineage keys"));

    let mut unknown_dependency = fixture_value();
    unknown_dependency["cases"][3]["initial"]["bundles"][0]["members"][0]["dependencies"][0]
        ["lineage"] = "unknown".into();
    assert!(decode_value(&unknown_dependency)
        .expect_err("unknown dependency lineage")
        .contains("dependency names unknown lineage"));

    for (case_index, collection, label) in [
        (2, "groups", "canonical group rows"),
        (2, "actors", "canonical actor rows"),
        (6, "mappings", "canonical mappings"),
    ] {
        let mut duplicate = fixture_value();
        let repeated = duplicate["cases"][case_index]["initial"][collection][0].clone();
        duplicate["cases"][case_index]["initial"][collection]
            .as_array_mut()
            .expect("collection")
            .push(repeated);
        assert!(decode_value(&duplicate)
            .expect_err("duplicate canonical cross-record key")
            .contains(label));
    }

    let mut binding_mismatch = fixture_value();
    binding_mismatch["cases"][2]["initial"]["groups"][0]["identityKey"] =
        derive_identity_key("https://issuer.example|user:bob")
            .expect("bob identity")
            .into();
    assert!(decode_value(&binding_mismatch)
        .expect_err("group binding mismatch")
        .contains("immutable actor binding"));

    let mut identity_vector = fixture_value();
    identity_vector["identityVectors"][0]["identityKey"] = format!("ik1_{}", "0".repeat(64)).into();
    assert!(decode_value(&identity_vector)
        .expect_err("identity derivation mismatch")
        .contains("identity vector derivation mismatch"));

    let mut semantic_code = fixture_value();
    semantic_code["cases"][4]["initial"]["bundles"][0]["handler"]["code"] = "staleEpoch".into();
    assert!(decode_value(&semantic_code)
        .expect_err("non-semantic terminal code")
        .contains("invalidGroup or limitExceeded"));

    let mut duplicate_settlement = fixture_value();
    let settlement = duplicate_settlement["cases"][6]["initial"]["settlements"][0].clone();
    duplicate_settlement["cases"][6]["initial"]["settlements"]
        .as_array_mut()
        .expect("settlements")
        .push(settlement);
    assert!(decode_value(&duplicate_settlement)
        .expect_err("duplicate settlement owner")
        .contains("settlement outer owners"));

    let mut duplicate_claim = fixture_value();
    let claim = duplicate_claim["cases"][6]["initial"]["settlements"][0]["claims"][0].clone();
    duplicate_claim["cases"][6]["initial"]["settlements"][0]["claims"]
        .as_array_mut()
        .expect("claims")
        .push(claim);
    assert!(decode_value(&duplicate_claim)
        .expect_err("duplicate settlement claim")
        .contains("settlement claims"));

    let mut long_ack = fixture_value();
    long_ack["cases"][1]["steps"][2]["replayId"] = "é".repeat(65).into();
    assert!(decode_value(&long_ack)
        .expect_err("oversized acknowledgement replay id")
        .contains("replayId"));

    let mut wrong_guard = fixture_value();
    wrong_guard["cases"][6]["steps"][0]["originalFieldId"] = "forged/preimage".into();
    assert!(decode_value(&wrong_guard)
        .expect_err("wrong removal preimage")
        .contains("removal guard"));

    let mut unknown_page = fixture_value();
    unknown_page["cases"][6]["steps"][5]["lineage"] = "unknown".into();
    assert!(decode_value(&unknown_page)
        .expect_err("unknown removal-page lineage")
        .contains("removal page names unknown lineage"));

    let mut noncanonical_preimage = fixture_value();
    noncanonical_preimage["cases"][0]["initial"]["lineages"][0]["originalFieldId"] =
        "notes/row-1/other".into();
    assert!(decode_value(&noncanonical_preimage)
        .expect_err("noncanonical original field preimage")
        .contains("originalFieldId is not canonical"));

    let mut incomplete_claim = fixture_value();
    incomplete_claim["cases"][6]["initial"]["settlements"][0]["claims"][0]
        .as_object_mut()
        .expect("claim")
        .remove("fingerprint");
    assert!(decode_value(&incomplete_claim)
        .expect_err("incomplete settlement claim")
        .contains("fingerprint"));

    let mut claim_actor_mismatch = fixture_value();
    claim_actor_mismatch["cases"][6]["initial"]["settlements"][0]["claims"][0]["actorId"] =
        "a1_00000000000000000000000000000007".into();
    assert!(decode_value(&claim_actor_mismatch)
        .expect_err("settlement claim actor mismatch")
        .contains("claim group actor differs"));

    for invalid_limit in [0, 65] {
        let mut invalid_page = fixture_value();
        invalid_page["cases"][6]["steps"][5]["limit"] = invalid_limit.into();
        assert!(decode_value(&invalid_page)
            .expect_err("out-of-range removal page")
            .contains("1..=64"));
    }
}

#[test]
fn removal_runtime_rejects_page_limits_outside_closed_range() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("tombstone starts"))
        .expect("removal case");
    for invalid_limit in [0, 65] {
        let mut subject = Subject::new(case);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            subject.remove_page("draft", invalid_limit)
        }))
        .is_err());
        assert_eq!(subject.state().tombstones, 0);
    }
}

#[test]
fn removal_revalidates_guard_after_start() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("tombstone starts"))
        .expect("removal case");
    let mut subject = Subject::new(case);
    assert!(matches!(
        subject.start_removal(
            "draft",
            0,
            "provisional/pf1_a5e0376022ab0df0a2ecc037268fb439715d442c38b3359742776df392a11fee",
        ),
        hosted_transaction::RemovalStart::Started
    ));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        subject.start_removal("draft", 1, "provisional/wrong")
    }))
    .is_err());
    assert_eq!(subject.state().tombstones, 1);
}

#[test]
fn exact_group_rechecks_actor_binding_and_fingerprint_identity_ignores_evidence_bytes() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let base = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("mixed post horizon"))
        .expect("existing group case");
    let mut bob_bound = base.clone();
    let bob = derive_identity_key("https://issuer.example|user:bob").expect("bob identity");
    bob_bound.initial.groups[0].identity_key.clone_from(&bob);
    bob_bound.initial.actors[0].identity_key = bob;
    let mut subject = Subject::new(&bob_bound);
    assert!(matches!(
        subject.attempt("manual", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            scope: RejectionScope::Outer,
            code: GroupCode::IdentityConflict,
            ..
        }
    ));
    assert_eq!(subject.state().groups, 1);

    let mut evidence = base.clone();
    let bundle = evidence.initial.bundles[0].clone();
    let mut fingerprint = bundle.fingerprint.clone();
    fingerprint.bytes_hex = "ff".repeat(fingerprint.length);
    evidence
        .initial
        .settlements
        .push(hosted_transaction::Settlement {
            outer_owner: derive_outer_owner("https://issuer.example|user:alpha", &bundle.replay_id)
                .expect("outer owner"),
            fingerprint,
            claims: bundle
                .members
                .iter()
                .map(|member| hosted_transaction::SettlementClaim {
                    lineage: member.lineage.clone(),
                    group_id: member.group_id.clone(),
                    actor_id: member.actor_id.clone(),
                    fingerprint: member.fingerprint.clone(),
                })
                .collect(),
            outcome: SettlementOutcome::Applied,
            code: None,
        });
    let mut subject = Subject::new(&evidence);
    assert!(matches!(
        subject.attempt("manual", "https://issuer.example|user:alpha"),
        AttemptOutcome::Duplicate {
            settlement: SettlementOutcome::Applied,
            ..
        }
    ));
}

#[test]
fn dependency_admission_is_sequential_typed_and_transactional() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let missing = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("caught private"))
        .expect("missing dependency case");

    let mut excluded = missing.clone();
    let dependency = excluded.initial.bundles[0].members[0].dependencies[0].clone();
    excluded.initial.groups.push(GroupRow {
        lineage: dependency.lineage,
        group_id: dependency.group_id,
        actor_id: "a1_00000000000000000000000000000003".into(),
        epoch: 0,
        fingerprint: excluded.initial.bundles[0].members[0].fingerprint.clone(),
        outer_owner: derive_outer_owner(
            "https://issuer.example|user:alpha",
            "replay:excluded-dependency",
        )
        .expect("dependency owner"),
        identity_key: derive_identity_key("https://issuer.example|user:alpha")
            .expect("dependency identity"),
        outcome: SettlementOutcome::Applied,
        code: None,
        contexts: vec![DependencyContext::RestoreOrigin],
    });
    let reached = excluded.initial.bundles[0].handler.reached().to_vec();
    excluded.initial.bundles[0].handler = Handler::Success { reached };
    let mut subject = Subject::new(&excluded);
    assert!(matches!(
        subject.attempt("missing", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            scope: RejectionScope::Bundle,
            code: GroupCode::DependencyExcluded,
            ..
        }
    ));
    assert_eq!(subject.state().groups, 2);
    assert_eq!(subject.state().ordinary_effects, 0);

    let mut untrusted = excluded.clone();
    untrusted.initial.bundles[0].members[0].dependencies[0].provenance =
        DependencyProvenance::Missing;
    let mut subject = Subject::new(&untrusted);
    assert_eq!(
        subject.attempt("missing", "https://issuer.example|user:alpha"),
        AttemptOutcome::Nonterminal {
            cause: NonterminalCause::MissingDependency
        }
    );
    assert_eq!(subject.state().groups, 1);
    assert_eq!(subject.state().actors, 0);

    let base = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("mixed post horizon"))
        .expect("two-member case");
    let mut internal = base.clone();
    let first = internal.initial.bundles[0].members[0].key();
    internal.initial.bundles[0].members[1]
        .dependencies
        .push(hosted_transaction::DependencyRef {
            lineage: first.lineage,
            group_id: first.group_id,
            kind: DependencyKind::Internal,
            context: DependencyContext::Current,
            provenance: DependencyProvenance::Hosted,
        });
    let mut subject = Subject::new(&internal);
    assert!(matches!(
        subject.attempt("manual", "https://issuer.example|user:alpha"),
        AttemptOutcome::Applied { .. }
    ));
    assert_eq!(subject.state().groups, 2);

    let mut cycle = base.clone();
    let second = cycle.initial.bundles[0].members[1].key();
    cycle.initial.bundles[0].members[1]
        .dependencies
        .push(hosted_transaction::DependencyRef {
            lineage: second.lineage,
            group_id: second.group_id,
            kind: DependencyKind::Internal,
            context: DependencyContext::Current,
            provenance: DependencyProvenance::Hosted,
        });
    let mut subject = Subject::new(&cycle);
    assert!(matches!(
        subject.attempt("manual", "https://issuer.example|user:alpha"),
        AttemptOutcome::Rejected {
            scope: RejectionScope::Bundle,
            code: GroupCode::DependencyCycle,
            ..
        }
    ));
    assert_eq!(subject.state().ordinary_effects, 1);
}

#[test]
fn cached_outer_settlement_requires_complete_ordered_member_claims() {
    let fixture = decode_fixture(&fixture_bytes()).expect("strict hosted fixture");
    let mut case = fixture
        .cases
        .iter()
        .find(|case| case.name.starts_with("mixed post horizon"))
        .expect("two-member case")
        .clone();
    let bundle = case.initial.bundles[0].clone();
    let mut claims: Vec<_> = bundle
        .members
        .iter()
        .map(|member| hosted_transaction::SettlementClaim {
            lineage: member.lineage.clone(),
            group_id: member.group_id.clone(),
            actor_id: member.actor_id.clone(),
            fingerprint: member.fingerprint.clone(),
        })
        .collect();
    claims.reverse();
    case.initial
        .settlements
        .push(hosted_transaction::Settlement {
            outer_owner: derive_outer_owner("https://issuer.example|user:alpha", &bundle.replay_id)
                .expect("outer owner"),
            fingerprint: bundle.fingerprint,
            claims,
            outcome: SettlementOutcome::Applied,
            code: None,
        });
    let mut subject = Subject::new(&case);
    assert_eq!(
        subject.attempt("manual", "https://issuer.example|user:alpha"),
        AttemptOutcome::OuterConflict
    );
    assert_eq!(subject.state().settlements, 1);
    assert_eq!(subject.state().groups, 1);
    assert_eq!(subject.state().ordinary_effects, 1);
}
