use std::{
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

use super::super::{Closure, Engine, GroupRecord, KindState, OpRef};
use super::TreeState;
use crate::{
    protocol::{CanonicalValue, Container, ContainerKind, Group, Operation},
    token::PositionAffinity,
};

/// A tree history drawn as a collection of steps, so the shrinker removes whole groups.
#[cfg(feature = "testkit")]
fn drawn(tc: &hegel::TestCase) -> Vec<crate::testkit::Step> {
    use crate::testkit::{Edit, Step};
    use hegel::{generators as gs, tuples};
    tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
            ))
            .min_size(1)
            .max_size(3),
        ))
        .min_size(1)
        .max_size(16),
    )
    .into_iter()
    .map(|(author, peer, edits)| {
        Step(
            author,
            peer,
            edits
                .into_iter()
                .map(|(target, action, a, b, value)| Edit(target, action, a, b, value))
                .collect(),
        )
    })
    .collect()
}

/// At every prefix of a drawn tree history, delivered as authored, the indexed read agrees with the topology:
/// each placement's position on either side, each parent's children, and each node's point read.
#[cfg(feature = "testkit")]
#[test]
fn indexed_tree_reads_match_topology_at_every_prefix_of_a_drawn_history() {
    use crate::testkit::History;
    use hegel::TestCase;
    hegel::Hegel::new(|tc: TestCase| {
        let steps = drawn(&tc);
        let mut engine = Engine::new(
            "0",
            &[Container {
                id: String::new(),
                kind: ContainerKind::Tree,
            }],
        )
        .unwrap();
        for frame in History::new(ContainerKind::Tree)
            .author(&steps)
            .into_iter()
            .flatten()
        {
            engine
                .deliver(&crate::decode_group(&frame).unwrap())
                .unwrap();
            for slot in engine.slots.values() {
                let KindState::Tree(state) = &slot.out else {
                    continue;
                };
                let topology = state.topology();
                let read = state.read();
                for (parent, order) in &topology.placement_order {
                    let mut before = 0;
                    let mut checked = std::collections::HashSet::new();
                    for (anchor, visible) in order {
                        if checked.insert(anchor) {
                            assert_eq!(
                                read.position(*parent, anchor, PositionAffinity::Right),
                                Some(before),
                                "{anchor}"
                            );
                            assert_eq!(
                                read.position(*parent, anchor, PositionAffinity::Left),
                                Some(before + usize::from(*visible)),
                                "{anchor}"
                            );
                        }
                        before += usize::from(*visible);
                    }
                }
                for parent in
                    std::iter::once(None).chain(topology.inserts.keys().copied().map(Some))
                {
                    let expected: Vec<_> = read
                        .entries
                        .iter()
                        .filter(|entry| entry.parent_node_id.as_deref() == parent)
                        .collect();
                    assert_eq!(
                        read.list(parent, 0).collect::<Vec<_>>(),
                        expected,
                        "{parent:?}"
                    );
                    for entry in &expected {
                        if let Some(node) = &entry.production_node_id {
                            assert_eq!(read.get(node), Some(*entry));
                        }
                    }
                }
            }
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}

#[test]
fn cold_deep_chain_topology_visits_scale_with_nodes_in_release() {
    for size in [4_000, 100_000] {
        let operations = (0..size)
            .map(|index| Operation::TreeInsert {
                id: format!("node:{index}"),
                container_id: "tree".into(),
                node_id: format!("node:{index}"),
                parent_node_id: (index > 0).then(|| format!("node:{}", index - 1)),
                after_position_id: None,
                value: CanonicalValue::Null,
            })
            .collect();
        let group = Arc::new(GroupRecord {
            id: Arc::from("chain"),
            actor: Arc::from("chain"),
            counter: Arc::from("1"),
            actor_key: None,
            counter_number: None,
            identity: None,
            height: 1,
            sequence: 0,
            dependencies: Vec::new(),
            operations,
            closure: Closure::Prefix,
        });
        let mut state = TreeState::default();
        for ordinal in 0..size {
            let op = OpRef {
                group: Arc::clone(&group),
                ordinal,
            };
            state.operations.insert(op.priority(), op);
        }
        let mut visits = 0;
        let started = Instant::now();
        let topology = state.topology_counted(&mut visits);
        assert_eq!(topology.roots, ["node:0"]);
        assert_eq!(topology.children.len(), size);
        assert!(visits <= 4 * size + 2, "{size} nodes took {visits} walks");
        eprintln!(
            "cold deep chain N={size} visits={visits} elapsed={:?}",
            started.elapsed()
        );
    }
}

fn disjoint_cycle_state(size: usize, cycles: usize, retries: usize) -> TreeState {
    let mut operations = (0..size)
        .map(|index| Operation::TreeInsert {
            id: format!("node:{index}"),
            container_id: "tree".into(),
            node_id: format!("node:{index}"),
            parent_node_id: None,
            after_position_id: None,
            value: CanonicalValue::Null,
        })
        .collect::<Vec<_>>();
    for pair in 0..cycles {
        let left = 2 * pair;
        let right = left + 1;
        for retry in 0..retries {
            operations.push(Operation::TreeMove {
                id: format!("move:{pair}:{retry}"),
                container_id: "tree".into(),
                node_id: format!("node:{left}"),
                parent_node_id: Some(format!("node:{right}")),
                after_position_id: None,
            });
        }
        operations.push(Operation::TreeMove {
            id: format!("move:{pair}:right"),
            container_id: "tree".into(),
            node_id: format!("node:{right}"),
            parent_node_id: Some(format!("node:{left}")),
            after_position_id: None,
        });
    }
    let group = Arc::new(GroupRecord {
        id: Arc::from("cycles"),
        actor: Arc::from("cycles"),
        counter: Arc::from("1"),
        actor_key: None,
        counter_number: None,
        identity: None,
        height: 1,
        sequence: 0,
        dependencies: Vec::new(),
        operations,
        closure: Closure::Prefix,
    });
    let mut state = TreeState::default();
    for ordinal in 0..group.operations.len() {
        let op = OpRef {
            group: Arc::clone(&group),
            ordinal,
        };
        state.operations.insert(op.priority(), op);
    }
    state
}

#[test]
fn cold_disjoint_cycles_and_fallbacks_have_bounded_work_in_release() {
    for (size, cycles, retries) in [
        (4_000, 1, 1),
        (4_000, 16, 1),
        (4_000, 256, 1),
        (4_000, 2_000, 1),
        (4_000, 256, 16),
        (100_000, 1, 1),
        (100_000, 16, 1),
        (100_000, 256, 1),
        (100_000, 50_000, 1),
    ] {
        let state = disjoint_cycle_state(size, cycles, retries);
        let mut visits = 0;
        let started = Instant::now();
        let topology = state.topology_counted(&mut visits);
        assert_eq!(topology.roots.len(), size - cycles);
        assert_eq!(topology.children.len(), size);
        assert!(
            visits <= 10 * (size + cycles * (retries + 1)),
            "{size} nodes, {cycles} cycles, {retries} retries took {visits} walks"
        );
        eprintln!(
            "cold disjoint cycles N={size} C={cycles} retries={retries} visits={visits} elapsed={:?}",
            started.elapsed()
        );
    }
}

#[test]
fn warm_tree_reads_visit_only_the_requested_entries_at_4k_and_100k() {
    for size in [4_000, 100_000] {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "tree".into(),
                kind: ContainerKind::Tree,
            }],
        )
        .unwrap();
        let actor = "01".repeat(16);
        let mut previous = None;
        for base in (0..size).step_by(128) {
            let counter = base / 128 + 1;
            let id = format!("{actor}:{counter}");
            let operations = (0..128.min(size - base))
                .map(|ordinal| Operation::TreeInsert {
                    id: format!("{id}:{ordinal}"),
                    container_id: "tree".into(),
                    node_id: format!("{id}:{ordinal}"),
                    parent_node_id: None,
                    after_position_id: None,
                    value: CanonicalValue::Null,
                })
                .collect();
            engine
                .deliver(&Group {
                    id: id.clone(),
                    actor_id: actor.clone(),
                    counter: counter.to_string(),
                    epoch: "1".into(),
                    dependency_group_ids: previous.iter().cloned().collect(),
                    context_root: None,
                    context: Vec::new(),
                    operations,
                })
                .unwrap();
            previous = Some(id);
        }
        let started = Instant::now();
        let read = engine.materialized().tree_read("tree").unwrap();
        assert_eq!(read.list(None, 0).len(), size);
        let cold = started.elapsed();
        read.work().store(0, Ordering::Relaxed);
        let started = Instant::now();
        for index in [0, size / 2, size - 1] {
            let entry = read.list(None, index).next().unwrap();
            assert_eq!(read.get(&entry.production_node_id.unwrap()), Some(entry));
        }
        assert_eq!(read.work().load(Ordering::Relaxed), 9);
        let single = started.elapsed();
        read.work().store(0, Ordering::Relaxed);
        let started = Instant::now();
        for offset in 0..size {
            let page = read.list(None, offset).take(1).collect::<Vec<_>>();
            assert_eq!(page.len(), 1);
        }
        assert_eq!(read.work().load(Ordering::Relaxed), 2 * size);
        eprintln!("tree reads N={size} k=1 cold={cold:?} three_get_pages={single:?} complete={:?} visits={size}", started.elapsed());
    }
}

fn change_origin(group_id: &str) -> crate::change::ChangeOrigin {
    crate::change::ChangeOrigin::Ordinary(crate::change::OrdinaryOrigin {
        source: crate::change::OriginSource::Authoring,
        group_kind: crate::change::OrdinaryKindTag::Ordinary,
        group_id: group_id.into(),
    })
}

/// A tree of `size` roots, delivered 128 inserts to a group, and the id of its last group.
fn rooted_tree(size: usize, actor: &str) -> (Engine, Option<String>) {
    let mut engine = Engine::new(
        "1",
        &[Container {
            id: "tree".into(),
            kind: ContainerKind::Tree,
        }],
    )
    .unwrap();
    let mut previous = None;
    for base in (0..size).step_by(128) {
        let counter = base / 128 + 1;
        let id = format!("{actor}:{counter}");
        let operations = (0..128.min(size - base))
            .map(|ordinal| Operation::TreeInsert {
                id: format!("{id}:{ordinal}"),
                container_id: "tree".into(),
                node_id: format!("{id}:{ordinal}"),
                parent_node_id: None,
                after_position_id: None,
                value: CanonicalValue::Null,
            })
            .collect();
        engine
            .deliver(&Group {
                id: id.clone(),
                actor_id: actor.to_owned(),
                counter: counter.to_string(),
                epoch: "1".into(),
                dependency_group_ids: previous.iter().cloned().collect(),
                context_root: None,
                context: Vec::new(),
                operations,
            })
            .unwrap();
        previous = Some(id);
    }
    (engine, previous)
}

/// A tree of `size` roots, then one move of one node: the work its change derivation does, from
/// a baseline kept for that move and from a whole baseline.
fn change_work(size: usize) -> (usize, usize) {
    let actor = "01".repeat(16);
    let (engine, previous) = rooted_tree(size, &actor);
    let counter = size.div_ceil(128) + 1;
    let edit = Group {
        id: format!("{actor}:{counter}"),
        actor_id: actor.clone(),
        counter: counter.to_string(),
        epoch: "1".into(),
        dependency_group_ids: previous.iter().cloned().collect(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::TreeMove {
            id: format!("{actor}:{counter}:0"),
            container_id: "tree".into(),
            node_id: format!("{actor}:1:0"),
            parent_node_id: Some(format!("{actor}:1:1")),
            after_position_id: None,
        }],
    };
    let mut costs = Vec::new();
    for whole in [false, true] {
        engine
            .materialized()
            .tree_read("tree")
            .unwrap()
            .list(None, 0)
            .len();
        engine
            .materialized()
            .tree_read("tree")
            .unwrap()
            .work()
            .store(0, Ordering::Relaxed);
        let baseline = if whole {
            engine.changes().whole().unwrap()
        } else {
            engine
                .changes()
                .baseline(std::slice::from_ref(&edit))
                .unwrap()
        };
        let mut after = engine.clone();
        after.deliver(&edit).unwrap();
        let items = after
            .changes()
            .since(&baseline, change_origin(&edit.id), 7, None)
            .unwrap();
        let moved: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                crate::change::ChangeItem::Tree(change) => Some((
                    change.node_id.clone(),
                    change
                        .previous
                        .as_ref()
                        .and_then(|entry| entry.parent_node_id.clone()),
                    change
                        .value
                        .as_ref()
                        .and_then(|entry| entry.parent_node_id.clone()),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            moved,
            [(format!("{actor}:1:0"), None, Some(format!("{actor}:1:1")))]
        );
        costs.push(
            after
                .materialized()
                .tree_read("tree")
                .unwrap()
                .work()
                .load(Ordering::Relaxed),
        );
    }
    (costs[0], costs[1])
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_tree_change_is_derived_from_what_changed_not_the_tree() {
    let (keyed_small, whole_small) = change_work(4_000);
    let (keyed_large, whole_large) = change_work(64_000);
    eprintln!(
        "TREE_CHANGE keyed 4k={keyed_small} 64k={keyed_large} whole 4k={whole_small} 64k={whole_large}"
    );
    assert!(
        keyed_large <= 2 * keyed_small.max(8),
        "{keyed_small} -> {keyed_large}"
    );
    assert!(
        whole_large <= 2 * whole_small.max(8),
        "{whole_small} -> {whole_large}"
    );
}
