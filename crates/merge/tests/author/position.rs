use crate::author;

use merge::{
    protocol::{CanonicalValue, ContainerKind},
    token::{PositionAffinity, PositionAnchor, PositionTokenValue},
    Author, GroupHeader,
};

fn author(counter: u64, observed: author::Observed) -> Author {
    Author::new(
        GroupHeader {
            lineage: [0; 32],
            actor: [0x11; 16],
            counter,
            epoch: 1,
            context_root: [0x22; 32],
            witness: merge::witness::Witness::default(),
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

fn publish(author: &mut Author, container: &merge::ContainerId, key: &str) {
    let value = author
        .container_value(container)
        .expect("created container");
    author
        .map_assign(None, key, value)
        .expect("publish created container");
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
