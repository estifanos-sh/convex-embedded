use convex::Value;
use serde_json::Value as JsonValue;
use storage::{PendingUpload, UploadLease, CURRENT_WIRE_CONTRACT_ID};

use crate::{
    driver, protocol, pull,
    push::{PushEnvelope, PushResponse, ReplicaId, RuntimeWireIdentity},
    upload,
};

fn replica() -> ReplicaId {
    ReplicaId::decode([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]).unwrap()
}

fn corpus() -> JsonValue {
    serde_json::from_str(include_str!("../../../protocol/remote/envelopes.json"))
        .expect("remote parity corpus should parse")
}

fn field<'a>(value: &'a JsonValue, name: &str) -> &'a JsonValue {
    value
        .get(name)
        .unwrap_or_else(|| panic!("corpus is missing {name}"))
}

fn runtime(corpus: &JsonValue) -> RuntimeWireIdentity {
    let runtime = field(corpus, "runtime");
    RuntimeWireIdentity {
        schema_hash: field(runtime, "schemaHash")
            .as_str()
            .expect("schemaHash should be a string")
            .to_owned(),
        module_graph_hash: field(runtime, "moduleGraphHash")
            .as_str()
            .expect("moduleGraphHash should be a string")
            .to_owned(),
        contract_id: field(runtime, "contractId")
            .as_str()
            .expect("contractId should be a string")
            .to_owned(),
    }
}

fn as_convex(value: JsonValue) -> Value {
    Value::try_from(value).expect("corpus value should be a Convex value")
}

fn as_json(value: Value) -> JsonValue {
    value.into()
}

fn json_equivalent(actual: &JsonValue, expected: &JsonValue) -> bool {
    match (actual, expected) {
        (JsonValue::Number(actual), JsonValue::Number(expected)) => {
            actual.as_f64() == expected.as_f64()
        }
        (JsonValue::Array(actual), JsonValue::Array(expected)) => {
            actual.len() == expected.len()
                && actual
                    .iter()
                    .zip(expected)
                    .all(|(actual, expected)| json_equivalent(actual, expected))
        }
        (JsonValue::Object(actual), JsonValue::Object(expected)) => {
            actual.len() == expected.len()
                && actual.iter().all(|(key, actual)| {
                    expected
                        .get(key)
                        .is_some_and(|expected| json_equivalent(actual, expected))
                })
        }
        _ => actual == expected,
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the corpus boundary compares temporary normalized request values directly"
)]
fn assert_json_equivalent(actual: JsonValue, expected: JsonValue) {
    assert!(
        json_equivalent(&actual, &expected),
        "{actual} != {expected}"
    );
}

fn request(corpus: &JsonValue, protocol_name: &str, name: &str) -> JsonValue {
    field(request_vector(corpus, protocol_name, name), "json").clone()
}

fn request_vector<'a>(corpus: &'a JsonValue, protocol_name: &str, name: &str) -> &'a JsonValue {
    field(field(corpus, "requests"), protocol_name)
        .as_array()
        .unwrap_or_else(|| panic!("{protocol_name} requests should be an array"))
        .iter()
        .find(|vector| vector.get("name") == Some(&JsonValue::String(name.to_owned())))
        .unwrap_or_else(|| panic!("{protocol_name} request {name} should exist"))
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the corpus test keeps every request encoder in one parity boundary"
)]
fn remote_corpus_covers_and_matches_request_encoders() {
    let corpus = corpus();
    assert_eq!(field(&corpus, "contractId"), CURRENT_WIRE_CONTRACT_ID);
    let runtime = runtime(&corpus);

    assert_json_equivalent(
        as_json(Value::Object(protocol::identity_args(&[
            CURRENT_WIRE_CONTRACT_ID,
        ]))),
        request(&corpus, "pull", "identity"),
    );
    assert_json_equivalent(
        as_json(Value::Object(
            pull::live_args(
                &runtime,
                "documents:list",
                &serde_json::json!({ "owner": "ada" }),
            )
            .expect("live request should encode"),
        )),
        request(&corpus, "pull", "live"),
    );
    assert_json_equivalent(
        as_json(Value::Object(
            pull::checkpoint_args(
                &runtime,
                "documents:list",
                &serde_json::json!({ "owner": "ada" }),
                "documents",
                "documents:1",
                "body",
                "checkpoint:1",
                2,
                None,
            )
            .expect("checkpoint request should encode"),
        )),
        request(&corpus, "pull", "checkpoint"),
    );
    assert_json_equivalent(
        as_json(Value::Object(
            pull::causal_args(
                &runtime,
                "documents:list",
                &serde_json::json!({ "owner": "ada" }),
                "documents",
                "documents:1",
                "body",
                2,
                Some("cursor:1"),
            )
            .expect("causal request should encode"),
        )),
        request(&corpus, "pull", "causal"),
    );
    assert_json_equivalent(
        as_json(Value::Object(
            pull::cursor_args(
                &runtime,
                "documents:list",
                &serde_json::json!({ "paginationOpts": { "cursor": null, "numItems": 1 } }),
                "/paginationOpts/cursor",
                &serde_json::json!({ "rowId": "documents:1", "values": [{ "field": "_id", "value": "documents:1" }] }),
                Some("cursor:1"),
            )
            .expect("cursor request should encode"),
        )),
        request(&corpus, "pull", "cursor"),
    );

    let mutation = request_vector(&corpus, "push", "mutation");
    let envelope = PushEnvelope::decode(&field(mutation, "envelope").to_string())
        .expect("mutation envelope should decode");
    let mutation = as_json(Value::Object(
        envelope
            .args(&replica(), 0)
            .expect("mutation request should encode"),
    ));
    let mutation_request = field(&mutation, "request");
    assert_eq!(
        field(mutation_request, "replicaId"),
        "00000000000000000000000000000001"
    );
    assert_eq!(
        field(mutation_request, "commitSeq"),
        &as_json(Value::Int64(envelope.commit_seq))
    );
    assert_eq!(
        field(mutation_request, "consumedSeq"),
        &as_json(Value::Int64(0))
    );
    assert!(mutation_request.get("clientId").is_none());
    assert!(mutation_request.get("acknowledgeReplayId").is_none());

    let progress = as_json(Value::Object(
        replica()
            .progress(7, &runtime)
            .expect("progress request should encode"),
    ));
    let progress_request = field(&progress, "request");
    assert_eq!(field(progress_request, "kind"), "progress");
    assert_eq!(
        field(progress_request, "replicaId"),
        "00000000000000000000000000000001"
    );
    assert_eq!(
        field(progress_request, "consumedSeq"),
        &as_json(Value::Int64(7))
    );

    for name in ["with-content-type", "without-content-type"] {
        let expected = request(&corpus, "upload", name);
        let content_type = expected
            .get("contentType")
            .and_then(JsonValue::as_str)
            .map(str::to_owned);
        let actual = upload::args(
            &PendingUpload {
                local_storage_id: "local:blob".to_owned(),
                sha256: "a".repeat(64),
                size: 3,
                content_type,
                lease: UploadLease::Pending,
                created_time: 0,
                updated_time: 0,
            },
            &runtime,
        )
        .expect("upload request should encode");
        assert_json_equivalent(as_json(Value::Object(actual)), expected);
    }
}

#[test]
fn remote_corpus_decodes_every_response_variant() {
    let corpus = corpus();
    let responses = field(&corpus, "responses");
    let identity = field(responses, "identity");
    assert!(
        driver::session::parse_identity_response(identity, &[CURRENT_WIRE_CONTRACT_ID]).is_ok()
    );

    let pull_responses = field(responses, "pull");
    assert!(pull::PullPage::decode(as_convex(field(pull_responses, "live").clone())).is_ok());
    assert!(
        pull::CheckpointPage::decode(as_convex(field(pull_responses, "checkpoint").clone()))
            .is_ok()
    );
    assert!(pull::CausalPage::decode(as_convex(field(pull_responses, "causal").clone())).is_ok());
    assert!(pull::CursorPage::decode(as_convex(field(pull_responses, "cursor").clone())).is_ok());
    assert!(
        pull::CheckpointPage::decode(as_convex(field(pull_responses, "stale").clone())).is_ok()
    );
    assert!(pull::CausalPage::decode(as_convex(field(pull_responses, "stale").clone())).is_ok());

    for response in field(responses, "push")
        .as_array()
        .expect("push responses should be an array")
    {
        assert!(PushResponse::decode(&as_convex(response.clone())).is_ok());
    }
    assert_eq!(
        upload::UploadUrl::decode(as_convex(field(responses, "upload").clone()))
            .expect("upload response should decode"),
        "https://upload.example/1"
    );
}

#[test]
fn remote_corpus_rejections_fail_closed() {
    let corpus = corpus();
    for rejection in field(&corpus, "rejections")
        .as_array()
        .expect("rejections should be an array")
    {
        let target = field(rejection, "target")
            .as_str()
            .expect("rejection target should be a string");
        let rejected =
            match target {
                "identity" => driver::session::parse_identity_response(
                    field(rejection, "json"),
                    &[CURRENT_WIRE_CONTRACT_ID],
                )
                .map(|_| ()),
                "pull" => {
                    pull::PullPage::decode(as_convex(field(rejection, "json").clone())).map(|_| ())
                }
                "checkpoint" => {
                    pull::CheckpointPage::decode(as_convex(field(rejection, "json").clone()))
                        .map(|_| ())
                }
                "causal" => pull::CausalPage::decode(as_convex(field(rejection, "json").clone()))
                    .map(|_| ()),
                "cursor" => pull::CursorPage::decode(as_convex(field(rejection, "json").clone()))
                    .map(|_| ()),
                "push" => {
                    PushResponse::decode(&as_convex(field(rejection, "json").clone())).map(|_| ())
                }
                "upload" => upload::UploadUrl::decode(as_convex(field(rejection, "json").clone()))
                    .map(|_| ()),
                "upload-request" => upload::args(
                    &PendingUpload {
                        local_storage_id: "local:blob".to_owned(),
                        sha256: "a".repeat(64),
                        size: field(field(rejection, "json"), "size")
                            .as_i64()
                            .expect("unsafe size should be an i64"),
                        content_type: None,
                        lease: UploadLease::Pending,
                        created_time: 0,
                        updated_time: 0,
                    },
                    &runtime(&corpus),
                )
                .map(|_| ()),
                "envelope" => PushEnvelope::decode(
                    field(rejection, "json")
                        .as_str()
                        .expect("envelope rejection should be a string"),
                )
                .map(|_| ()),
                other => panic!("unknown rejection target {other}"),
            };
        assert!(rejected.is_err(), "{target} accepted");
    }
}

#[test]
fn remote_corpus_required_response_fields_are_mutation_sensitive() {
    let corpus = corpus();
    let responses = field(&corpus, "responses");
    let pull_live = field(field(responses, "pull"), "live");
    for key in ["members", "changes", "merge"] {
        let mut mutated = pull_live.clone();
        mutated
            .as_object_mut()
            .expect("live pull should be an object")
            .remove(key);
        assert!(
            pull::PullPage::decode(as_convex(mutated)).is_err(),
            "missing {key} was accepted"
        );
    }
    let checkpoint = field(field(responses, "pull"), "checkpoint");
    for key in [
        "checkpoint",
        "chunks",
        "effects",
        "continueCursor",
        "isDone",
    ] {
        let mut mutated = checkpoint.clone();
        mutated
            .as_object_mut()
            .expect("checkpoint should be an object")
            .remove(key);
        assert!(
            pull::CheckpointPage::decode(as_convex(mutated)).is_err(),
            "missing {key} was accepted"
        );
    }
    let causal = field(field(responses, "pull"), "causal");
    for key in ["effects", "continueCursor", "isDone"] {
        let mut mutated = causal.clone();
        mutated
            .as_object_mut()
            .expect("causal should be an object")
            .remove(key);
        assert!(
            pull::CausalPage::decode(as_convex(mutated)).is_err(),
            "missing {key} was accepted"
        );
    }
    let cursor = field(field(responses, "pull"), "cursor");
    for key in ["found", "cursor", "isDone"] {
        let mut mutated = cursor.clone();
        mutated
            .as_object_mut()
            .expect("cursor should be an object")
            .remove(key);
        assert!(
            pull::CursorPage::decode(as_convex(mutated)).is_err(),
            "missing {key} was accepted"
        );
    }
}

#[test]
fn remote_corpus_mutation_envelope_rejects_required_and_unknown_fields() {
    let corpus = corpus();
    let envelope = field(request_vector(&corpus, "push", "mutation"), "envelope");
    for path in [
        &["inserts", "0", "table"][..],
        &["reads", "0", "plainHash"][..],
        &["reads", "0", "merge", "0", "field"][..],
        &["reads", "1", "membersHash"][..],
        &["schedules", "0", "ordinal"][..],
        &["uploads", "0", "mutationId"][..],
        &["afterImages", "0", "value"][..],
        &["merge", "0", "hash"][..],
        &["revisionCheckpoints", "0", "rowId"][..],
        &["revisionCheckpoints", "0", "snapshots", "0", "bytes"][..],
    ] {
        let mut mutated = envelope.clone();
        let mut current = &mut mutated;
        for segment in &path[..path.len() - 1] {
            current = match current {
                JsonValue::Object(fields) => fields
                    .get_mut(*segment)
                    .unwrap_or_else(|| panic!("missing path segment {segment}")),
                JsonValue::Array(values) => {
                    &mut values[segment.parse::<usize>().expect("array index")]
                }
                _ => panic!("non-container path segment {segment}"),
            };
        }
        let last = path.last().expect("path has a field");
        match current {
            JsonValue::Object(fields) => {
                fields.remove(*last).expect("field should exist");
            }
            _ => panic!("mutation path should end in an object"),
        }
        assert!(
            PushEnvelope::decode(&mutated.to_string()).is_err(),
            "missing {} was accepted",
            path.join("/")
        );
    }

    for field in ["unexpected", "replicaId", "consumedSeq"] {
        let mut unknown = envelope.clone();
        unknown
            .as_object_mut()
            .expect("envelope is an object")
            .insert(field.to_owned(), JsonValue::Bool(true));
        assert!(
            PushEnvelope::decode(&unknown.to_string()).is_err(),
            "push envelope accepted {field}"
        );
    }
}
