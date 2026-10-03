//! A tree parent's pages and its children's stable positions are read by rank: retracted and
//! hidden children weigh nothing, so neither their count nor the subtrees under them reach a
//! read's work.

use merge::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation};
use merge::token::PositionAffinity;
use merge::Engine;

use crate::HEAP;

const SCALES: [usize; 3] = [1_000, 16_000, 100_000];
/// Rendered children kept at each end of the root.
const EDGE: usize = 24;
const BATCH: usize = 128;
const ACTOR: &str = "01010101010101010101010101010101";

/// One writer's tree, delivered a group at a time, each depending on the last.
struct Forest {
    engine: Engine,
    counter: usize,
    /// Each insert's node, by creation.
    nodes: Vec<String>,
    /// The group each insert arrived in, by creation.
    groups: Vec<String>,
}

impl Forest {
    fn new() -> Self {
        Self {
            engine: Engine::new(
                "1",
                &[Container {
                    id: "tree".into(),
                    kind: ContainerKind::Tree,
                }],
            )
            .unwrap(),
            counter: 0,
            nodes: Vec::new(),
            groups: Vec::new(),
        }
    }

    fn deliver(&mut self, operations: impl FnOnce(&str) -> Vec<Operation>) -> String {
        self.counter += 1;
        let id = format!("{ACTOR}:{}", self.counter);
        let previous = (self.counter > 1).then(|| format!("{ACTOR}:{}", self.counter - 1));
        self.engine
            .deliver(&Group {
                lineage: [0; 32],
                id: id.clone(),
                actor_id: ACTOR.into(),
                counter: self.counter.to_string(),
                epoch: "1".into(),
                dependency_group_ids: previous.into_iter().collect(),
                context_root: None,
                witness: merge::witness::Witness::default(),
                operations: operations(&id),
            })
            .unwrap();
        id
    }

    /// `count` children of `parent`, each inserted at its start, `BATCH` to a group.
    fn insert(&mut self, parent: Option<&str>, count: usize) {
        for base in (0..count).step_by(BATCH) {
            let size = BATCH.min(count - base);
            let group = self.deliver(|id| {
                (0..size)
                    .map(|ordinal| Operation::TreeInsert {
                        id: format!("{id}:{ordinal}"),
                        container_id: "tree".into(),
                        node_id: format!("{id}:{ordinal}"),
                        parent_node_id: parent.map(str::to_owned),
                        after_position_id: None,
                        value: CanonicalValue::Null,
                    })
                    .collect()
            });
            for ordinal in 0..size {
                self.nodes.push(format!("{group}:{ordinal}"));
                self.groups.push(group.clone());
            }
        }
    }

    fn retract(&mut self, nodes: &[String]) {
        for batch in nodes.chunks(BATCH) {
            self.deliver(|id| {
                batch
                    .iter()
                    .enumerate()
                    .map(|(ordinal, node)| Operation::TreeRetract {
                        id: format!("{id}:{ordinal}"),
                        container_id: "tree".into(),
                        node_id: node.clone(),
                    })
                    .collect()
            });
        }
    }

    fn hide(&mut self, groups: &[String]) {
        for batch in groups.chunks(BATCH) {
            self.deliver(|id| {
                batch
                    .iter()
                    .enumerate()
                    .map(|(ordinal, group)| Operation::GroupVisibilityAssign {
                        id: format!("{id}:{ordinal}"),
                        group_id: group.clone(),
                        visible: false,
                    })
                    .collect()
            });
        }
    }
}

/// `size` root children, every one but the newest and oldest `EDGE` taken out of the rendering
/// by `remove`: a page across the gap, and the stable position of a rendered child at each end
/// and of the retracted child created `middle`th on either side. The work and the bytes they cost.
fn across(size: usize, remove: fn(&mut Forest, usize), middle: usize) -> (usize, usize) {
    let mut forest = Forest::new();
    forest.insert(None, size);
    remove(&mut forest, size);
    let read = forest.engine.materialized().tree_read("tree").unwrap();
    assert_eq!(read.list(None, 0).len(), 2 * EDGE);
    // Children inserted at the start render newest first.
    let expected = [
        (size - 1, 0, true),
        (middle, EDGE, false),
        (EDGE - 1, EDGE, true),
        (0, 2 * EDGE - 1, true),
    ];
    let identities = read
        .list(None, 0)
        .map(|entry| (entry.node_id.clone(), entry.production_node_id.unwrap()))
        .collect::<std::collections::HashMap<_, _>>();
    read.work().store(0, std::sync::atomic::Ordering::Relaxed);
    let usage = HEAP
        .measure(|| {
            let page = read.list(None, EDGE / 2).take(EDGE).collect::<Vec<_>>();
            assert_eq!(page.len(), EDGE);
            assert_eq!(page[EDGE / 2].node_id, forest.nodes[EDGE - 1]);
            for (created, before, visible) in expected {
                let anchor = &forest.nodes[created];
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
                    assert_eq!(read.get(&identities[anchor]).unwrap().node_id, *anchor);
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

/// Every group whose inserts all fall in the middle hidden, and the middle's other nodes (those
/// sharing a group with a rendered one, as the one created `EDGE`th does) retracted.
fn hidden(forest: &mut Forest, size: usize) {
    let (mut groups, mut nodes) = (Vec::new(), Vec::new());
    for (at, group) in forest.groups.iter().enumerate() {
        if at < EDGE || at >= size - EDGE {
            continue;
        }
        let first = forest.groups.iter().position(|each| each == group).unwrap();
        let last = forest
            .groups
            .iter()
            .rposition(|each| each == group)
            .unwrap();
        if first >= EDGE && last < size - EDGE {
            if groups.last() != Some(group) {
                groups.push(group.clone());
            }
        } else {
            nodes.push(forest.nodes[at].clone());
        }
    }
    assert_ne!(groups.len(), 0);
    forest.hide(&groups);
    forest.retract(&nodes);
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

#[test]
fn hidden_children_weigh_nothing_in_pages_and_positions() {
    flat("hidden", &SCALES.map(|size| across(size, hidden, EDGE)));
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
        forest.insert(Some(&parent), size);
        forest.insert(None, EDGE);
        forest.retract(std::slice::from_ref(&parent));
        let read = forest.engine.materialized().tree_read("tree").unwrap();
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
                let child = &forest.nodes[EDGE + 1 + size / 2];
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
