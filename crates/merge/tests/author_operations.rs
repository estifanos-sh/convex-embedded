#[path = "support/author.rs"]
mod author;

use std::{collections::BTreeSet, fs, path::PathBuf};

use merge::{
    decode_group,
    protocol::{CanonicalValue, ContainerKind, MarkBoundaryAffinity, TextMarkAffinity},
    token::PositionAffinity,
    Author, GroupHeader,
};
use serde_json::Value;

fn operation_vectors() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/production-codec/operation.json");
    serde_json::from_slice(&fs::read(path).expect("operation vectors"))
        .expect("operation vector json")
}

fn author() -> Author {
    Author::new(
        GroupHeader {
            actor: [0x31; 16],
            counter: 9,
            epoch: 4,
            context_root: [0x41; 32],
            context: Vec::new(),
        },
        ContainerKind::Map,
        std::sync::Arc::new(author::Observed::default()),
    )
    .expect("group author")
}

fn string(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn publish(author: &mut Author, container: &merge::ContainerId, key: &str) {
    let value = author.container_value(container).expect("container value");
    author.map_assign(None, key, value).expect("publication");
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "the exhaustive operation table keeps native authoring coverage in one audit"
)]
fn group_author_covers_every_registered_native_operation_without_symbolic_ids() {
    let fixture = operation_vectors();
    let fixture_types = fixture["cases"]
        .as_array()
        .expect("operation cases")
        .iter()
        .filter(|case| case["expected"]["status"] == "valid")
        .filter_map(|case| case["expected"]["type"].as_str())
        .collect::<BTreeSet<_>>();
    for operation in [
        "registerAssign",
        "countAdd",
        "setAdd",
        "setRetract",
        "mapRetract",
        "sequenceInsert",
        "sequenceMove",
        "sequenceRetract",
        "treeMove",
        "treeRetract",
        "textRetract",
        "textMarkRetract",
    ] {
        assert!(
            fixture_types.contains(operation),
            "missing {operation} vector"
        );
    }

    let mut author = author();
    let register = author
        .container_create(ContainerKind::Register)
        .expect("register");
    let count = author
        .container_create(ContainerKind::Count)
        .expect("count");
    let set = author.container_create(ContainerKind::Set).expect("set");
    let sequence = author
        .container_create(ContainerKind::Sequence)
        .expect("sequence");
    let tree = author.container_create(ContainerKind::Tree).expect("tree");
    let text = author.container_create(ContainerKind::Text).expect("text");
    for (container, key) in [
        (&register, "register"),
        (&count, "count"),
        (&set, "set"),
        (&sequence, "sequence"),
        (&tree, "tree"),
        (&text, "text"),
    ] {
        publish(&mut author, container, key);
    }

    author
        .register_assign(Some(&register), CanonicalValue::Null)
        .expect("register assign");
    author.count_add(Some(&count), "1").expect("count add");
    author
        .set_add(Some(&set), string("member"))
        .expect("set add");
    author
        .set_retract(Some(&set), string("member"))
        .expect("set retract");
    author.map_retract(None, "obsolete").expect("map retract");

    let start = author
        .position_capture(Some(&sequence), None, 0, PositionAffinity::Left)
        .expect("sequence start");
    author
        .sequence_insert_at(Some(&sequence), &start, string("first"))
        .expect("first element");
    let end = author
        .position_capture(Some(&sequence), None, 1, PositionAffinity::Right)
        .expect("sequence end");
    let second = author
        .sequence_insert_at(Some(&sequence), &end, string("second"))
        .expect("second element");
    author
        .sequence_move_at(Some(&sequence), &second, &start)
        .expect("sequence move");
    author
        .sequence_retract(Some(&sequence), &second)
        .expect("sequence retract");

    let tree_start = author
        .position_capture(Some(&tree), None, 0, PositionAffinity::Left)
        .expect("tree start");
    author
        .tree_insert_at(Some(&tree), &tree_start, string("first node"))
        .expect("first node");
    let tree_end = author
        .position_capture(Some(&tree), None, 1, PositionAffinity::Right)
        .expect("tree end");
    let second_node = author
        .tree_insert_at(Some(&tree), &tree_end, string("second node"))
        .expect("second node");
    author
        .tree_move_at(Some(&tree), &second_node, &tree_start)
        .expect("tree move");
    author
        .tree_retract(Some(&tree), &second_node)
        .expect("tree retract");

    let text_start = author
        .position_capture(Some(&text), None, 0, PositionAffinity::Left)
        .expect("text start");
    let insertion = author
        .text_insert_at(Some(&text), &text_start, "abc")
        .expect("text insert");
    let affinity = TextMarkAffinity {
        start: MarkBoundaryAffinity::Fixed,
        end: MarkBoundaryAffinity::Expand,
    };
    author
        .text_mark_assign(
            Some(&text),
            &insertion.scalars[..2],
            "bold",
            CanonicalValue::Boolean { value: true },
            affinity,
        )
        .expect("mark assign");
    author
        .text_mark_retract(Some(&text), &insertion.scalars[..2], "bold", affinity)
        .expect("mark retract");
    author
        .text_retract(Some(&text), &insertion.scalars[1..])
        .expect("text retract");

    let group = author.finish().expect("finished group");
    let decoded = decode_group(group.frame()).expect("canonical authored group");
    let authored_types = decoded
        .operations
        .iter()
        .map(|operation| {
            serde_json::to_value(operation).expect("operation json")["type"]
                .as_str()
                .expect("operation type")
                .to_owned()
        })
        .collect::<BTreeSet<_>>();
    for operation in fixture_types {
        if operation != "groupVisibilityAssign" {
            assert!(
                authored_types.contains(operation),
                "missing authored {operation}"
            );
        }
    }
}

/// A retraction may span a scalar already retracted, and the shipped decoder reads back exactly
/// the scalars named from the runs it travels as; a selection wider than one insert may write is
/// refused before it is looked up.
#[test]
fn a_scalar_selection_travels_as_runs_and_is_bounded() {
    let mut author = author();
    let text = author
        .container_create(ContainerKind::Text)
        .expect("text container");
    publish(&mut author, &text, "body");
    let start = author
        .position_capture(Some(&text), None, 0, PositionAffinity::Left)
        .expect("text start");
    let insertion = author
        .text_insert_at(Some(&text), &start, "abcdef")
        .expect("text insert");
    author
        .text_retract(Some(&text), &insertion.scalars[3..4])
        .expect("retract the middle");
    let selected: Vec<_> = insertion
        .scalars
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != 3)
        .map(|(_, scalar)| *scalar)
        .collect();
    author
        .text_retract(Some(&text), &selected)
        .expect("retract across the gap");
    let too_many: Vec<_> = std::iter::repeat_n(insertion.scalars[0], 32_769).collect();
    assert_eq!(
        author.text_retract(Some(&text), &too_many),
        Err(merge::EncodeError::TooManyScalars)
    );

    let group = author.finish().expect("finished group");
    let decoded = decode_group(group.frame()).expect("canonical authored group");
    let retracts: Vec<_> = decoded
        .operations
        .iter()
        .filter_map(|operation| match operation {
            merge::protocol::Operation::TextRetract { scalar_ids, .. } => Some(scalar_ids),
            _ => None,
        })
        .collect();
    let insert = serde_json::to_value(&decoded.operations[decoded.operations.len() - 3])
        .expect("operation json")["id"]
        .as_str()
        .expect("insert id")
        .to_owned();
    let named = |offsets: &[u16]| {
        offsets
            .iter()
            .map(|offset| format!("{insert}/{offset}"))
            .collect::<Vec<_>>()
    };
    assert_eq!(retracts, [&named(&[3]), &named(&[0, 1, 2, 4, 5])]);
}
