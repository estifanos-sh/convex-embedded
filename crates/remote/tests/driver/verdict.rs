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

/// A row the deployment's run wrote that this device holds no row of is left to row sync: the
/// settlement binds it to no local row and adopts nothing for it.
#[test]
fn an_authoritative_row_the_device_holds_none_of_is_left_to_row_sync() {
    let store = test_store("remote-authoritative-unheld.db");
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let driver = test_driver(store, TraceTransport { trace });
    let mut queued = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    queued.after_images.push(remote::push::RevisionCandidate {
        table: "issues".to_owned(),
        row_id: "issues|11111111111111111111111111111111".to_owned(),
        content: remote::push::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
        collaborative: None,
    });
    let response = remote::push::PushResponse {
        mutation_id: "edit".to_owned(),
        verdict: remote::push::PushVerdict::Applied,
        reason: None,
        inserts: vec![],
        schedules: vec![],
        uploads: vec![],
        merge: vec![],
        authoritative: vec![remote::push::AuthoritativeChange::Put {
            table: "issues".to_owned(),
            row_id: "j575pnjjhzf95ze91djp5v26b188xreb".to_owned(),
            fields: serde_json::json!({ "title": "swept" }),
            plain_hash: "plain:swept".to_owned(),
        }],
    };
    assert_eq!(
        remote::driver::verdict::local_id_for_authoritative(
            &driver.db(),
            &queued,
            &response,
            "issues",
            "j575pnjjhzf95ze91djp5v26b188xreb",
        )
        .unwrap(),
        None
    );
    assert_eq!(
        remote::driver::verdict::authoritative_projections(
            &driver.db(),
            &queued,
            &response,
            1,
            None
        )
        .unwrap(),
        []
    );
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
}
