//! Law: a requirement makes its group conditional on what the author saw of one slot, so it
//! travels in the group's frame, and a requirement naming what its container does not hold is
//! refused at authoring rather than left for admission to misjudge.

use std::sync::Arc;

use merge::protocol::{CanonicalValue, ContainerKind};
use merge::token::{PositionAffinity, PositionAnchor};
use merge::{decode_requirements, Slot};
use merge::{Author, ContainerId, PositionId};
use merge::{AuthorSequence, AuthorSource, AuthorText, AuthorTree};
use merge::{Boundary, EncodeError, GroupHeader};

struct Empty;

impl AuthorSource for Empty {
    fn container_kind(&self, _: &str) -> Option<ContainerKind> {
        None
    }

    fn scalars(&self, _: &str) -> Option<AuthorText> {
        None
    }

    fn sequence(&self, _: &str) -> Option<AuthorSequence> {
        None
    }

    fn tree(&self, _: &str) -> Option<AuthorTree> {
        None
    }
}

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
        Arc::new(Empty),
    )
    .expect("group author")
}

fn string(value: &str) -> CanonicalValue {
    CanonicalValue::String {
        value: value.to_owned(),
    }
}

fn published(author: &mut Author, kind: ContainerKind) -> ContainerId {
    let container = author.container_create(kind).expect("container");
    let value = author.container_value(&container).expect("value");
    author.map_assign(None, "held", value).expect("publication");
    container
}

fn slots(author: Author) -> Vec<Slot> {
    let group = author
        .finish()
        .unwrap_or_else(|error| panic!("group: {error:?}"));
    decode_requirements(group.frame())
        .expect("requirements")
        .into_iter()
        .map(|requirement| requirement.slot)
        .collect()
}

/// A canonical gap: the end sticks right, every other anchor left.
fn edge(anchor: PositionAnchor) -> Boundary {
    let affinity = if anchor == PositionAnchor::End {
        PositionAffinity::Right
    } else {
        PositionAffinity::Left
    };
    Boundary { affinity, anchor }
}

#[test]
fn a_map_requirement_travels_with_the_group() {
    let mut author = author();
    author.map_require(None, "key", None).expect("requirement");
    author
        .map_assign(None, "key", string("value"))
        .expect("assign");
    assert_eq!(slots(author), [Slot::Map("key".into())]);
}

#[test]
fn a_set_requirement_travels_with_the_group() {
    let mut author = author();
    let set = published(&mut author, ContainerKind::Set);
    author
        .set_require(Some(&set), string("member"), None)
        .expect("requirement");
    assert_eq!(slots(author), [Slot::Set(string("member"))]);
}

#[test]
fn a_tree_requirement_travels_with_the_group() {
    let mut author = author();
    let tree = published(&mut author, ContainerKind::Tree);
    let node = author
        .tree_insert(Some(&tree), None, None, string("node"))
        .expect("node");
    author
        .tree_require(Some(&tree), &node, None)
        .expect("requirement");
    assert!(matches!(slots(author).as_slice(), [Slot::Node(_)]));
}

struct Sequence {
    author: Author,
    container: ContainerId,
    placed: PositionId,
}

fn sequence() -> Sequence {
    let mut author = author();
    let container = published(&mut author, ContainerKind::Sequence);
    let start = author
        .position_capture(Some(&container), None, 0, PositionAffinity::Left)
        .expect("start");
    let element = author
        .sequence_insert_at(Some(&container), &start, string("first"))
        .expect("element");
    Sequence {
        author,
        container,
        placed: PositionId::from_operation(*element.operation()),
    }
}

/// An element and placement another container holds.
fn elsewhere() -> PositionId {
    let mut other = author();
    let container = published(&mut other, ContainerKind::Sequence);
    published(&mut other, ContainerKind::Sequence);
    let start = other
        .position_capture(Some(&container), None, 0, PositionAffinity::Left)
        .expect("start");
    let element = other
        .sequence_insert_at(Some(&container), &start, string("other"))
        .expect("element");
    PositionId::from_operation(*element.operation())
}

#[test]
fn an_element_requirement_travels_with_the_group() {
    let Sequence {
        mut author,
        container,
        placed,
    } = sequence();
    let element = merge::ElementId::from_operation(*placed.operation());
    author
        .sequence_require(Some(&container), &element, None)
        .expect("requirement");
    assert!(matches!(slots(author).as_slice(), [Slot::Element(_)]));
}

#[test]
fn placement_evidence_from_its_own_group_is_requirement_not_held() {
    let Sequence {
        mut author,
        container,
        placed,
    } = sequence();
    let element = merge::ElementId::from_operation(*placed.operation());
    assert_eq!(
        author.sequence_require(Some(&container), &element, Some(&placed)),
        Err(EncodeError::RequirementNotHeld)
    );
}

#[test]
fn placement_evidence_for_an_element_the_container_never_placed_is_refused() {
    let Sequence {
        mut author,
        container,
        ..
    } = sequence();
    let foreign = elsewhere();
    let element = merge::ElementId::from_operation(*foreign.operation());
    assert_eq!(
        author.sequence_require(Some(&container), &element, Some(&foreign)),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_sequence_range_between_its_ends_travels_with_the_group() {
    let Sequence {
        mut author,
        container,
        ..
    } = sequence();
    author
        .sequence_range_require(
            Some(&container),
            edge(PositionAnchor::Start),
            edge(PositionAnchor::End),
            &[],
        )
        .expect("requirement");
    assert!(matches!(
        slots(author).as_slice(),
        [Slot::Range { text: false, .. }]
    ));
}

fn foreign_gap() -> Boundary {
    edge(PositionAnchor::Position(
        *elsewhere().operation().as_bytes(),
    ))
}

#[test]
fn a_sequence_range_from_a_gap_the_container_does_not_hold_is_refused() {
    let Sequence {
        mut author,
        container,
        ..
    } = sequence();
    assert_eq!(
        author.sequence_range_require(
            Some(&container),
            foreign_gap(),
            edge(PositionAnchor::End),
            &[],
        ),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_sequence_range_to_a_gap_the_container_does_not_hold_is_refused() {
    let Sequence {
        mut author,
        container,
        ..
    } = sequence();
    assert_eq!(
        author.sequence_range_require(
            Some(&container),
            edge(PositionAnchor::Start),
            foreign_gap(),
            &[],
        ),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_sequence_range_over_a_placement_the_container_does_not_hold_is_refused() {
    let Sequence {
        mut author,
        container,
        ..
    } = sequence();
    assert_eq!(
        author.sequence_range_require(
            Some(&container),
            edge(PositionAnchor::Start),
            edge(PositionAnchor::End),
            &[elsewhere()],
        ),
        Err(EncodeError::InvalidReference)
    );
}

struct Text {
    author: Author,
    container: ContainerId,
}

fn text() -> Text {
    let mut author = author();
    let container = published(&mut author, ContainerKind::Text);
    let start = author
        .position_capture(Some(&container), None, 0, PositionAffinity::Left)
        .expect("start");
    author
        .text_insert_at(Some(&container), &start, "ab")
        .expect("text");
    Text { author, container }
}

fn foreign_scalar() -> merge::ScalarId {
    let mut other = author();
    let container = published(&mut other, ContainerKind::Text);
    published(&mut other, ContainerKind::Text);
    let start = other
        .position_capture(Some(&container), None, 0, PositionAffinity::Left)
        .expect("start");
    other
        .text_insert_at(Some(&container), &start, "z")
        .expect("text")
        .scalars[0]
}

fn scalar_gap(scalar: &merge::ScalarId) -> Boundary {
    edge(PositionAnchor::Scalar(
        merge::testkit::scalar_bytes(scalar).expect("scalar bytes"),
    ))
}

#[test]
fn a_text_range_between_its_ends_travels_with_the_group() {
    let Text {
        mut author,
        container,
        ..
    } = text();
    author
        .text_range_require(
            Some(&container),
            edge(PositionAnchor::Start),
            edge(PositionAnchor::End),
            &[],
        )
        .expect("requirement");
    assert!(matches!(
        slots(author).as_slice(),
        [Slot::Range { text: true, .. }]
    ));
}

#[test]
fn a_text_range_from_a_scalar_the_container_does_not_hold_is_refused() {
    let Text {
        mut author,
        container,
        ..
    } = text();
    assert_eq!(
        author.text_range_require(
            Some(&container),
            scalar_gap(&foreign_scalar()),
            edge(PositionAnchor::End),
            &[],
        ),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_text_range_to_a_scalar_the_container_does_not_hold_is_refused() {
    let Text {
        mut author,
        container,
        ..
    } = text();
    assert_eq!(
        author.text_range_require(
            Some(&container),
            edge(PositionAnchor::Start),
            scalar_gap(&foreign_scalar()),
            &[],
        ),
        Err(EncodeError::InvalidReference)
    );
}

#[test]
fn a_text_range_over_a_scalar_the_container_does_not_hold_is_refused() {
    let Text {
        mut author,
        container,
        ..
    } = text();
    assert_eq!(
        author.text_range_require(
            Some(&container),
            edge(PositionAnchor::Start),
            edge(PositionAnchor::End),
            &[foreign_scalar()],
        ),
        Err(EncodeError::InvalidReference)
    );
}

/// A requirement whose evidence is its own group's contribution never holds, since admission
/// judges it before the group lands: authoring refuses it with admission's code (the shrunk
/// history: one group assigning a key and requiring it).
#[test]
fn evidence_from_its_own_group_is_requirement_not_held() {
    let mut author = author();
    let own = author
        .map_assign(None, "key", string("value"))
        .expect("assign");
    assert_eq!(
        author.map_require(None, "key", Some(&own)),
        Err(EncodeError::RequirementNotHeld)
    );
}
