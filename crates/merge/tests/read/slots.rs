//! Every slot kind lists its contributions through one read: a cell's own, an element's and a
//! node's placements, each with its disposition.

use merge::{
    decode_group, encode_group,
    engine::{Disposition, SlotName},
    protocol::{CanonicalValue, Container, ContainerKind},
    AuthoredOperation, Engine, GroupHeader,
};

/// A root of `kind` holding one group of `operation`, and that operation's engine name.
fn one(kind: ContainerKind, operation: AuthoredOperation) -> (Engine, String) {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: String::new(),
            kind,
        }],
    )
    .unwrap();
    let frame = encode_group(
        &GroupHeader {
            lineage: [0; 32],
            actor: [0x55; 16],
            counter: 0,
            epoch: 1,
            context_root: engine.context_root().unwrap(),
            witness: engine.context_witness(&[0x55; 16]).unwrap(),
        },
        &[operation],
    )
    .unwrap();
    let group = decode_group(&frame).unwrap();
    engine.deliver(&group).unwrap();
    (engine, format!("{}:0", group.id))
}

fn listed(engine: &Engine, slot: SlotName<'_>) -> Vec<Disposition> {
    let (total, page) = engine
        .materialized()
        .contributions("", slot, false, 0, 64)
        .unwrap();
    assert_eq!(total, page.len());
    page.iter().map(|entry| entry.disposition).collect()
}

#[test]
fn a_cell_an_element_and_a_node_each_list_their_one_contribution() {
    let value = CanonicalValue::Integer {
        value: "1".to_owned(),
    };
    let (cell, _) = one(
        ContainerKind::Cell,
        AuthoredOperation::CellAssign {
            container: None,
            value: value.clone(),
        },
    );
    assert_eq!(listed(&cell, SlotName::Cell), [Disposition::Current]);

    let (sequence, element) = one(
        ContainerKind::Sequence,
        AuthoredOperation::SequenceInsert {
            container: None,
            after: None,
            value: value.clone(),
        },
    );
    assert_eq!(
        listed(&sequence, SlotName::Key(&element)),
        [Disposition::Current]
    );

    let (tree, node) = one(
        ContainerKind::Tree,
        AuthoredOperation::TreeInsert {
            container: None,
            parent: None,
            after: None,
            value,
        },
    );
    assert_eq!(listed(&tree, SlotName::Key(&node)), [Disposition::Current]);
    assert!(
        tree.materialized()
            .contributions("", SlotName::Cell, false, 0, 64)
            .is_none(),
        "a slot of another kind names nothing"
    );
}
