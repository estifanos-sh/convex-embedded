//! Whether a group's requirements hold on the field it lands in, as the device judges its own
//! group and the host judges a push: `protocol/merge/requirement/admission.json`, which the
//! TypeScript host replays through `FieldEngine.admit`. `REQUIREMENT_CORPUS_WRITE=1` rewrites the
//! corpus from the cases below; otherwise the file must equal what they author.

use std::{fs, path::PathBuf};

use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::{
    bytes::hex, decode_group, decode_requirements, encode_group, AuthoredOperation, Engine,
    GroupHeader, Holds, Selector,
};
use serde_json::{json, Value};

fn text(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn assign(value: &str) -> AuthoredOperation {
    AuthoredOperation::MapAssign {
        container: None,
        key: "status".to_owned(),
        value: text(value),
    }
}

fn add(value: &str) -> AuthoredOperation {
    AuthoredOperation::SetAdd {
        container: None,
        value: text(value),
    }
}

fn retract(value: &str) -> AuthoredOperation {
    AuthoredOperation::SetRetract {
        container: None,
        value: text(value),
    }
}

fn actor(index: u8) -> [u8; 16] {
    [index; 16]
}

fn operation(index: u8, counter: u64) -> [u8; 25] {
    let mut id = [0u8; 25];
    id[..16].copy_from_slice(&actor(index));
    id[16..24].copy_from_slice(&counter.to_be_bytes());
    id
}

fn require(selector: Selector, evidence: Option<[u8; 25]>) -> AuthoredOperation {
    AuthoredOperation::Require {
        container: None,
        selector,
        holds: Holds::Operation(evidence),
    }
}

struct Case {
    name: &'static str,
    kind: &'static str,
    history: Vec<(u8, u64, Vec<AuthoredOperation>)>,
    candidate: Vec<AuthoredOperation>,
    held: bool,
}

fn cases() -> Vec<Case> {
    let status = || Selector::Key("status".to_owned());
    let member = || Selector::Member(text("x"));
    let replaced = || {
        vec![
            (1, 0, vec![assign("blocked")]),
            (2, 0, vec![assign("review")]),
        ]
    };
    vec![
        Case {
            name: "a key held by its current assignment",
            kind: "doc",
            history: replaced(),
            candidate: vec![assign("done"), require(status(), Some(operation(2, 0)))],
            held: true,
        },
        Case {
            name: "a key whose assignment was replaced",
            kind: "doc",
            history: replaced(),
            candidate: vec![assign("done"), require(status(), Some(operation(1, 0)))],
            held: false,
        },
        Case {
            name: "a key required empty that is held",
            kind: "doc",
            history: replaced(),
            candidate: vec![assign("done"), require(status(), None)],
            held: false,
        },
        Case {
            name: "a key required empty that is",
            kind: "doc",
            history: vec![(1, 0, vec![assign("blocked")])],
            candidate: vec![
                AuthoredOperation::MapAssign {
                    container: None,
                    key: "owner".to_owned(),
                    value: text("ada"),
                },
                require(Selector::Key("owner".to_owned()), None),
            ],
            held: true,
        },
        Case {
            name: "a set member held by one of its adds",
            kind: "set",
            history: vec![(1, 0, vec![add("x")]), (2, 0, vec![add("x")])],
            candidate: vec![add("y"), require(member(), Some(operation(1, 0)))],
            held: true,
        },
        Case {
            name: "a set member whose add was retracted",
            kind: "set",
            history: vec![(1, 0, vec![add("x")]), (2, 0, vec![retract("x")])],
            candidate: vec![add("y"), require(member(), Some(operation(1, 0)))],
            held: false,
        },
    ]
}

fn root(kind: &str) -> ContainerKind {
    if kind == "set" {
        ContainerKind::Set
    } else {
        ContainerKind::Map
    }
}

fn authored(engine: &Engine, index: u8, counter: u64, operations: &[AuthoredOperation]) -> Vec<u8> {
    let header = GroupHeader {
        actor: actor(index),
        counter,
        epoch: 0,
        context_root: engine.context_root().expect("root"),
        context: engine.context_leaves().expect("leaves"),
    };
    encode_group(&header, operations).expect("encodes")
}

#[test]
fn the_device_judges_every_requirement_case_as_the_corpus_states() {
    let mut rows = Vec::new();
    for case in cases() {
        let mut engine = Engine::new(
            "0",
            &[Container {
                id: String::new(),
                kind: root(case.kind),
            }],
        )
        .expect("engine");
        let mut history = Vec::new();
        for (index, counter, operations) in &case.history {
            let frame = authored(&engine, *index, *counter, operations);
            engine
                .deliver(&decode_group(&frame).expect("decodes"))
                .expect("delivers");
            history.push(hex(&frame));
        }
        let candidate = authored(&engine, 9, 0, &case.candidate);
        let verdict = engine.require(&decode_requirements(&candidate).expect("decodes"));
        assert_eq!(verdict.is_ok(), case.held, "{}", case.name);
        rows.push(json!({
            "name": case.name,
            "kind": case.kind,
            "history": history,
            "candidate": hex(&candidate),
            "expected": if case.held { "placed" } else { "requirementNotHeld" },
        }));
    }
    let corpus = serde_json::to_string_pretty(&json!({
        "description": "Requirements judged on the field a group lands in: each history frame is held, then the candidate is judged. `placed` when every requirement holds, else `requirementNotHeld`.",
        "cases": rows,
    }))
    .expect("json")
        + "\n";
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/requirement/admission.json");
    if std::env::var_os("REQUIREMENT_CORPUS_WRITE").is_some() {
        fs::write(&path, &corpus).expect("writes");
    }
    let held: Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("corpus")).expect("json");
    let authored: Value = serde_json::from_str(&corpus).expect("json");
    assert_eq!(
        held, authored,
        "the corpus differs from what its cases author"
    );
}
