use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use crate::protocol_model::{Manifest, ManifestFile, Scenario, TransitionScenario};
use serde_json::Value;

#[path = "support/protocol.rs"]
mod protocol_model;

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn manifest_files(manifest: &Manifest) -> impl Iterator<Item = &ManifestFile> {
    [
        &manifest.cases,
        &manifest.binding,
        &manifest.transitions,
        &manifest.identity,
        &manifest.maintenance,
        &manifest.capsule,
        &manifest.checkpoint,
        &manifest.limits,
        &manifest.hosted,
        &manifest.codec,
        &manifest.production_codec,
        &manifest.observation,
        &manifest.projection,
        &manifest.invalid,
    ]
    .into_iter()
    .flatten()
}

fn json_paths(root: &Path, directory: &Path, paths: &mut Vec<String>) {
    for entry in fs::read_dir(directory).expect("corpus directory") {
        let path = entry.expect("corpus directory entry").path();
        if path.is_dir() {
            json_paths(root, &path, paths);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
            && path.file_name().is_none_or(|name| name != "manifest.json")
        {
            paths.push(
                path.strip_prefix(root)
                    .expect("corpus path")
                    .to_str()
                    .expect("UTF-8 corpus path")
                    .replace('\\', "/"),
            );
        }
    }
}

fn source_paths(directory: &Path, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("source directory") {
        let path = entry.expect("source directory entry").path();
        if path.is_dir() {
            source_paths(&path, paths);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            paths.push(path);
        }
    }
}

fn protocol_paths(source: &str) -> impl Iterator<Item = &str> {
    source
        .match_indices("protocol/merge/")
        .filter_map(|(start, _)| {
            let path = &source[start + "protocol/merge/".len()..];
            let length = path
                .bytes()
                .take_while(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/')
                })
                .count();
            (!path[..length].is_empty()).then_some(&path[..length])
        })
}

fn decode_error(scenario: &Value) -> String {
    let bytes = serde_json::to_vec(scenario).expect("scenario encodes");
    Scenario::decode_json(&bytes)
        .expect_err("scenario must be rejected")
        .to_string()
}

#[test]
fn rust_independently_decodes_every_normative_case() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    for file in &manifest.cases {
        let path = &file.path;
        assert!(
            path.starts_with("cases/")
                && std::path::Path::new(path)
                    .extension()
                    .is_some_and(|extension| extension == "json")
                && !path.contains(".."),
            "case path is confined to the corpus: {path}"
        );
        let scenario = Scenario::decode_json(&read(path))
            .unwrap_or_else(|error| panic!("invalid case {path}: {error}"));
        assert!(
            manifest.laws.contains(&scenario.law),
            "case {path} names an unregistered law {}",
            scenario.law
        );
    }
    for file in &manifest.transitions {
        let path = &file.path;
        assert!(
            path.starts_with("transitions/")
                && std::path::Path::new(path)
                    .extension()
                    .is_some_and(|extension| extension == "json")
                && !path.contains(".."),
            "transition path is confined to the corpus: {path}"
        );
        let transition = TransitionScenario::decode_json(&read(path))
            .unwrap_or_else(|error| panic!("invalid transition {path}: {error}"));
        for law in transition.laws {
            assert!(
                manifest.laws.contains(&law),
                "transition {path} names unregistered law {law}"
            );
        }
    }
}

#[test]
fn the_manifest_never_lists_the_same_case_twice() {
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    assert_eq!(
        manifest.cases.len(),
        manifest
            .cases
            .iter()
            .map(|file| &file.path)
            .collect::<HashSet<_>>()
            .len()
    );
}

#[test]
fn manifest_lists_every_fixture_once() {
    let root = corpus();
    let manifest = Manifest::decode_json(&read("manifest.json")).expect("valid manifest");
    let files: Vec<_> = manifest_files(&manifest).collect();
    let listed: HashSet<_> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        listed.len(),
        files.len(),
        "manifest paths must be globally unique"
    );

    let mut on_disk = Vec::new();
    json_paths(&root, &root, &mut on_disk);
    on_disk.sort_unstable();
    let mut listed_paths: Vec<_> = listed.into_iter().collect();
    listed_paths.sort_unstable();
    assert_eq!(
        listed_paths, on_disk,
        "manifest must list every fixture exactly once"
    );
}

#[test]
fn merge_source_protocol_paths_exist() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    source_paths(&source, &mut files);
    for file in files {
        let text = fs::read_to_string(&file).expect("read merge source");
        for path in protocol_paths(&text) {
            assert!(
                corpus().join(path).is_file(),
                "{} refers to missing protocol fixture {path}",
                file.display()
            );
        }
    }
}

#[test]
fn rust_rejects_unknown_fields_instead_of_versioning_them_by_accident() {
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/register/concurrent.json")).unwrap();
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
        serde_json::from_slice(&read("cases/register/concurrent.json")).expect("fixture JSON");
    for containers in [
        serde_json::json!([]),
        serde_json::json!([
            { "id": "status", "kind": "register" },
            { "id": "other", "kind": "count" }
        ]),
    ] {
        let mut scenario = original.clone();
        scenario["containers"] = containers;
        assert!(decode_error(&scenario).contains("exactly one root"));
    }
}

#[test]
fn rust_rejects_transitions_with_zero_or_multiple_schema_roots() {
    let original: Value =
        serde_json::from_slice(&read("transitions/delivery.json")).expect("fixture JSON");
    for containers in [
        serde_json::json!([]),
        serde_json::json!([
            { "id": "status", "kind": "register" },
            { "id": "other", "kind": "count" }
        ]),
    ] {
        let mut transition = original.clone();
        transition["containers"] = containers;
        let bytes = serde_json::to_vec(&transition).expect("transition encodes");
        let error = TransitionScenario::decode_json(&bytes)
            .expect_err("transition root cardinality must fail");
        assert!(error.to_string().contains("exactly one root"));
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
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/register/concurrent.json")).unwrap();
    scenario["groups"][0]["operations"][0]["value"] = serde_json::json!({
        "type": "float",
        "bits": "7ff0000000000001"
    });
    let bytes = serde_json::to_vec(&scenario).unwrap();
    let error = Scenario::decode_json(&bytes).unwrap_err();
    assert!(error.to_string().contains("canonical NaN"));
}

#[test]
fn rust_rejects_visibility_across_actor_sessions() {
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/register/concurrent.json")).unwrap();
    scenario["groups"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "bob:2",
            "actorId": "bob",
            "counter": "2",
            "epoch": "1",
            "dependencyGroupIds": ["alice:1", "bob:1"],
            "operations": [{
                "type": "groupVisibilityAssign",
                "id": "bob:2:0",
                "groupId": "alice:1",
                "visible": false
            }]
        }));
    for delivery in scenario["deliveries"].as_array_mut().unwrap() {
        delivery
            .as_array_mut()
            .unwrap()
            .push(Value::String("bob:2".into()));
    }
    let bytes = serde_json::to_vec(&scenario).unwrap();
    let error = Scenario::decode_json(&bytes).unwrap_err();
    assert!(error.to_string().contains("crosses actor sessions"));
}

#[test]
fn rust_rejects_a_root_container_that_aliases_an_operation_id() {
    let scenario = serde_json::json!({
        "law": "container.composition",
        "name": "root alias",
        "epoch": "1",
        "containers": [{ "id": "alice:1:0", "kind": "map" }],
        "groups": [{
            "id": "alice:1",
            "actorId": "alice",
            "counter": "1",
            "epoch": "1",
            "dependencyGroupIds": [],
            "operations": [{
                "type": "mapAssign",
                "id": "alice:1:0",
                "containerId": "alice:1:0",
                "key": "self",
                "value": { "type": "container", "containerId": "alice:1:0", "kind": "map" }
            }]
        }],
        "deliveries": [["alice:1"]],
        "prefixes": [],
        "expected": {}
    });

    assert!(decode_error(&scenario).contains("aliases an operation id"));
}

#[test]
fn rust_rejects_a_container_owner_path_that_does_not_publish_the_child() {
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/container/composition.json")).unwrap();
    scenario["groups"][0]["operations"][0]["owner"]["path"] =
        serde_json::json!([{ "key": "missing" }]);

    assert!(decode_error(&scenario).contains("exactly one matching owner reference"));
}

#[test]
fn rust_rejects_a_published_child_with_the_wrong_kind() {
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/container/composition.json")).unwrap();
    scenario["groups"][0]["operations"][1]["value"]["entries"][0]["value"]["kind"] =
        Value::String("map".into());

    assert!(decode_error(&scenario).contains("mismatched kind"));
}

#[test]
fn rust_rejects_a_dynamic_container_published_more_than_once() {
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/container/composition.json")).unwrap();
    scenario["groups"][0]["operations"][1]["value"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "key": "titleCopy",
            "value": { "type": "container", "containerId": "alice:1:0", "kind": "text" }
        }));

    assert!(decode_error(&scenario).contains("exactly one matching owner reference"));
}

#[test]
fn rust_rejects_a_dynamic_container_ownership_cycle() {
    let scenario = serde_json::json!({
        "law": "container.composition",
        "name": "ownership cycle",
        "epoch": "1",
        "containers": [{ "id": "root", "kind": "count" }],
        "groups": [{
            "id": "alice:1",
            "actorId": "alice",
            "counter": "1",
            "epoch": "1",
            "dependencyGroupIds": [],
            "operations": [
                {
                    "type": "containerCreate",
                    "id": "alice:1:0",
                    "kind": "map",
                    "owner": { "operationId": "alice:1:3", "path": [] }
                },
                {
                    "type": "containerCreate",
                    "id": "alice:1:1",
                    "kind": "map",
                    "owner": { "operationId": "alice:1:2", "path": [] }
                },
                {
                    "type": "mapAssign",
                    "id": "alice:1:2",
                    "containerId": "alice:1:0",
                    "key": "child",
                    "value": { "type": "container", "containerId": "alice:1:1", "kind": "map" }
                },
                {
                    "type": "mapAssign",
                    "id": "alice:1:3",
                    "containerId": "alice:1:1",
                    "key": "child",
                    "value": { "type": "container", "containerId": "alice:1:0", "kind": "map" }
                }
            ]
        }],
        "deliveries": [["alice:1"]],
        "prefixes": [],
        "expected": {}
    });

    assert!(decode_error(&scenario).contains("ownership cycle"));
}

#[test]
fn rust_rejects_a_noncausal_dynamic_target() {
    let mut scenario: Value =
        serde_json::from_slice(&read("cases/container/composition.json")).unwrap();
    scenario["groups"][1]["dependencyGroupIds"] = serde_json::json!([]);

    let error = decode_error(&scenario);
    assert!(error.contains("noncausal target container"), "{error}");
}

#[test]
fn rust_rejects_an_edit_authored_after_its_container_became_dormant() {
    let scenario = serde_json::json!({
        "law": "container.composition",
        "name": "dormant edit",
        "epoch": "1",
        "containers": [{ "id": "page", "kind": "map" }],
        "groups": [
            {
                "id": "alice:1",
                "actorId": "alice",
                "counter": "1",
                "epoch": "1",
                "dependencyGroupIds": [],
                "operations": [
                    {
                        "type": "containerCreate",
                        "id": "alice:1:0",
                        "kind": "text",
                        "owner": { "operationId": "alice:1:1", "path": [] }
                    },
                    {
                        "type": "mapAssign",
                        "id": "alice:1:1",
                        "containerId": "page",
                        "key": "body",
                        "value": { "type": "container", "containerId": "alice:1:0", "kind": "text" }
                    },
                    {
                        "type": "textInsert",
                        "id": "alice:1:2",
                        "containerId": "alice:1:0",
                        "afterScalarId": null,
                        "text": "A"
                    }
                ]
            },
            {
                "id": "alice:2",
                "actorId": "alice",
                "counter": "2",
                "epoch": "1",
                "dependencyGroupIds": ["alice:1"],
                "operations": [{
                    "type": "mapAssign",
                    "id": "alice:2:0",
                    "containerId": "page",
                    "key": "body",
                    "value": { "type": "string", "value": "plain" }
                }]
            },
            {
                "id": "alice:3",
                "actorId": "alice",
                "counter": "3",
                "epoch": "1",
                "dependencyGroupIds": ["alice:2"],
                "operations": [{
                    "type": "textInsert",
                    "id": "alice:3:0",
                    "containerId": "alice:1:0",
                    "afterScalarId": "alice:1:2/0",
                    "text": "!"
                }]
            }
        ],
        "deliveries": [["alice:1", "alice:2", "alice:3"]],
        "prefixes": [],
        "expected": {}
    });

    assert!(decode_error(&scenario).contains("not live in its author view"));
}

#[test]
fn rust_rejects_a_new_owner_contribution_inside_a_dormant_parent() {
    let scenario = serde_json::json!({
        "law": "container.composition",
        "name": "dormant parent",
        "epoch": "1",
        "containers": [{ "id": "root", "kind": "map" }],
        "groups": [
            {
                "id": "alice:1",
                "actorId": "alice",
                "counter": "1",
                "epoch": "1",
                "dependencyGroupIds": [],
                "operations": [
                    {
                        "type": "containerCreate",
                        "id": "alice:1:0",
                        "kind": "map",
                        "owner": { "operationId": "alice:1:1", "path": [] }
                    },
                    {
                        "type": "mapAssign",
                        "id": "alice:1:1",
                        "containerId": "root",
                        "key": "page",
                        "value": { "type": "container", "containerId": "alice:1:0", "kind": "map" }
                    }
                ]
            },
            {
                "id": "alice:2",
                "actorId": "alice",
                "counter": "2",
                "epoch": "1",
                "dependencyGroupIds": ["alice:1"],
                "operations": [{
                    "type": "mapAssign",
                    "id": "alice:2:0",
                    "containerId": "root",
                    "key": "page",
                    "value": { "type": "string", "value": "closed" }
                }]
            },
            {
                "id": "bob:1",
                "actorId": "bob",
                "counter": "1",
                "epoch": "1",
                "dependencyGroupIds": ["alice:2"],
                "operations": [
                    {
                        "type": "containerCreate",
                        "id": "bob:1:0",
                        "kind": "text",
                        "owner": { "operationId": "bob:1:1", "path": [] }
                    },
                    {
                        "type": "mapAssign",
                        "id": "bob:1:1",
                        "containerId": "alice:1:0",
                        "key": "title",
                        "value": { "type": "container", "containerId": "bob:1:0", "kind": "text" }
                    }
                ]
            }
        ],
        "deliveries": [["alice:1", "alice:2", "bob:1"]],
        "prefixes": [],
        "expected": {}
    });

    assert!(decode_error(&scenario).contains("not live in its author view"));
}
