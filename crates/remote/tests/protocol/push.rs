use remote::sync::Value;
use serde_json::json;

use remote::push::{
    BaseVersion, MergeReadWitness, PushEnvelope, PushResponse, PushVerdict, RejectionCode,
    ReplicaId, RuntimeWireIdentity,
};
use remote::RemoteError;

fn replica() -> ReplicaId {
    ReplicaId::decode([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]).unwrap()
}

fn stored(patch: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut value = json!({
        "mutationId": "m1",
        "replayId": "m1",
        "logicalFingerprint": "logical:m1",
        "commitSeq": 1,
        "clientRuntime": {
            "schemaHash": "local",
            "moduleGraphHash": "local",
            "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
        },
        "functionName": "documents:write",
        "args": {},
        "resultHash": "result",
        "idPaths": [],
        "mutationTime": 1,
        "randomSeed": "seed",
        "localInserts": [],
        "localSchedules": [],
        "inserts": [],
        "reads": [],
        "schedules": [],
        "uploads": [],
        "afterImages": [],
        "merge": [],
        "revisionCheckpoints": [],
    });
    patch(&mut value);
    value.to_string()
}

fn envelope_with_merge(actor_id: &str) -> String {
    // Empty payload bytes, so the hash is the SHA-256 of nothing and the fixture needs no
    // crypto of its own; the actor id is the only thing under test here.
    stored(|value| {
        value["merge"] = json!([{
            "effectId": "e1",
            "actorId": actor_id,
            "table": "documents",
            "rowId": "documents|1",
            "field": "body",
            "kind": "text",
            "hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "payload": { "$bytes": "" },
            "intent": { "type": "operation" },
        }]);
    })
}

fn request(json: &str) -> serde_json::Value {
    let envelope = PushEnvelope::decode(json).unwrap();
    serde_json::Value::from(Value::Object(envelope.args(&replica(), 0).unwrap()))["request"].clone()
}

#[test]
fn actor_ids_are_nonzero_lowercase_hex() {
    assert!(PushEnvelope::decode(&envelope_with_merge(storage::SEED_ACTOR_ID)).is_ok());
    for actor in [
        "7",
        "AABBCCDDEEFF00112233445566778899",
        "0".repeat(32).as_str(),
    ] {
        assert!(PushEnvelope::decode(&envelope_with_merge(actor)).is_err());
    }
}

#[test]
fn a_payload_that_does_not_hash_to_its_reference_is_rejected() {
    let json = envelope_with_merge("00000000000000000000000000000001")
        .replace(r#""$bytes":"""#, r#""$bytes":"AQ==""#);
    assert!(PushEnvelope::decode(&json).is_err());
    let json = envelope_with_merge("00000000000000000000000000000001")
        .replace(r#""$bytes":"""#, r#""$bytes":"not base64!""#);
    assert!(PushEnvelope::decode(&json).is_err());
}

#[test]
fn unknown_missing_and_duplicated_fields_are_rejected() {
    let cases = [
        stored(|value| value["argRefs"] = json!([])),
        stored(|value| {
            value.as_object_mut().unwrap().remove("afterImages");
        }),
        stored(|value| value["afterImages"] = json!(7)),
        stored(|value| value["commitSeq"] = json!(1.5)),
        stored(|value| {
            value["reads"] = json!([{
                "kind": "point", "table": "documents", "rowId": "documents|1",
                "plainHash": "plain", "merge": [{ "field": "body", "epoch": 1, "cursor": null }],
            }]);
        }),
        stored(|value| value["merge"] = json!([])).replacen(
            r#""mutationId":"m1""#,
            r#""mutationId":"m1","mutationId":"m2""#,
            1,
        ),
    ];
    for json in cases {
        assert!(
            matches!(PushEnvelope::decode(&json), Err(RemoteError::Protocol(_))),
            "{json}"
        );
    }
}

/// The store names an envelope's replay id and logical fingerprint when it queues it, so an
/// envelope without them is malformed, never read as an older one.
#[test]
fn an_envelope_without_its_replay_id_or_fingerprint_is_refused() {
    for missing in ["replayId", "logicalFingerprint"] {
        let json = stored(|value| {
            value.as_object_mut().unwrap().remove(missing);
        });
        assert!(
            matches!(PushEnvelope::decode(&json), Err(RemoteError::Protocol(_))),
            "{missing}"
        );
    }
    let explicit = PushEnvelope::decode(&stored(|value| {
        value["replayId"] = json!("replay:1");
        value["logicalFingerprint"] = json!("logical:1");
    }))
    .unwrap();
    assert_eq!(explicit.replay_id, "replay:1");
    assert_eq!(explicit.logical_fingerprint, "logical:1");
}

#[test]
fn an_after_image_is_validated_then_sent_without_its_creation_time() {
    let json = stored(|value| {
        value["afterImages"] = json!([{
            "content": "value", "table": "documents", "rowId": "local",
            "value": { "title": "draft" }, "creationTime": 1,
        }]);
    });
    assert_eq!(
        request(&json)["afterImages"],
        json!([{ "content": "value", "table": "documents", "rowId": "local", "value": { "title": "draft" } }])
    );
    for creation_time in [json!(-1), json!("1")] {
        let json = stored(|value| {
            value["afterImages"] = json!([{
                "content": "value", "table": "documents", "rowId": "local",
                "value": {}, "creationTime": creation_time,
            }]);
        });
        assert!(PushEnvelope::decode(&json).is_err());
    }
}

#[test]
fn the_request_carries_replica_progress_as_int64_and_nothing_else() {
    let request = request(&stored(|_| {}));
    assert_eq!(request["replicaId"], "00000000000000000000000000000001");
    assert_eq!(
        request["commitSeq"],
        serde_json::Value::from(Value::Int64(1))
    );
    assert_eq!(
        request["consumedSeq"],
        serde_json::Value::from(Value::Int64(0))
    );
    assert_eq!(request["mutationTime"], json!(1.0));
    assert!(request.get("clientId").is_none());

    let envelope = PushEnvelope::decode(&stored(|_| {})).unwrap();
    assert!(ReplicaId::decode([0; 16]).is_none());
    assert!(envelope.args(&replica(), -1).is_err());
    assert!(envelope.args(&replica(), envelope.commit_seq).is_err());
}

#[test]
fn a_direct_replay_rides_under_the_reserved_argument() {
    let envelope = PushEnvelope::decode(&stored(|value| {
        value["args"] = json!({ "title": "hello" });
    }))
    .unwrap();
    let (path, args) = envelope.direct_args(&replica(), 0).unwrap();
    assert_eq!(path.to_string(), "documents:write");
    let args = serde_json::Value::from(Value::Object(args));
    assert_eq!(args["title"], "hello");
    assert_eq!(args["embeddedReplay"]["mutationId"], "m1");
    assert!(args["embeddedReplay"].get("kind").is_none());
    assert!(args["embeddedReplay"].get("args").is_none());

    let reserved = PushEnvelope::decode(&stored(|value| {
        value["args"] = json!({ "embeddedReplay": {} });
    }))
    .unwrap();
    assert!(reserved.direct_args(&replica(), 0).is_err());
}

#[test]
fn progress_request_carries_the_current_runtime_contract() {
    let runtime = RuntimeWireIdentity {
        schema_hash: "local".to_owned(),
        module_graph_hash: "local".to_owned(),
        contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
    };
    let args = remote::testkit::progress(&replica(), 7, &runtime).unwrap();
    let request = serde_json::Value::from(Value::Object(args))["request"].clone();
    assert_eq!(
        request,
        json!({
            "kind": "progress",
            "replicaId": "00000000000000000000000000000001",
            "consumedSeq": serde_json::Value::from(Value::Int64(7)),
            "runtime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
        })
    );
}

#[test]
fn commit_timestamp_witness_flags_round_trip_and_members_stay_local() {
    let json = stored(|value| {
        value["reads"] = json!([{
            "kind": "range",
            "table": "issues",
            "index": "by_stamp",
            "equality": [{ "field": "stamp", "value": { "$integer": "/////////38=" }, "commitTs": true }],
            "lower": { "field": "stamp", "value": 1, "inclusive": true, "commitTs": true },
            "order": "asc",
            "membersHash": "members",
            "members": ["issues|1"],
            "memberHashes": ["h"],
        }]);
    });
    let envelope = PushEnvelope::decode(&json).unwrap();
    let BaseVersion::Range(range) = &envelope.read_set[0] else {
        panic!("expected range witness");
    };
    assert!(range.equality[0].commit_ts);
    assert!(range.lower.as_ref().unwrap().commit_ts);

    let range = &request(&json)["reads"][0];
    assert_eq!(range["equality"][0]["commitTs"], json!(true));
    assert_eq!(
        range["equality"][0]["value"],
        serde_json::Value::from(Value::Int64(i64::MAX))
    );
    assert!(range.get("members").is_none());
    assert!(range.get("memberHashes").is_none());
    assert!(range.get("upper").is_none());

    let false_flag = stored(|value| {
        value["reads"] = json!([{
            "kind": "range", "table": "issues", "index": "by_stamp",
            "equality": [{ "field": "stamp", "value": 1, "commitTs": false }],
            "order": "asc", "membersHash": "m", "members": [], "memberHashes": [],
        }]);
    });
    assert!(PushEnvelope::decode(&false_flag).is_err());
}

#[test]
fn a_point_witness_sends_the_fields_it_covers() {
    let narrowed = stored(|value| {
        value["reads"] = json!([{
            "kind": "point", "table": "documents", "rowId": "documents|1",
            "plainHash": "plain:title", "fields": ["title"], "merge": [],
        }]);
    });
    let point = &request(&narrowed)["reads"][0];
    assert_eq!(point["plainHash"], "plain:title");
    assert_eq!(point["fields"], json!(["title"]));

    let whole = stored(|value| {
        value["reads"] = json!([{
            "kind": "point", "table": "documents", "rowId": "documents|1",
            "plainHash": "plain:documents", "merge": [],
        }]);
    });
    assert!(request(&whole)["reads"][0].get("fields").is_none());
}

#[test]
fn point_witness_carries_declared_merge_fields_and_omits_an_unknown_cursor() {
    let json = stored(|value| {
        value["reads"] = json!([{
            "kind": "point",
            "table": "documents",
            "rowId": "documents|1",
            "plainHash": "plain:documents",
            "merge": [
                { "field": "body", "epoch": 3, "cursor": "cursor:9" },
                { "field": "votes", "epoch": 0 },
            ],
        }]);
    });
    let envelope = PushEnvelope::decode(&json).unwrap();
    let BaseVersion::Point { merge, version, .. } = &envelope.read_set[0] else {
        panic!("expected point witness");
    };
    assert_eq!(version.to_bits(), 0);
    assert_eq!(
        merge,
        &[
            MergeReadWitness {
                field: "body".to_owned(),
                epoch: 3,
                cursor: Some("cursor:9".to_owned()),
            },
            MergeReadWitness {
                field: "votes".to_owned(),
                epoch: 0,
                cursor: None,
            },
        ]
    );
    assert_eq!(
        request(&json)["reads"][0]["merge"],
        json!([
            { "field": "body", "epoch": 3.0, "cursor": "cursor:9" },
            { "field": "votes", "epoch": 0.0 },
        ])
    );
}

fn failure_response(outcome: &str, error: &serde_json::Value) -> Value {
    Value::try_from(json!({
        "mutationId": "m1",
        "outcome": outcome,
        "error": error,
        "inserts": [],
        "schedules": [],
        "uploads": [],
        "revisions": [],
        "merge": [],
        "authoritative": [],
    }))
    .expect("test response is a Convex value")
}

#[test]
fn an_inadmissible_rejection_decodes_with_its_typed_refusal() {
    let decoded = PushResponse::decode(&failure_response(
        "rejected",
        &json!({ "code": "EMBEDDED_INADMISSIBLE", "refusal": "ownerNotUnique", "reason": "x" }),
    ))
    .expect("an inadmissible rejection decodes");
    assert_eq!(
        decoded.verdict,
        PushVerdict::Rejected(RejectionCode::Inadmissible(
            storage::Refusal::OwnerNotUnique
        ))
    );
    assert_eq!(
        RejectionCode::Inadmissible(storage::Refusal::OwnerNotUnique).as_str(),
        "EMBEDDED_INADMISSIBLE"
    );
    for error in [
        json!({ "code": "EMBEDDED_INADMISSIBLE" }),
        json!({ "code": "EMBEDDED_INADMISSIBLE", "refusal": "notALaw" }),
        json!({ "code": "EMBEDDED_REJECTED", "refusal": "ownerNotUnique" }),
    ] {
        assert!(
            PushResponse::decode(&failure_response("rejected", &error)).is_err(),
            "{error}"
        );
    }
}

#[test]
fn structured_push_failure_codes_decode_to_closed_verdicts() {
    let cases = [
        ("conflict", "EMBEDDED_CONFLICT", PushVerdict::Conflict),
        (
            "rejected",
            "EMBEDDED_REJECTED",
            PushVerdict::Rejected(RejectionCode::Rejected),
        ),
        (
            "rejected",
            "EMBEDDED_DIVERGENCE",
            PushVerdict::Rejected(RejectionCode::Divergence),
        ),
        ("rebase", "EMBEDDED_REBASE", PushVerdict::Rebase),
    ];
    for (outcome, code, expected) in cases {
        let decoded = PushResponse::decode(&failure_response(outcome, &json!({ "code": code })))
            .expect("closed error code should decode");
        assert_eq!(decoded.verdict, expected);
    }
}

#[test]
fn a_rejection_reason_is_carried_bounded_and_only_for_rejections() {
    let long = "x".repeat(2_000);
    let decoded = PushResponse::decode(&failure_response(
        "rejected",
        &json!({ "code": "EMBEDDED_REJECTED", "reason": long }),
    ))
    .expect("a rejection reason decodes");
    assert_eq!(
        decoded.reason.as_deref().map(str::len),
        Some(remote::testkit::PUSH_REASON_MAX)
    );
    let decoded = PushResponse::decode(&failure_response(
        "rejected",
        &json!({ "code": "EMBEDDED_DIVERGENCE" }),
    ))
    .expect("a reason is optional");
    assert_eq!(decoded.reason, None);
}

#[test]
fn malformed_or_unknown_push_failure_codes_are_rejected() {
    let cases = [
        ("conflict", json!("not an object")),
        ("conflict", json!({})),
        ("conflict", json!({ "code": 7 })),
        ("conflict", json!({ "code": "EMBEDDED_REJECTED" })),
        ("rejected", json!({ "code": "EMBEDDED_CONFLICT" })),
        ("rebase", json!({ "code": "EMBEDDED_CONFLICT" })),
        ("rejected", json!({ "code": "CUT4_SEED" })),
        (
            "rejected",
            json!({ "code": "EMBEDDED_REJECTED", "reason": 7 }),
        ),
        (
            "conflict",
            json!({ "code": "EMBEDDED_CONFLICT", "reason": 7 }),
        ),
        (
            "rebase",
            json!({ "code": "EMBEDDED_REBASE", "reason": "not for rebases" }),
        ),
        (
            "rejected",
            json!({ "code": "EMBEDDED_REJECTED", "detail": "nope" }),
        ),
    ];
    for (outcome, error) in cases {
        assert!(
            matches!(
                PushResponse::decode(&failure_response(outcome, &error)),
                Err(RemoteError::Protocol(_))
            ),
            "{outcome} failure must fail closed"
        );
    }
    let applied_with_error = Value::try_from(json!({
        "mutationId": "m1", "outcome": "applied", "result": null,
        "error": { "code": "EMBEDDED_CONFLICT" },
        "inserts": [], "schedules": [], "uploads": [], "revisions": [], "merge": [], "authoritative": [],
    }))
    .unwrap();
    assert!(PushResponse::decode(&applied_with_error).is_err());
}
