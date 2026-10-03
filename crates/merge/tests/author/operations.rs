use crate::author;

use merge::{
    decode_group,
    protocol::{CanonicalValue, ContainerKind},
    token::PositionAffinity,
    Author, GroupHeader,
};

fn author() -> Author {
    Author::new(
        GroupHeader {
            lineage: [0; 32],
            actor: [0x31; 16],
            counter: 9,
            epoch: 4,
            context_root: [0x41; 32],
            witness: merge::witness::Witness::default(),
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
        lineage: [0; 32],
        actor,
        counter,
        epoch: 4,
        context_root: [0x41; 32],
        witness: merge::witness::Witness::default(),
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
