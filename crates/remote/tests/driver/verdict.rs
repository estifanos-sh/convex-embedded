use super::*;

#[test]
fn identity_response_preserves_authenticated_provenance_and_refuses_invalid_snapshots() {
    let token_identifier = "https://issuer.example|user:alpha";
    let raw_key = "ab".repeat(32);
    let snapshot = serde_json::json!({"tokenIdentifier": token_identifier, "subject": "alpha", "issuer": "https://issuer.example"});
    let accepted = parse_identity_response(&serde_json::json!({"identity": snapshot, "identityKey": "existing-namespace", "contractId": storage::CURRENT_WIRE_CONTRACT_ID}), &[storage::CURRENT_WIRE_CONTRACT_ID]).unwrap();
    assert_eq!(accepted.identity_key, "existing-namespace");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(accepted.identity_json.as_deref().unwrap())
            .unwrap(),
        snapshot
    );
    for identity in [
        serde_json::json!({"identityKey": raw_key}),
        serde_json::json!({"tokenIdentifier": 1}),
        serde_json::json!({"tokenIdentifier": "x".repeat(1025)}),
        serde_json::json!([]),
    ] {
        assert!(parse_identity_response(&serde_json::json!({"identity": identity, "identityKey": "existing-namespace", "contractId": storage::CURRENT_WIRE_CONTRACT_ID}), &[storage::CURRENT_WIRE_CONTRACT_ID]).is_err());
    }
}

#[test]
fn identity_response_accepts_only_the_current_contract() {
    let authenticated = parse_identity_response(
        &serde_json::json!({
            "identity": null,
            "identityKey": "deadbeef",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        }),
        &[storage::CURRENT_WIRE_CONTRACT_ID],
    )
    .unwrap();
    assert_eq!(authenticated.identity_key, "deadbeef");
    assert_eq!(authenticated.identity_json, None);

    let unauthenticated = parse_identity_response(
        &serde_json::json!({
            "identity": null,
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        }),
        &[storage::CURRENT_WIRE_CONTRACT_ID],
    )
    .unwrap();
    assert_eq!(
        unauthenticated.identity_key,
        remote::config::EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY
    );
    assert_eq!(unauthenticated.identity_json, None);

    for response in [
        serde_json::json!({
            "identity": null,
            "identityKey": "deadbeef",
        }),
        serde_json::json!({
            "identity": null,
            "identityKey": "deadbeef",
            "contractId": "sha256:unknown-contract",
        }),
    ] {
        assert!(matches!(
            parse_identity_response(&response, &[storage::CURRENT_WIRE_CONTRACT_ID]),
            Err(RemoteError::DeploymentMismatch(_))
        ));
    }
}

#[test]
fn authoritative_settlement_recovers_the_durable_local_address_from_the_prepared_envelope() {
    let store = test_store("remote-authoritative-structural-address.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let driver = test_driver(store, TraceTransport { trace });
    let mut queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    queued.after_images.push(remote::push::RevisionCandidate {
        table: "issues".to_owned(),
        row_id: "issues|11111111111111111111111111111111".to_owned(),
        content: remote::push::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
        collaborative: None,
    });
    let mut prepared = queued.clone();
    prepared.after_images[0].row_id = "j575pnjjhzf95ze91djp5v26b188xreb".to_owned();
    let response = remote::push::PushResponse {
        mutation_id: "edit".to_owned(),
        verdict: remote::push::PushVerdict::Applied,
        reason: None,
        inserts: vec![],
        schedules: vec![],
        uploads: vec![],
        revisions: vec![],
        merge: vec![],
        authoritative: vec![],
    };

    assert_eq!(
        remote::driver::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &prepared,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        AuthoritativeLocalAddress::Matched("issues|11111111111111111111111111111111".to_owned())
    );

    prepared.after_images.clear();
    assert_eq!(
        remote::driver::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &prepared,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        AuthoritativeLocalAddress::SoleDurable(
            "issues|11111111111111111111111111111111".to_owned()
        )
    );

    queued.after_images.clear();
    assert_eq!(
        remote::driver::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &prepared,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        AuthoritativeLocalAddress::AdoptHosted
    );
}

#[test]
fn authoritative_settlement_rejects_one_durable_address_for_two_hosted_rows() {
    let store = test_store("remote-authoritative-ambiguous-address.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let driver = test_driver(store, TraceTransport { trace });
    let mut queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    queued.after_images.push(remote::push::RevisionCandidate {
        table: "issues".to_owned(),
        row_id: "issues|11111111111111111111111111111111".to_owned(),
        content: remote::push::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
        collaborative: None,
    });
    let mut prepared = queued.clone();
    prepared.after_images.clear();
    let response = remote::push::PushResponse {
        mutation_id: "edit".to_owned(),
        verdict: remote::push::PushVerdict::Applied,
        reason: None,
        inserts: vec![],
        schedules: vec![],
        uploads: vec![],
        revisions: vec![],
        merge: vec![],
        authoritative: [
            ("j575pnjjhzf95ze91djp5v26b188xreb", "one"),
            ("k175pnjjhzf95ze91djp5v26b188xreb", "two"),
        ]
        .into_iter()
        .map(|(row_id, title)| remote::push::AuthoritativeChange::Put {
            table: "issues".to_owned(),
            row_id: row_id.to_owned(),
            fields: serde_json::json!({ "title": title }),
            plain_hash: format!("plain:{title}"),
        })
        .collect(),
    };

    let error = remote::driver::verdict::authoritative_projections(
        &driver.db(),
        &queued,
        &prepared,
        &response,
        1,
        None,
    )
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("ambiguous durable local address"));
}

#[test]
fn protocol_mismatch_application_error_has_a_terminal_category() {
    let result = FunctionResult::ConvexError(ConvexError {
        message: "Embedded protocol 5 is not supported.".to_owned(),
        data: Value::Object(BTreeMap::from([(
            "code".to_owned(),
            Value::String("EMBEDDED_PROTOCOL_MISMATCH".to_owned()),
        )])),
    });

    assert!(matches!(
        function_result_error("embedded:pull", &result),
        RemoteError::DeploymentMismatch(message)
            if message.contains("Embedded protocol 5 is not supported")
    ));
}

#[test]
fn a_plain_application_error_is_never_retirement() {
    assert!(matches!(
        function_result_error(
            "embedded:push",
            &FunctionResult::ErrorMessage(
                "Embedded remote client has been permanently retired.".to_owned(),
            ),
        ),
        RemoteError::Protocol(_)
    ));
    assert!(matches!(
        function_result_error(
            "embedded:push",
            &FunctionResult::ErrorMessage("some other failure".to_owned()),
        ),
        RemoteError::Protocol(_)
    ));
}

#[test]
fn rejected_targets_include_merge_only_rows_and_deduplicate_mixed_rows() {
    let mut envelope = remote::push::PushEnvelope {
        mutation_id: "mutation".to_owned(),
        replay_id: "mutation".to_owned(),
        logical_fingerprint: "logical".to_owned(),
        commit_seq: 1,
        runtime: remote::push::RuntimeWireIdentity {
            schema_hash: "schema".to_owned(),
            module_graph_hash: "modules".to_owned(),
            contract_id: "sha256:unknown-contract".to_owned(),
        },
        function: "documents:write".to_owned(),
        args: serde_json::Value::Null,
        result_hash: "result".to_owned(),
        id_paths: Vec::new(),
        mutation_time_hlc: 1.0,
        rng_seed: "seed".to_owned(),
        id_allocations: Vec::new(),
        local_schedule_ids: Vec::new(),
        inserts: Vec::new(),
        read_set: Vec::new(),
        schedules: Vec::new(),
        uploads: Vec::new(),
        after_images: Vec::new(),
        merge: Vec::new(),
        revision_checkpoints: Vec::new(),
    };
    envelope.after_images.push(remote::push::RevisionCandidate {
        table: "documents".to_owned(),
        row_id: "documents|mixed".to_owned(),
        content: remote::push::RevisionContent::Value(serde_json::json!({ "title": "mixed" })),
        collaborative: None,
    });
    envelope.after_images.push(remote::push::RevisionCandidate {
        table: "documents".to_owned(),
        row_id: "documents|plain".to_owned(),
        content: remote::push::RevisionContent::Value(serde_json::json!({ "title": "plain" })),
        collaborative: None,
    });
    envelope.merge.extend([
        remote::push::MergeEffect {
            effect_id: "effect-mixed".to_owned(),
            actor_id: "00000000000000000000000000000001".to_owned(),
            table: "documents".to_owned(),
            row_id: "documents|mixed".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            payload: vec![1],
            hash: String::new(),
            intent: serde_json::json!({}),
        },
        remote::push::MergeEffect {
            effect_id: "effect-merge".to_owned(),
            actor_id: "00000000000000000000000000000001".to_owned(),
            table: "documents".to_owned(),
            row_id: "documents|merge".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            payload: vec![2],
            hash: String::new(),
            intent: serde_json::json!({}),
        },
    ]);

    assert_eq!(
        rejected_write_targets(&envelope),
        BTreeSet::from([
            ("documents", "documents|merge"),
            ("documents", "documents|mixed"),
            ("documents", "documents|plain"),
        ]),
    );
    let plain = ("documents", "documents|plain");
    let merge = ("documents", "documents|merge");
    let none = BTreeMap::new();
    let revised = BTreeMap::from([(
        (plain.0.to_owned(), plain.1.to_owned()),
        "rev:plain".to_owned(),
    )]);
    assert!(!rejected_target_should_retain(
        &envelope, &none, plain, false
    ));
    assert!(rejected_target_should_retain(
        &envelope, &none, merge, false
    ));
    assert!(rejected_target_should_retain(
        &envelope, &revised, plain, false
    ));
    assert!(rejected_target_should_retain(&envelope, &none, plain, true));
}
