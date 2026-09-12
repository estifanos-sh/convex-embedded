#[path = "support/reference.rs"]
mod reference;

use std::{fs, path::PathBuf};

use crate::protocol::Manifest;

#[path = "support/codec_reference.rs"]
mod codec_reference;
#[path = "support/limits_reference.rs"]
mod limits_reference;
#[path = "support/maintenance_reference.rs"]
mod maintenance_reference;
#[path = "support/protocol.rs"]
mod protocol;
// This harness reuses only the independent semantic validator; its stateful subject is exercised
// by semantic_invalid.rs.
#[expect(dead_code)]
#[path = "support/semantic_reference.rs"]
mod semantic_reference;

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn execute_maintenance_trace(path: &str) {
    let scenario = maintenance_reference::MaintenanceScenario::decode_json(&read(path))
        .unwrap_or_else(|error| panic!("invalid maintenance trace {path}: {error}"));
    let attempts: std::collections::HashMap<_, _> = scenario
        .attempts
        .iter()
        .map(|attempt| {
            let bytes = codec_reference::encode_group(&attempt.group).unwrap_or_else(|error| {
                panic!("cannot encode {} in {path}: {error:?}", attempt.id)
            });
            (attempt.id.clone(), bytes)
        })
        .collect();
    let steps = scenario.steps.clone();
    let mut subject = maintenance_reference::MaintenanceSubject::new(scenario);
    for step in steps {
        match step {
            maintenance_reference::MaintenanceStep::Deliver { attempt, expected } => {
                let actual = subject
                    .deliver(&attempts[&attempt])
                    .unwrap_or_else(|error| panic!("cannot decode {attempt}: {error:?}"));
                assert_eq!(actual, expected, "{path} delivery {attempt}");
            }
            maintenance_reference::MaintenanceStep::Maintain { command, expected } => {
                let actual = subject.maintain(&command);
                assert_eq!(actual, expected, "{path} command {command:?}");
            }
            maintenance_reference::MaintenanceStep::Observe { expected } => {
                assert_eq!(subject.observe(), expected, "{path} observation");
            }
            maintenance_reference::MaintenanceStep::Reopen => subject = subject.reopen(),
        }
    }
}

#[test]
fn rust_subject_executes_every_normative_maintenance_trace_from_raw_bytes() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    assert_eq!(manifest.maintenance.len(), 8);
    for file in &manifest.maintenance {
        execute_maintenance_trace(&file.path);
    }
}

#[test]
fn position_anchor_validation_executes_all_stable_token_kind_traces() {
    for path in [
        "maintenance/anchor-token-register.json",
        "maintenance/anchor-token-sequence.json",
        "maintenance/anchor-token-text.json",
        "maintenance/anchor-token-tree.json",
    ] {
        execute_maintenance_trace(path);
    }
}

#[test]
fn maintenance_decoder_rejects_unknown_fields() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&read("maintenance/checkpoint-future-suffix.json"))
            .expect("fixture JSON");
    value
        .as_object_mut()
        .expect("fixture object")
        .insert("extra".to_owned(), serde_json::Value::Bool(true));
    let error = maintenance_reference::MaintenanceScenario::decode_json(
        &serde_json::to_vec(&value).expect("JSON encodes"),
    )
    .expect_err("unknown fields must fail");
    assert!(error.to_string().contains("unknown field `extra`"));
}

#[test]
fn maintenance_decoder_rejects_zero_or_multiple_schema_roots() {
    let original: serde_json::Value =
        serde_json::from_slice(&read("maintenance/checkpoint-future-suffix.json"))
            .expect("fixture JSON");
    for containers in [
        serde_json::json!([]),
        serde_json::json!([
            { "id": "items", "kind": "sequence" },
            { "id": "other", "kind": "count" }
        ]),
    ] {
        let mut value = original.clone();
        value["containers"] = containers;
        let error = maintenance_reference::MaintenanceScenario::decode_json(
            &serde_json::to_vec(&value).expect("JSON encodes"),
        )
        .expect_err("maintenance root cardinality must fail");
        assert!(error.to_string().contains("exactly one root"));
    }
}

#[test]
fn maintenance_decoder_rejects_non_antichain_frontiers() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&read("maintenance/checkpoint-future-suffix.json"))
            .expect("fixture JSON");
    value["steps"][2]["command"]["through"] = serde_json::json!(["alice:1", "alice:2"]);
    let error = maintenance_reference::MaintenanceScenario::decode_json(
        &serde_json::to_vec(&value).expect("JSON encodes"),
    )
    .expect_err("causally related frontier entries must fail");
    assert!(error.to_string().contains("causal antichain"));
}

#[test]
fn maintenance_decoder_rejects_unsorted_and_unknown_frontiers() {
    let original: serde_json::Value =
        serde_json::from_slice(&read("maintenance/checkpoint-future-suffix.json"))
            .expect("fixture JSON");
    for (through, message) in [
        (serde_json::json!(["alice:2", "alice:1"]), "sorted"),
        (serde_json::json!(["ghost:1"]), "unknown group"),
    ] {
        let mut value = original.clone();
        value["steps"][2]["command"]["through"] = through;
        let error = maintenance_reference::MaintenanceScenario::decode_json(
            &serde_json::to_vec(&value).expect("JSON encodes"),
        )
        .expect_err("invalid frontier must fail");
        assert!(error.to_string().contains(message));
    }
}

#[test]
fn maintenance_decoder_rejects_later_epoch_dependency_cycles() {
    let mut value: serde_json::Value =
        serde_json::from_slice(&read("maintenance/rev-restore-stale-epoch.json"))
            .expect("fixture JSON");
    let attempts = value["attempts"].as_array_mut().expect("attempt array");
    for attempt in attempts {
        match attempt["id"].as_str() {
            Some("epoch-2-suffix") => {
                attempt["group"]["dependencyGroupIds"] = serde_json::json!(["adam:1"]);
            }
            Some("suffix-register") => {
                attempt["group"]["dependencyGroupIds"] = serde_json::json!(["bob:1"]);
            }
            _ => {}
        }
    }
    let error = maintenance_reference::MaintenanceScenario::decode_json(
        &serde_json::to_vec(&value).expect("fixture encoding"),
    )
    .expect_err("later-epoch cycle must be rejected");
    assert!(error.to_string().contains("causal cycle"));
}

#[test]
fn maintenance_decoder_rejects_removed_legacy_retirement_and_horizon_vocabulary() {
    let original: serde_json::Value =
        serde_json::from_slice(&read("maintenance/idempotency-rejections.json"))
            .expect("fixture JSON");
    for kind in ["replicaRetire", "visibilityHorizon"] {
        let mut value = original.clone();
        value["steps"][1]["command"] = serde_json::json!({ "kind": kind });
        let error = maintenance_reference::MaintenanceScenario::decode_json(
            &serde_json::to_vec(&value).expect("fixture encoding"),
        )
        .expect_err("removed legacy command must fail");
        assert!(error.to_string().contains("unknown variant"), "{error}");
    }

    let mut value = original;
    value["steps"][3]["expected"] =
        serde_json::json!({ "status": "rejected", "code": "visibilityExpired" });
    let error = maintenance_reference::MaintenanceScenario::decode_json(
        &serde_json::to_vec(&value).expect("fixture encoding"),
    )
    .expect_err("removed legacy disposition must fail");
    assert!(error.to_string().contains("unknown variant"), "{error}");
}

#[test]
fn maintenance_raw_delivery_rejects_malformed_bytes_before_durable_state() {
    let scenario = maintenance_reference::MaintenanceScenario::decode_json(&read(
        "maintenance/checkpoint-future-suffix.json",
    ))
    .expect("valid maintenance trace");
    let mut subject = maintenance_reference::MaintenanceSubject::new(scenario);
    let before = subject.observe();
    let error = subject
        .deliver(b"CC")
        .expect_err("truncated bytes must not reach maintenance semantics");
    assert_eq!(error.code(), "truncated");
    assert_eq!(subject.reopen().observe(), before);
}
