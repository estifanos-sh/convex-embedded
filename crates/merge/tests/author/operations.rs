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
    let too_many: Vec<_> = std::iter::repeat_n(insertion.scalars[0], 65_537).collect();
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

fn tree_author() -> (Author, merge::ContainerId) {
    let mut author = author();
    let tree = author.container_create(ContainerKind::Tree).expect("tree");
    publish(&mut author, &tree, "tree");
    (author, tree)
}

fn foreign_node() -> merge::NodeId {
    let (mut author, tree) = tree_author();
    crate::author::node(&mut author, Some(&tree), None, None, string("elsewhere"))
        .expect("node in another group")
}

/// Dangling law: a node the field does not hold names nothing, so authoring under it is refused.
#[test]
fn a_tree_insert_under_a_node_the_field_does_not_hold_is_refused() {
    let (mut author, tree) = tree_author();
    let parent = foreign_node();
    assert_eq!(
        crate::author::node(
            &mut author,
            Some(&tree),
            Some(&parent),
            None,
            string("child")
        ),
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
    let at_bound: Vec<_> = std::iter::repeat_n(scalars[0], 65_536).collect();
    assert_eq!(
        author.text_retract(Some(&text), &at_bound),
        Err(merge::EncodeError::InvalidReference)
    );
}

/// One insertion may write every offset a scalar identity can spell, 0 through 65,535: the
/// author's order holds it and still anchors before, inside and after it, and the whole
/// insertion retracts as one selection.
#[test]
fn an_insertion_of_every_offset_anchors_and_retracts_whole() {
    let mut author = author();
    let text = author.container_create(ContainerKind::Text).expect("text");
    publish(&mut author, &text, "body");
    let start = author
        .position_capture(Some(&text), None, 0, PositionAffinity::Left)
        .expect("text start");
    let full = author
        .text_insert_at(Some(&text), &start, "a".repeat(65_536))
        .expect("an insertion of every offset")
        .scalars;
    assert_eq!(full.len(), 65_536);
    assert_eq!(full[65_535].scalar_offset, 65_535);
    let middle = author
        .position_capture(Some(&text), None, 32_768, PositionAffinity::Left)
        .expect("a position inside the insertion");
    for (index, text_inserted) in [(65_536, "z"), (0, "s")] {
        let at = author
            .position_capture(Some(&text), None, index, PositionAffinity::Left)
            .expect("a position beside the insertion");
        author
            .text_insert_at(Some(&text), &at, text_inserted)
            .expect("an insertion beside it");
    }
    author
        .text_retract(Some(&text), &full)
        .expect("the whole insertion as one selection");
    author
        .text_insert_at(Some(&text), &middle, "m")
        .expect("an insertion inside it, anchored on a retracted scalar");
    let group = author.finish().expect("finished group");
    let decoded = decode_group(group.frame()).expect("canonical authored group");
    let retracted: usize = decoded
        .operations
        .iter()
        .filter_map(|operation| match operation {
            merge::protocol::Operation::TextRetract { scalar_ids, .. } => Some(scalar_ids.len()),
            _ => None,
        })
        .sum();
    assert_eq!(retracted, 65_536);
}
