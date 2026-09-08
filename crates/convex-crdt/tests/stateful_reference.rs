use std::{fs, path::PathBuf};

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, Group, Operation, RejectionCode, SettlementKind,
    TransitionScenario, TransitionStep,
};
use serde::Deserialize;

#[path = "../src/codec_reference.rs"]
mod codec_reference;
#[path = "../src/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;
#[path = "../src/stateful_reference.rs"]
mod stateful_reference;

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/crdt/v1")
}

fn transition() -> TransitionScenario {
    let path = corpus().join("transitions/delivery.json");
    let bytes =
        fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    TransitionScenario::decode_json(&bytes)
        .unwrap_or_else(|error| panic!("invalid transition {}: {error}", path.display()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InvalidBytes {
    input_hex: String,
}

fn decode_hex(value: &str) -> Vec<u8> {
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("hex is ASCII");
            u8::from_str_radix(text, 16).expect("hex contains bytes")
        })
        .collect()
}

#[test]
fn rust_subject_executes_every_shared_stateful_transition_step_from_bytes() {
    let transition = transition();
    let attempts: std::collections::HashMap<_, _> = transition
        .attempts
        .iter()
        .map(|attempt| {
            let bytes = codec_reference::encode_group(&attempt.group)
                .unwrap_or_else(|error| panic!("cannot encode {}: {error:?}", attempt.id));
            (attempt.id.clone(), bytes)
        })
        .collect();
    let steps = transition.steps.clone();
    let mut subject = stateful_reference::StatefulSubject::new(transition);

    for step in steps {
        match step {
            TransitionStep::Deliver { attempt, expected } => {
                let actual = subject
                    .deliver(&attempts[&attempt])
                    .unwrap_or_else(|error| panic!("cannot decode {attempt}: {error:?}"));
                assert_eq!(actual, expected, "delivery disagrees for {attempt}");
            }
            TransitionStep::Observe { expected } => {
                assert_eq!(subject.observe(), expected, "observation disagrees");
            }
            TransitionStep::Reopen => subject = subject.reopen(),
        }
    }
}

#[test]
fn malformed_later_operation_does_not_create_a_durable_settlement() {
    let transition = transition();
    let parent_node_id = transition
        .attempts
        .iter()
        .find(|attempt| attempt.id == "parent")
        .expect("shared transition has a parent attempt");
    let parent_bytes =
        codec_reference::encode_group(&parent_node_id.group).expect("parent is canonical");
    let mut subject = stateful_reference::StatefulSubject::new(transition);
    subject.deliver(&parent_bytes).expect("parent decodes");
    let before = subject.observe();

    let path = corpus().join("invalid/group-bytes/truncated.json");
    let vector: InvalidBytes = serde_json::from_slice(
        &fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display())),
    )
    .unwrap_or_else(|error| panic!("invalid vector {}: {error}", path.display()));
    let malformed = decode_hex(&vector.input_hex);

    assert_eq!(
        subject
            .deliver(&malformed)
            .expect_err("truncated operation must fail")
            .code(),
        "truncated"
    );

    let reopened = subject.reopen();
    assert_eq!(reopened.observe(), before);
}

fn limit_scenario(container_id: Container) -> TransitionScenario {
    TransitionScenario {
        format: "convex-crdt-transition/v1".to_owned(),
        laws: vec!["limits.atomic-rejection".to_owned()],
        name: "Rust resource delivery".to_owned(),
        epoch: "1".to_owned(),
        containers: vec![container_id],
        attempts: Vec::new(),
        steps: Vec::new(),
    }
}

fn count_group(actor_id: &str, dependency_group_ids: Vec<String>) -> Group {
    Group {
        id: format!("{actor_id}:1"),
        actor_id: actor_id.to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids,
        context_root: None,
        operations: vec![Operation::CountAdd {
            id: format!("{actor_id}:1:0"),
            container_id: "count".to_owned(),
            delta: "1".to_owned(),
        }],
    }
}

fn tree_group(counter: &str, length: usize, parent_node_id: Option<&str>) -> Group {
    Group {
        id: format!("tree:{counter}"),
        actor_id: "tree".to_owned(),
        counter: counter.to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: if counter == "1" {
            Vec::new()
        } else {
            vec![format!(
                "tree:{}",
                counter.parse::<u64>().expect("test counter") - 1
            )]
        },
        context_root: None,
        operations: (0..length)
            .map(|ordinal| {
                let id = format!("tree:{counter}:{ordinal}");
                Operation::TreeInsert {
                    id: id.clone(),
                    container_id: "tree".to_owned(),
                    node_id: id,
                    parent_node_id: if ordinal == 0 {
                        parent_node_id.map(str::to_owned)
                    } else {
                        Some(format!("tree:{counter}:{}", ordinal - 1))
                    },
                    after_position_id: None,
                    value: CanonicalValue::Null,
                }
            })
            .collect(),
    }
}

fn depth(nodes: &serde_json::Value) -> usize {
    nodes
        .as_array()
        .and_then(|items| items.first())
        .map_or(0, |node_id| 1 + depth(&node_id["children"]))
}

#[test]
fn pending_limit_rejection_is_durable_and_exact_boundary_still_activates() {
    let scenario = limit_scenario(Container {
        id: "count".to_owned(),
        kind: ContainerKind::Count,
    });
    let mut subject = stateful_reference::StatefulSubject::new(scenario);
    let maximum = limits_reference::Limits::load()
        .expect("shared limits")
        .number("pendingGroupsPerField")
        .expect("pending limit");
    for index in 0..maximum {
        let pending = count_group(&format!("p{index}"), vec!["root:1".to_owned()]);
        let bytes = codec_reference::encode_group(&pending).expect("pending encodes");
        assert_eq!(
            subject.deliver(&bytes),
            Ok(crate::protocol::DeliveryOutcome::Pending)
        );
    }
    let over = count_group("over", vec!["root:1".to_owned()]);
    let over_bytes = codec_reference::encode_group(&over).expect("over attempt encodes");
    assert_eq!(
        subject.deliver(&over_bytes),
        Ok(crate::protocol::DeliveryOutcome::Rejected {
            code: RejectionCode::LimitExceeded
        })
    );
    let mut reopened = subject.reopen();
    assert_eq!(
        reopened.deliver(&over_bytes),
        Ok(crate::protocol::DeliveryOutcome::Duplicate {
            settlement: SettlementKind::Rejected,
            code: Some(RejectionCode::LimitExceeded),
        })
    );
    let root = count_group("root", Vec::new());
    let root_bytes = codec_reference::encode_group(&root).expect("root encodes");
    let outcome = reopened.deliver(&root_bytes).expect("root decodes");
    let crate::protocol::DeliveryOutcome::Applied { activated } = outcome else {
        panic!("root must apply");
    };
    assert_eq!(activated.len(), maximum);
    assert!(!activated.iter().any(|id| id == "over:1"));
    assert_eq!(
        reopened.observe()["count"]["value"],
        serde_json::Value::String((maximum + 1).to_string())
    );
}

#[test]
fn tree_cycle_meter_rejects_4186_without_publishing_after_accepting_4095() {
    let scenario = limit_scenario(Container {
        id: "tree".to_owned(),
        kind: ContainerKind::Tree,
    });
    let mut subject = stateful_reference::StatefulSubject::new(scenario);
    let exact = tree_group("1", 90, None);
    let exact_bytes = codec_reference::encode_group(&exact).expect("exact tree encodes");
    assert_eq!(
        subject.deliver(&exact_bytes),
        Ok(crate::protocol::DeliveryOutcome::Applied {
            activated: Vec::new()
        })
    );
    assert_eq!(depth(&subject.observe()["tree"]["roots"]), 90);

    let over = tree_group("2", 1, Some("tree:1:89"));
    let over_bytes = codec_reference::encode_group(&over).expect("over tree encodes");
    assert_eq!(
        subject.deliver(&over_bytes),
        Ok(crate::protocol::DeliveryOutcome::Rejected {
            code: RejectionCode::LimitExceeded
        })
    );
    assert_eq!(
        subject.deliver(&over_bytes),
        Ok(crate::protocol::DeliveryOutcome::Duplicate {
            settlement: SettlementKind::Rejected,
            code: Some(RejectionCode::LimitExceeded),
        })
    );
    assert_eq!(depth(&subject.observe()["tree"]["roots"]), 90);
}
