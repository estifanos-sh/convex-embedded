use std::{fs, path::PathBuf};

use crate::protocol_model::{fixtures, Scenario};
use serde_json::Value;

#[path = "support/protocol.rs"]
mod protocol_model;

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn decode_error(scenario: &Value) -> String {
    let bytes = serde_json::to_vec(scenario).expect("scenario encodes");
    Scenario::decode_json(&bytes)
        .expect_err("scenario must be rejected")
        .to_string()
}

#[test]
fn rust_independently_decodes_every_normative_case() {
    for path in fixtures("cases") {
        Scenario::decode_json(&read(&path))
            .unwrap_or_else(|error| panic!("invalid case {path}: {error}"));
    }
}

#[test]
fn rust_rejects_unknown_fields_instead_of_versioning_them_by_accident() {
    let mut scenario: Value = serde_json::from_slice(&read("cases/cell/concurrent.json")).unwrap();
    scenario
        .as_object_mut()
        .unwrap()
        .insert("futureMeaning".into(), Value::Bool(true));
    let bytes = serde_json::to_vec(&scenario).unwrap();
    let error = Scenario::decode_json(&bytes).unwrap_err();
    assert!(error.to_string().contains("unknown field"));
}

#[test]
fn rust_rejects_zero_or_multiple_schema_roots() {
    let original: Value =
        serde_json::from_slice(&read("cases/cell/concurrent.json")).expect("fixture JSON");
    for containers in [
        serde_json::json!([]),
        serde_json::json!([
            { "id": "status", "kind": "cell" },
            { "id": "other", "kind": "count" }
        ]),
    ] {
        let mut scenario = original.clone();
        scenario["containers"] = containers;
        assert!(decode_error(&scenario).contains("exactly one root"));
    }
}

#[test]
fn rust_rejects_noncanonical_integer_spellings() {
    let mut scenario: Value = serde_json::from_slice(&read("cases/count/exact.json")).unwrap();
    scenario["groups"][0]["operations"][0]["delta"] = Value::String("01".into());
    let bytes = serde_json::to_vec(&scenario).unwrap();
    let error = Scenario::decode_json(&bytes).unwrap_err();
    assert!(error.to_string().contains("count delta is not canonical"));
}

#[test]
fn rust_rejects_noncanonical_nan_payloads() {
    let mut scenario: Value = serde_json::from_slice(&read("cases/cell/concurrent.json")).unwrap();
    scenario["groups"][0]["operations"][0]["value"] = serde_json::json!({
        "type": "float",
        "bits": "7ff0000000000001"
    });
    let bytes = serde_json::to_vec(&scenario).unwrap();
    let error = Scenario::decode_json(&bytes).unwrap_err();
    assert!(error.to_string().contains("canonical NaN"));
}
