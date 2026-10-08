use std::hint::black_box;

use merge::engine::MaterializedPositionAnchor;
use merge::protocol::{CanonicalValue, ContainerKind};
use merge::token::{PositionAffinity, PositionKind};
use merge::{AuthoredOperation, Engine, NodeId};

use crate::{replica::Replica, HEAP};

fn measure(run: impl FnOnce()) -> (usize, usize) {
    let usage = HEAP.measure(run).0;
    (
        usize::try_from(usage.blocks).expect("blocks"),
        usize::try_from(usage.allocated).expect("bytes"),
    )
}

/// `left` and `right` at the root; one author moves `left` under `right` sixteen times, each move
/// after the last, while a concurrent one moves `right` under `left`, which wins the cycle.
fn fixture() -> (Engine, NodeId, String, String, String, String) {
    let mut seed = Replica::new(0x01, ContainerKind::Tree);
    let (group, (left, right)) = seed.write(|author| {
        let mut node = || {
            let start = author
                .position_capture(None, None, 0, PositionAffinity::Left)
                .expect("the start");
            author
                .tree_insert_at(None, &start, CanonicalValue::Null)
                .expect("a node")
        };
        (node(), node())
    });
    let names = (
        group.operations[0].id().to_owned(),
        group.operations[1].id().to_owned(),
    );
    let raw = |node: NodeId| *node.operation().as_bytes();
    let mut alice = seed.fork(0x02);
    let placement = |ordinal: u16| {
        let mut bytes = [0x02; 26];
        bytes[16..24].copy_from_slice(&0_u64.to_be_bytes());
        bytes[24..].copy_from_slice(&ordinal.to_be_bytes());
        bytes
    };
    // Each move anchors after the placement the one before it made, which an author refuses as
    // a move to where the node already stands, so the frame is written past it.
    let moves = alice.frame(
        &(0..16)
            .map(|ordinal| AuthoredOperation::TreeMove {
                container: None,
                node: raw(left),
                parent: Some(raw(right)),
                after: (ordinal > 0).then(|| placement(ordinal - 1)),
            })
            .collect::<Vec<_>>(),
    );
    let (concurrent, ()) = seed.fork(0x03).write(|author| {
        let start = author
            .position_capture(None, Some(&left), 0, PositionAffinity::Left)
            .expect("the start under left");
        author.tree_move_at(None, &right, &start).expect("a move");
    });
    let mut engine = seed.engine;
    for group in [&moves, &concurrent] {
        engine.deliver(group).unwrap();
    }
    (
        engine,
        left,
        names.0,
        names.1,
        moves.operations[7].id().to_owned(),
        concurrent.operations[0].id().to_owned(),
    )
}

#[test]
fn borrowed_tree_parent_reads_do_not_allocate() {
    let (engine, node, left, right, anchor, visible_anchor) = fixture();
    let read = engine.materialized().tree_read("").unwrap();
    let root = read.list(None, 0).next().unwrap();
    assert_eq!(root.node_id, left);
    assert_eq!(read.list(Some(&left), 0).next().unwrap().node_id, right);
    assert_eq!(read.list(Some(&right), 0).len(), 0);
    let get = measure(|| {
        for _ in 0..1_024 {
            black_box(read.get(&node).unwrap());
        }
    });
    let child_page = measure(|| {
        for _ in 0..1_024 {
            black_box(read.list(Some(&left), 0).next().unwrap());
        }
    });
    let position_at = |parent, anchor, affinity| {
        engine
            .materialized()
            .position_index(
                "",
                parent,
                PositionKind::Tree,
                affinity,
                MaterializedPositionAnchor::Position(anchor),
            )
            .unwrap()
            .unwrap()
    };
    assert_eq!(position_at(None, &left, PositionAffinity::Right), 0);
    assert_eq!(position_at(None, &left, PositionAffinity::Left), 1);
    assert_eq!(
        position_at(Some(&left), &visible_anchor, PositionAffinity::Right),
        0
    );
    assert_eq!(
        position_at(Some(&left), &visible_anchor, PositionAffinity::Left),
        1
    );
    assert_eq!(
        position_at(Some(&right), &anchor, PositionAffinity::Right),
        0
    );
    assert_eq!(
        position_at(Some(&right), &anchor, PositionAffinity::Left),
        0
    );
    let position = measure(|| {
        for _ in 0..1_024 {
            black_box(position_at(Some(&right), &anchor, PositionAffinity::Right));
        }
    });
    let visible_position = measure(|| {
        for _ in 0..1_024 {
            black_box(position_at(
                Some(&left),
                &visible_anchor,
                PositionAffinity::Right,
            ));
        }
    });
    eprintln!(
        "TREE_PARENT_ALLOC get={}calls/{}B child_page={}calls/{}B losing_position={}calls/{}B visible_position={}calls/{}B",
        get.0,
        get.1,
        child_page.0,
        child_page.1,
        position.0,
        position.1,
        visible_position.0,
        visible_position.1
    );
    assert_eq!(get.0, 0);
    assert_eq!(child_page.0, 0);
    assert_eq!(position.0, 0);
    assert_eq!(visible_position.0, 0);
}
