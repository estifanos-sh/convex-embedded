#[path = "support/author.rs"]
mod author;

use std::{fs, path::PathBuf};

use merge::{
    decode_group,
    protocol::{CanonicalValue, ContainerKind, Operation},
    token::{
        IdentityKind, IdentityTokenValue, PositionAffinity, PositionAnchor, PositionTokenValue,
    },
    Author, GroupHeader,
};
use serde_json::Value;

fn corpus() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/binding/behavior.json");
    serde_json::from_slice(&fs::read(path).expect("binding behavior corpus"))
        .expect("binding behavior json")
}

fn author(counter: u64, observed: author::Observed) -> Author {
    Author::new(
        GroupHeader {
            actor: [0x11; 16],
            counter,
            epoch: 1,
            context_root: [0x22; 32],
            context: Vec::new(),
        },
        ContainerKind::Map,
        std::sync::Arc::new(observed),
    )
    .expect("valid author")
}

fn value(label: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: label.to_owned(),
    }
}

fn raw_operation(actor: u8, counter: u64, ordinal: u8) -> [u8; 25] {
    let mut raw = [actor; 25];
    raw[16..24].copy_from_slice(&counter.to_be_bytes());
    raw[24] = ordinal;
    raw
}

fn container(raw: [u8; 25]) -> merge::ContainerId {
    IdentityTokenValue {
        kind: IdentityKind::Container,
        field_lineage_key: [0; 32],
        epoch: 0,
        raw_identity: raw,
    }
    .container_id()
    .expect("container identity")
}

fn publish(author: &mut Author, container: &merge::ContainerId, key: &str) {
    let value = author
        .container_value(container)
        .expect("created container");
    author
        .map_assign(None, key, value)
        .expect("publish created container");
}

#[test]
fn registered_fresh_ordered_containers_capture_their_first_gap_without_authoring() {
    let fixture = corpus();
    let cases = fixture["position"]["groupCapture"]["fresh"]
        .as_array()
        .expect("fresh cases");
    assert_eq!(cases.len(), 3);

    for (counter, case) in cases.iter().enumerate() {
        let kind = case["kind"].as_str().expect("kind");
        let affinity = match case["affinity"].as_str().expect("affinity") {
            "left" => PositionAffinity::Left,
            "right" => PositionAffinity::Right,
            other => panic!("unknown affinity {other}"),
        };
        let mut draft = author(counter as u64 + 1, author::Observed::default());
        let container_kind = match kind {
            "sequence" => ContainerKind::Sequence,
            "text" => ContainerKind::Text,
            "tree" => ContainerKind::Tree,
            other => panic!("unknown kind {other}"),
        };
        let container = draft.container_create(container_kind).expect("container");
        let parent = if kind == "tree" {
            Some(
                draft
                    .tree_insert(Some(&container), None, None, value("parent"))
                    .expect("parent"),
            )
        } else {
            None
        };
        let before = if parent.is_some() { 2 } else { 1 };
        let position = draft
            .position_capture(Some(&container), parent.as_ref(), 0, affinity)
            .expect("first gap");
        match kind {
            "sequence" => {
                draft
                    .sequence_insert_at(Some(&container), &position, value("first"))
                    .expect("sequence insert");
            }
            "text" => {
                draft
                    .text_insert_at(Some(&container), &position, "first")
                    .expect("text insert");
            }
            "tree" => {
                draft
                    .tree_insert_at(Some(&container), &position, value("first"))
                    .expect("tree insert");
            }
            _ => unreachable!(),
        }
        publish(&mut draft, &container, kind);
        let finished = draft.finish().expect("finished group");
        assert_eq!(finished.operation_ids.len(), before + 2, "{kind}");
    }
}

#[test]
fn repeated_capture_affinity_uses_frozen_and_earlier_ordinal_order() {
    let fixture = corpus();
    let repeated = fixture["position"]["groupCapture"]["repeated"]
        .as_array()
        .expect("repeated cases");

    for (counter, case) in repeated.iter().enumerate() {
        let source = case["source"].as_str().expect("source");
        let affinity = match case["affinity"].as_str().expect("affinity") {
            "left" => PositionAffinity::Left,
            "right" => PositionAffinity::Right,
            other => panic!("unknown affinity {other}"),
        };
        let raw_container = raw_operation(0x33, counter as u64 + 20, 0);
        let frozen_container = format!("{}:{}:0", "33".repeat(16), counter + 20);
        let mut observed = author::Observed::default();
        if source == "frozen" {
            observed
                .kinds
                .insert(frozen_container.clone(), ContainerKind::Sequence);
            observed.sequences.insert(
                frozen_container,
                vec![
                    raw_operation(0x44, counter as u64 + 20, 0),
                    raw_operation(0x44, counter as u64 + 20, 1),
                ],
            );
        }
        let mut draft = author(counter as u64 + 40, observed);
        let container = if source == "frozen" {
            container(raw_container)
        } else {
            let container = draft
                .container_create(ContainerKind::Sequence)
                .expect("container");
            let start = draft
                .position_capture(Some(&container), None, 0, PositionAffinity::Right)
                .expect("empty end");
            draft
                .sequence_insert_at(Some(&container), &start, value("A"))
                .expect("A");
            let end = draft
                .position_capture(Some(&container), None, 1, PositionAffinity::Right)
                .expect("end");
            draft
                .sequence_insert_at(Some(&container), &end, value("B"))
                .expect("B");
            container
        };
        let captured = draft
            .position_capture(Some(&container), None, 1, affinity)
            .expect("middle gap");
        draft
            .sequence_insert_at(Some(&container), &captured, value("X"))
            .expect("X");
        draft
            .sequence_insert_at(Some(&container), &captured, value("Y"))
            .expect("Y");
        if source != "frozen" {
            publish(&mut draft, &container, "items");
        }
        let finished = draft.finish().expect("finished group");
        let decoded = decode_group(finished.frame()).expect("authored frame");
        let predecessors = decoded
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::SequenceInsert {
                    after_position_id, ..
                } => Some(after_position_id.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let tail = &predecessors[predecessors.len() - 2..];
        if affinity == PositionAffinity::Left {
            assert_eq!(tail[0], tail[1]);
        } else {
            assert_ne!(tail[0], tail[1]);
            assert_eq!(
                tail[1],
                Some(
                    decoded.operations[decoded.operations.len() - 3]
                        .id()
                        .to_owned()
                )
            );
        }
    }
}

#[test]
fn group_positions_reject_wrong_group_scope_kind_parent_and_index() {
    let mut first = author(80, author::Observed::default());
    let sequence = first
        .container_create(ContainerKind::Sequence)
        .expect("sequence");
    let other = first
        .container_create(ContainerKind::Sequence)
        .expect("other");
    let text = first.container_create(ContainerKind::Text).expect("text");
    let position = first
        .position_capture(Some(&sequence), None, 0, PositionAffinity::Left)
        .expect("position");
    let encoded = position
        .encode_token([0x55; 32], 7)
        .expect("position token");
    let decoded = PositionTokenValue::decode(&encoded).expect("encoded position token");
    assert_eq!(decoded.affinity, PositionAffinity::Left);
    assert_eq!(decoded.anchor, PositionAnchor::Start);
    assert!(first
        .sequence_insert_at(Some(&other), &position, value("wrong scope"))
        .is_err());
    assert!(first
        .text_insert_at(Some(&text), &position, "wrong kind")
        .is_err());
    assert!(first
        .position_capture(Some(&sequence), None, 1, PositionAffinity::Left)
        .is_err());

    let tree = first.container_create(ContainerKind::Tree).expect("tree");
    let unknown_parent = first
        .tree_insert(Some(&tree), None, None, value("known"))
        .expect("known parent");
    let another_tree = first
        .container_create(ContainerKind::Tree)
        .expect("another tree");
    assert!(first
        .position_capture(
            Some(&another_tree),
            Some(&unknown_parent),
            0,
            PositionAffinity::Left,
        )
        .is_err());

    let mut second = author(81, author::Observed::default());
    let second_sequence = second
        .container_create(ContainerKind::Sequence)
        .expect("sequence");
    assert!(second
        .sequence_insert_at(Some(&second_sequence), &position, value("wrong group"))
        .is_err());
}

#[test]
fn text_marks_refuse_container_ownership_without_consuming_an_ordinal() {
    let mut draft = author(90, author::Observed::default());
    let text = draft
        .container_create(ContainerKind::Text)
        .expect("text container");
    let child = draft
        .container_create(ContainerKind::Map)
        .expect("child container");
    let insertion = draft
        .text_insert(Some(&text), None, "x")
        .expect("text insert");
    let child_value = draft.container_value(&child).expect("child value");
    assert!(draft
        .text_mark_assign(
            Some(&text),
            &insertion.scalars,
            "embedded",
            child_value,
            merge::protocol::TextMarkAffinity {
                start: merge::protocol::MarkBoundaryAffinity::Fixed,
                end: merge::protocol::MarkBoundaryAffinity::Fixed,
            },
        )
        .is_err());
    publish(&mut draft, &text, "text");
    publish(&mut draft, &child, "child");
    assert_eq!(draft.finish().expect("valid group").operation_ids.len(), 5);
}
