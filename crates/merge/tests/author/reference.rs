//! Law: an author names only what its field holds. A position anchors on a placement or scalar
//! of its own container, a move keeps a node out of its own subtree, and a published container is
//! created in this group, published once, under its own kind, and never inside itself.

use std::sync::Arc;

use merge::decode_group;
use merge::protocol::{Address, CanonicalValue, ContainerKind, Operation};
use merge::token::{PositionAffinity, PositionKind};
use merge::{Author, ContainerId, NodeId, OperationId, PositionId};
use merge::{AuthorSequence, AuthorSource, AuthorText, AuthorTree};
use merge::{EncodeError, GroupHeader};

struct Empty;

impl AuthorSource for Empty {
    fn container_kind(&self, _: OperationId) -> Option<ContainerKind> {
        None
    }

    fn scalars(&self, _: Address) -> Option<AuthorText> {
        None
    }

    fn sequence(&self, _: Address) -> Option<AuthorSequence> {
        None
    }

    fn tree(&self, _: Address) -> Option<AuthorTree> {
        None
    }
}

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
        Arc::new(Empty),
    )
    .expect("group author")
}

fn string(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn published(author: &mut Author, kind: ContainerKind, key: &str) -> ContainerId {
    let container = author.container_create(kind).expect("container");
    let value = author.container_value(&container).expect("value");
    author.map_assign(None, key, value).expect("publication");
    container
}

fn placement(node: &NodeId) -> PositionId {
    PositionId::from_operation(*node.operation())
}

struct Tree {
    author: Author,
    container: ContainerId,
    first: NodeId,
    second: NodeId,
}

fn tree() -> Tree {
    let mut author = author();
    let tree = published(&mut author, ContainerKind::Tree, "tree");
    let first =
        crate::author::node(&mut author, Some(&tree), None, None, string("first")).expect("first");
    let second = crate::author::node(
        &mut author,
        Some(&tree),
        None,
        Some(&first),
        string("second"),
    )
    .expect("second");
    Tree {
        author,
        container: tree,
        first,
        second,
    }
}

#[test]
fn a_node_moves_after_a_sibling() {
    let Tree {
        mut author,
        container: tree,
        first,
        second,
    } = tree();
    let after_second = author
        .position_relative_id(
            Some(&tree),
            None,
            PositionKind::Tree,
            &placement(&second),
            PositionAffinity::Left,
        )
        .expect("position after the second node");
    assert!(author
        .tree_move_at(Some(&tree), &first, &after_second)
        .is_ok());
}

#[test]
fn a_node_may_not_move_under_itself() {
    let Tree {
        mut author,
        container: tree,
        first,
        ..
    } = tree();
    let under_itself = author
        .position_end(Some(&tree), Some(&first), PositionKind::Tree)
        .expect("position under the node");
    assert_eq!(
        author.tree_move_at(Some(&tree), &first, &under_itself),
        Err(EncodeError::TreeCycle)
    );
}

#[test]
fn a_node_may_not_move_under_a_descendant_its_author_placed() {
    let Tree {
        mut author,
        container: tree,
        first,
        second,
    } = tree();
    let child = crate::author::node(
        &mut author,
        Some(&tree),
        Some(&first),
        None,
        string("child"),
    )
    .expect("child");
    let grandchild = crate::author::node(
        &mut author,
        Some(&tree),
        Some(&child),
        None,
        string("grandchild"),
    )
    .expect("grandchild");
    for parent in [&child, &grandchild] {
        let under = author
            .position_end(Some(&tree), Some(parent), PositionKind::Tree)
            .expect("position under a descendant");
        assert_eq!(
            author.tree_move_at(Some(&tree), &first, &under),
            Err(EncodeError::TreeCycle)
        );
    }
    let under_second = author
        .position_end(Some(&tree), Some(&second), PositionKind::Tree)
        .expect("position under the sibling");
    author
        .tree_move_at(Some(&tree), &child, &under_second)
        .expect("a subtree moves out from under its parent");
    let under_grandchild = author
        .position_end(Some(&tree), Some(&grandchild), PositionKind::Tree)
        .expect("position under the moved subtree");
    author
        .tree_move_at(Some(&tree), &first, &under_grandchild)
        .expect("once the subtree left, its old parent may move under it");
    let under_first = author
        .position_end(Some(&tree), Some(&first), PositionKind::Tree)
        .expect("position under the node now below the subtree");
    assert_eq!(
        author.tree_move_at(Some(&tree), &second, &under_first),
        Err(EncodeError::TreeCycle)
    );
}

/// A later group of the same author sees the subtree its earlier group placed, and refuses a move
/// into it; the step authors nothing.
#[cfg(feature = "testkit")]
#[test]
fn a_later_group_may_not_move_a_node_under_a_descendant_it_saw() {
    use merge::testkit::{Edit, History, Step};
    let frames = History::new(ContainerKind::Tree).author(&[
        Step(0, 0, vec![Edit(0, 0, 0, 0, 0), Edit(0, 0, 1, 0, 0)]),
        Step(0, 0, vec![Edit(0, 1, 2, 0, 0)]),
    ]);
    assert!(frames[0].is_some());
    assert!(
        frames[1].is_none(),
        "a move under its own descendant authored a group"
    );
}

#[test]
fn a_tree_position_under_a_held_node_anchors_on_its_children() {
    let Tree {
        mut author,
        container: tree,
        first,
        ..
    } = tree();
    let child = crate::author::node(
        &mut author,
        Some(&tree),
        Some(&first),
        None,
        string("child"),
    )
    .expect("child");
    assert!(author
        .position_relative_id(
            Some(&tree),
            Some(&first),
            PositionKind::Tree,
            &placement(&child),
            PositionAffinity::Right,
        )
        .is_ok());
}

#[test]
fn a_sequence_position_has_no_parent() {
    let mut author = author();
    let sequence = published(&mut author, ContainerKind::Sequence, "sequence");
    let start = author
        .position_capture(Some(&sequence), None, 0, PositionAffinity::Left)
        .expect("start");
    let element = author
        .sequence_insert_at(Some(&sequence), &start, string("element"))
        .expect("element");
    let Tree {
        author: _, first, ..
    } = tree();
    assert_eq!(
        author.position_relative_id(
            Some(&sequence),
            Some(&first),
            PositionKind::Sequence,
            &PositionId::from_operation(*element.operation()),
            PositionAffinity::Right,
        ),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_sequence_position_anchors_on_a_held_placement() {
    let mut author = author();
    let sequence = published(&mut author, ContainerKind::Sequence, "sequence");
    let start = author
        .position_capture(Some(&sequence), None, 0, PositionAffinity::Left)
        .expect("start");
    let element = author
        .sequence_insert_at(Some(&sequence), &start, string("element"))
        .expect("element");
    let after = author
        .position_relative_id(
            Some(&sequence),
            None,
            PositionKind::Sequence,
            &PositionId::from_operation(*element.operation()),
            PositionAffinity::Left,
        )
        .expect("position after the element");
    assert!(author
        .sequence_insert_at(Some(&sequence), &after, string("next"))
        .is_ok());
}

#[test]
fn a_sequence_end_position_needs_no_tree() {
    let mut author = author();
    let sequence = published(&mut author, ContainerKind::Sequence, "sequence");
    assert!(author
        .position_end(Some(&sequence), None, PositionKind::Sequence)
        .is_ok());
}

#[test]
fn text_is_inserted_after_a_held_scalar() {
    let mut author = author();
    let text = published(&mut author, ContainerKind::Text, "text");
    let start = author
        .position_capture(Some(&text), None, 0, PositionAffinity::Left)
        .expect("start");
    let written = author
        .text_insert_at(Some(&text), &start, "ab")
        .expect("text");
    let after = author
        .position_relative_scalar(Some(&text), &written.scalars[1], PositionAffinity::Left)
        .expect("position after the last scalar");
    assert!(author.text_insert_at(Some(&text), &after, "c").is_ok());
}

#[test]
fn a_text_position_on_a_scalar_the_container_does_not_hold_is_refused() {
    let mut other = author();
    let elsewhere = published(&mut other, ContainerKind::Text, "text");
    published(&mut other, ContainerKind::Text, "shift");
    let start = other
        .position_capture(Some(&elsewhere), None, 0, PositionAffinity::Left)
        .expect("start");
    let foreign = other
        .text_insert_at(Some(&elsewhere), &start, "z")
        .expect("text")
        .scalars[0];
    let mut author = author();
    let text = published(&mut author, ContainerKind::Text, "text");
    assert_eq!(
        author.position_relative_scalar(Some(&text), &foreign, PositionAffinity::Right),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_created_container_travels_as_its_kind() {
    let mut author = author();
    let kinds = [
        ContainerKind::Tree,
        ContainerKind::Cell,
        ContainerKind::Count,
    ];
    for (at, kind) in kinds.into_iter().enumerate() {
        published(&mut author, kind, &format!("container{at}"));
    }
    let group = author.finish().expect("group");
    let created: Vec<_> = decode_group(group.frame())
        .expect("decodes")
        .operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::ContainerCreate { kind, .. } => Some(*kind),
            _ => None,
        })
        .collect();
    assert_eq!(created, kinds);
}

#[test]
fn a_container_published_under_another_kind_is_refused() {
    let mut author = author();
    let cell = author.container_create(ContainerKind::Cell).expect("cell");
    let CanonicalValue::Container { container_id, .. } =
        author.container_value(&cell).expect("value")
    else {
        panic!("a container value");
    };
    assert_eq!(
        author.map_assign(
            None,
            "cell",
            CanonicalValue::Container {
                container_id,
                kind: ContainerKind::Map,
            },
        ),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_container_published_inside_itself_is_refused() {
    let mut author = author();
    let outer = author.container_create(ContainerKind::Map).expect("outer");
    let inner = author.container_create(ContainerKind::Map).expect("inner");
    let inner_value = author.container_value(&inner).expect("inner value");
    let outer_value = author.container_value(&outer).expect("outer value");
    author
        .map_assign(Some(&outer), "inner", inner_value)
        .expect("inner under outer");
    author
        .map_assign(Some(&inner), "outer", outer_value)
        .expect("outer under inner");
    assert_eq!(author.finish().err(), Some(EncodeError::OwnershipCycle));
}
