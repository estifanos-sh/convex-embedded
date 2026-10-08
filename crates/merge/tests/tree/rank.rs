//! A tree parent's pages and its children's stable positions are read by rank: retracted
//! children weigh nothing, so neither their count nor the subtrees under them reach a
//! read's work.

use merge::protocol::{CanonicalValue, ContainerKind};
use merge::token::PositionAffinity;
use merge::NodeId;

use crate::{replica::Replica, HEAP};

const SCALES: [usize; 3] = [1_000, 16_000, 100_000];
/// Rendered children kept at each end of the root.
const EDGE: usize = 24;
const BATCH: usize = 128;

/// One writer's tree, written a group at a time.
struct Forest {
    writer: Replica,
    /// Each insert's node and its name, by creation.
    nodes: Vec<(NodeId, String)>,
}

impl Forest {
    fn new() -> Self {
        Self {
            writer: Replica::new(0x01, ContainerKind::Tree),
            nodes: Vec::new(),
        }
    }

    /// `count` children of `parent`, each inserted at its start, `BATCH` to a group.
    fn insert(&mut self, parent: Option<NodeId>, count: usize) {
        for base in (0..count).step_by(BATCH) {
            let size = BATCH.min(count - base);
            let (group, nodes) = self.writer.write(|author| {
                (0..size)
                    .map(|_| {
                        let start = author
                            .position_capture(None, parent.as_ref(), 0, PositionAffinity::Left)
                            .expect("the start");
                        author
                            .tree_insert_at(None, &start, CanonicalValue::Null)
                            .expect("a node")
                    })
                    .collect::<Vec<_>>()
            });
            for (node, operation) in nodes.into_iter().zip(&group.operations) {
                self.nodes.push((node, operation.id().to_owned()));
            }
        }
    }

    fn retract(&mut self, nodes: &[(NodeId, String)]) {
        for batch in nodes.chunks(BATCH) {
            self.writer.write(|author| {
                for (node, _) in batch {
                    author.tree_retract(None, node).expect("a retraction");
                }
            });
        }
    }

    fn name(&self, created: usize) -> &str {
        &self.nodes[created].1
    }
}

/// `size` root children, every one but the newest and oldest `EDGE` taken out of the rendering
/// by `remove`: a page across the gap, and the stable position of a rendered child at each end
/// and of the retracted child created `middle`th on either side. The work and the bytes they cost.
fn across(size: usize, remove: fn(&mut Forest, usize), middle: usize) -> (usize, usize) {
    let mut forest = Forest::new();
    forest.insert(None, size);
    remove(&mut forest, size);
    let read = forest.writer.engine.materialized().tree_read("").unwrap();
    assert_eq!(read.list(None, 0).len(), 2 * EDGE);
    // Children inserted at the start render newest first.
    let expected = [
        (size - 1, 0, true),
        (middle, EDGE, false),
        (EDGE - 1, EDGE, true),
        (0, 2 * EDGE - 1, true),
    ];
    read.work().store(0, std::sync::atomic::Ordering::Relaxed);
    let usage = HEAP
        .measure(|| {
            let page = read.list(None, EDGE / 2).take(EDGE).collect::<Vec<_>>();
            assert_eq!(page.len(), EDGE);
            assert_eq!(page[EDGE / 2].node_id, forest.name(EDGE - 1));
            for (created, before, visible) in expected {
                let anchor = forest.name(created);
                assert_eq!(
                    read.position(None, anchor, PositionAffinity::Right),
                    Some(before),
                    "{anchor}"
                );
                assert_eq!(
                    read.position(None, anchor, PositionAffinity::Left),
                    Some(before + usize::from(visible))
                );
                if visible {
                    assert_eq!(read.get(&forest.nodes[created].0).unwrap().node_id, anchor);
                }
            }
        })
        .0;
    (
        read.work().load(std::sync::atomic::Ordering::Relaxed),
        usize::try_from(usage.allocated).unwrap(),
    )
}

fn retracted(forest: &mut Forest, size: usize) {
    let middle = forest.nodes[EDGE..size - EDGE].to_vec();
    forest.retract(&middle);
}

/// Work stays within the smallest scale's but for a seek's depth for each doubling and two
/// chunks' worth of entries; bytes within twice the smallest scale's.
fn flat(label: &str, measured: &[(usize, usize)]) {
    let (base_work, base_bytes) = measured[0];
    for (&size, &(work, bytes)) in SCALES.iter().zip(measured) {
        let doublings = (size / SCALES[0]).ilog2() as usize;
        println!("{label}: n={size} work={work} bytes={bytes}");
        assert!(
            work <= base_work + 2 * 64 + 8 * doublings,
            "{label}: work at {size} is {work}, {base_work} at {}",
            SCALES[0]
        );
        assert!(
            bytes <= base_bytes * 2,
            "{label}: bytes at {size} are {bytes}, {base_bytes} at {}",
            SCALES[0]
        );
    }
}

#[test]
fn retracted_children_weigh_nothing_in_pages_and_positions() {
    flat(
        "retracted",
        &SCALES.map(|size| across(size, retracted, size / 2)),
    );
}

/// A retracted root child holding a subtree of `size` nodes beside `EDGE` rendered children on
/// each side: the root's pages, the subtree's stable positions and its children's page read
/// nothing of the subtree.
#[test]
fn a_retracted_subtree_weighs_nothing() {
    let measured = SCALES.map(|size| {
        let mut forest = Forest::new();
        forest.insert(None, EDGE);
        forest.insert(None, 1);
        let parent = forest.nodes[EDGE].clone();
        forest.insert(Some(parent.0), size);
        forest.insert(None, EDGE);
        forest.retract(std::slice::from_ref(&parent));
        let parent = parent.1;
        let read = forest.writer.engine.materialized().tree_read("").unwrap();
        read.work().store(0, std::sync::atomic::Ordering::Relaxed);
        let usage = HEAP
            .measure(|| {
                let page = read.list(None, 0).collect::<Vec<_>>();
                assert_eq!(page.len(), 2 * EDGE);
                assert_eq!(
                    read.position(None, &parent, PositionAffinity::Left),
                    Some(EDGE)
                );
                assert_eq!(read.list(Some(&parent), 0).len(), 0);
                let child = forest.name(EDGE + 1 + size / 2);
                assert_eq!(
                    read.position(Some(&parent), child, PositionAffinity::Left),
                    Some(0)
                );
            })
            .0;
        (
            read.work().load(std::sync::atomic::Ordering::Relaxed),
            usize::try_from(usage.allocated).unwrap(),
        )
    });
    flat("retracted subtree", &measured);
}
