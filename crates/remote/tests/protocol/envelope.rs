use base64::Engine as _;
use hegel::generators as gs;
use serde_json::{json, Value as JsonValue};

use remote::push::PushEnvelope;

fn word(tc: &hegel::TestCase) -> String {
    tc.draw(gs::text().min_size(1).max_size(8))
}

/// A queued push envelope with every section populated from drawn values, as the store holds it.
fn envelope(tc: &hegel::TestCase) -> JsonValue {
    let payload: Vec<u8> = tc.draw(gs::vecs(gs::integers::<u8>()).max_size(6));
    let mutation = word(tc);
    json!({
        "mutationId": mutation,
        "replayId": word(tc),
        "logicalFingerprint": word(tc),
        "commitSeq": tc.draw(gs::integers::<i64>().min_value(1).max_value(1 << 40)),
        "clientRuntime": { "schemaHash": word(tc), "moduleGraphHash": word(tc), "contractId": word(tc) },
        "functionName": word(tc),
        "args": { "title": word(tc) },
        "resultHash": word(tc),
        "idPaths": [],
        "mutationTime": tc.draw(gs::integers::<u32>()),
        "randomSeed": word(tc),
        "localInserts": [],
        "localSchedules": [],
        "inserts": [{ "mutationId": mutation, "ordinal": 0, "table": word(tc) }],
        "reads": [
            { "kind": "point", "table": word(tc), "rowId": word(tc), "plainHash": word(tc),
              "merge": [{ "field": word(tc), "epoch": tc.draw(gs::integers::<u32>()), "cursor": word(tc) }] },
            { "kind": "range", "table": word(tc), "index": word(tc), "equality": [],
              "limit": tc.draw(gs::integers::<u8>()), "order": "asc", "membersHash": word(tc),
              "members": [], "memberHashes": [] },
        ],
        "schedules": [{ "mutationId": mutation, "ordinal": 0 }],
        "uploads": [{ "mutationId": mutation, "ordinal": 0 }],
        "afterImages": [{ "content": "value", "table": word(tc), "rowId": word(tc),
                          "value": { "title": word(tc) }, "creationTime": 1 }],
        "merge": [{
            "effectId": word(tc),
            "actorId": "00000000000000000000000000000001",
            "table": word(tc),
            "rowId": word(tc),
            "field": word(tc),
            "kind": "text",
            "paged": false,
            "epoch": tc.draw(gs::integers::<u32>()),
            "payload": { "$bytes": base64::engine::general_purpose::STANDARD.encode(&payload) },
            "hash": remote::codec::sha256_hex(&payload),
            "intent": { "op": "splice", "index": 0, "delete": 0, "insert": word(tc) },
        }],
        "revisionCheckpoints": [{
            "ordinal": 0, "operation": "create", "table": word(tc), "rowId": word(tc),
            "snapshots": [{ "field": word(tc), "kind": "text", "bytes": { "$bytes": base64::engine::general_purpose::STANDARD.encode(&payload) }, "hash": word(tc) }],
        }],
    })
}

fn without(envelope: &JsonValue, path: &[&str]) -> JsonValue {
    let mut mutated = envelope.clone();
    let mut current = &mut mutated;
    for segment in &path[..path.len() - 1] {
        current = match current {
            JsonValue::Object(fields) => fields.get_mut(*segment).expect("path segment"),
            JsonValue::Array(values) => &mut values[segment.parse::<usize>().expect("index")],
            _ => panic!("non-container path segment {segment}"),
        };
    }
    current
        .as_object_mut()
        .expect("path ends in an object")
        .remove(*path.last().expect("path has a field"))
        .expect("field exists");
    mutated
}

/// A drawn queued envelope decodes; without any required field, or with one the store never
/// writes, it is refused; and trailing JSON after it is refused.
#[test]
fn a_drawn_push_envelope_decodes_and_every_required_field_is_required() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let envelope = envelope(&tc);
        assert!(PushEnvelope::decode(&envelope.to_string()).is_ok());
        for path in [
            &["mutationId"][..],
            &["commitSeq"][..],
            &["functionName"][..],
            &["inserts", "0", "table"][..],
            &["reads", "0", "plainHash"][..],
            &["reads", "0", "merge", "0", "field"][..],
            &["reads", "1", "membersHash"][..],
            &["schedules", "0", "ordinal"][..],
            &["uploads", "0", "mutationId"][..],
            &["afterImages", "0", "value"][..],
            &["merge", "0", "hash"][..],
            &["merge", "0", "paged"][..],
            &["revisionCheckpoints", "0", "rowId"][..],
            &["revisionCheckpoints", "0", "snapshots", "0", "bytes"][..],
        ] {
            assert!(
                PushEnvelope::decode(&without(&envelope, path).to_string()).is_err(),
                "missing {} was accepted",
                path.join("/")
            );
        }
        for field in ["unexpected", "replicaId", "consumedSeq"] {
            let mut unknown = envelope.clone();
            unknown[field] = JsonValue::Bool(true);
            assert!(
                PushEnvelope::decode(&unknown.to_string()).is_err(),
                "accepted {field}"
            );
        }
        assert!(PushEnvelope::decode(&format!("{envelope} {{}}")).is_err());
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}
