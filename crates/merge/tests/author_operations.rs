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
        "cellAssign",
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
    let cell = author.container_create(ContainerKind::Cell).expect("cell");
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
        (&cell, "cell"),
        (&count, "count"),
        (&set, "set"),
        (&sequence, "sequence"),
        (&tree, "tree"),
        (&text, "text"),
    ] {
        publish(&mut author, container, key);
    }

    author
        .cell_assign(Some(&cell), CanonicalValue::Null)
        .expect("cell assign");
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

fn header(actor: [u8; 16], counter: u64) -> GroupHeader {
    GroupHeader {
        actor,
        counter,
        epoch: 4,
        context_root: [0x41; 32],
        context: Vec::new(),
    }
}

fn tree_author() -> (Author, merge::ContainerId) {
    let mut author = author();
    let tree = author.container_create(ContainerKind::Tree).expect("tree");
    publish(&mut author, &tree, "tree");
    (author, tree)
}

fn foreign_node() -> merge::NodeId {
    let (mut author, tree) = tree_author();
    author
        .tree_insert(Some(&tree), None, None, string("elsewhere"))
        .expect("node in another group")
}

/// Dangling law: a node the field does not hold names nothing, so authoring under it is refused.
#[test]
fn a_tree_insert_under_a_node_the_field_does_not_hold_is_refused() {
    let (mut author, tree) = tree_author();
    let parent = foreign_node();
    assert_eq!(
        author.tree_insert(Some(&tree), Some(&parent), None, string("child")),
        Err(merge::EncodeError::InvalidReference)
    );
}

#[test]
fn a_tree_position_under_a_node_the_field_does_not_hold_is_refused() {
    let (mut author, tree) = tree_author();
    let parent = foreign_node();
    assert_eq!(
        author.position_end(Some(&tree), Some(&parent), merge::token::PositionKind::Tree),
        Err(merge::EncodeError::InvalidReference)
    );
}

fn text_author() -> (Author, merge::ContainerId, Vec<merge::ScalarId>) {
    let mut author = author();
    let text = author.container_create(ContainerKind::Text).expect("text");
    publish(&mut author, &text, "body");
    let start = author
        .position_capture(Some(&text), None, 0, PositionAffinity::Left)
        .expect("text start");
    let scalars = author
        .text_insert_at(Some(&text), &start, "abcdef")
        .expect("text insert")
        .scalars;
    (author, text, scalars)
}

/// A scalar selection is a nonempty run in order: naming nothing, naming scalars backwards, or
/// skipping a visible scalar names no run.
#[test]
fn an_empty_scalar_selection_is_refused() {
    let (mut author, text, _) = text_author();
    assert_eq!(
        author.text_retract(Some(&text), &[]),
        Err(merge::EncodeError::InvalidReference)
    );
}

#[test]
fn a_scalar_selection_out_of_order_is_refused() {
    let (mut author, text, scalars) = text_author();
    assert_eq!(
        author.text_retract(Some(&text), &[scalars[1], scalars[0]]),
        Err(merge::EncodeError::InvalidReference)
    );
}

#[test]
fn a_scalar_selection_that_skips_a_visible_scalar_is_refused() {
    let (mut author, text, scalars) = text_author();
    assert_eq!(
        author.text_retract(Some(&text), &[scalars[0], scalars[2]]),
        Err(merge::EncodeError::InvalidReference)
    );
}

/// The bound is one insert's width: a selection of exactly that many is looked up, not refused
/// for its size.
#[test]
fn a_scalar_selection_at_the_bound_is_looked_up() {
    let (mut author, text, scalars) = text_author();
    let at_bound: Vec<_> = std::iter::repeat_n(scalars[0], 32_768).collect();
    assert_eq!(
        author.text_retract(Some(&text), &at_bound),
        Err(merge::EncodeError::InvalidReference)
    );
}

fn earlier_group(actor: [u8; 16], counter: u64) -> merge::GroupId {
    let mut author = Author::new(
        header(actor, counter),
        ContainerKind::Map,
        std::sync::Arc::new(author::Observed::default()),
    )
    .expect("group author");
    author
        .map_assign(None, "key", string("value"))
        .expect("assign");
    author.finish().expect("earlier group").group_id
}

/// A visibility group shows or hides only an earlier group of its own actor.
#[test]
fn a_visibility_group_may_target_an_earlier_group_of_its_actor() {
    let target = earlier_group([0x31; 16], 8);
    assert!(merge::AuthoredGroup::visibility(&header([0x31; 16], 9), &target, false).is_ok());
}

#[test]
fn a_visibility_group_may_not_target_its_own_counter() {
    let target = earlier_group([0x31; 16], 9);
    assert!(merge::AuthoredGroup::visibility(&header([0x31; 16], 9), &target, false).is_err());
}

#[test]
fn a_visibility_group_may_not_target_another_actors_group() {
    let target = earlier_group([0x32; 16], 8);
    assert!(merge::AuthoredGroup::visibility(&header([0x31; 16], 9), &target, false).is_err());
}

/// `cell_require` makes the group conditional on the cell's current contribution: the frame
/// carries that requirement for admission to judge.
#[test]
fn a_cell_requirement_travels_with_the_group() {
    let mut author = author();
    let cell = author.container_create(ContainerKind::Cell).expect("cell");
    publish(&mut author, &cell, "cell");
    author.cell_require(Some(&cell), None).expect("requirement");
    let group = author.finish().expect("finished group");
    let requirements = merge::decode_requirements(group.frame()).expect("requirements");
    assert_eq!(
        requirements
            .iter()
            .map(|requirement| (&requirement.slot, &requirement.operation))
            .collect::<Vec<_>>(),
        [(&merge::Slot::Cell, &None)]
    );
}
