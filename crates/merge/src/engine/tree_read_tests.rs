use std::{
    fs,
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

use super::super::{Closure, Engine, GroupRecord, KindState, OpRef};
use super::TreeState;
use crate::{
    protocol::{CanonicalValue, Container, ContainerKind, Group, Operation},
    token::PositionAffinity,
};

#[derive(serde::Deserialize)]
struct Scenario {
    name: String,
    epoch: String,
    containers: Vec<Container>,
    groups: Vec<Group>,
    deliveries: Vec<Vec<String>>,
}

#[test]
fn indexed_tree_reads_match_topology_at_every_protocol_prefix() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol")
        .join("merge/cases/tree");
    for path in fs::read_dir(directory).unwrap() {
        let scenario: Scenario =
            serde_json::from_slice(&fs::read(path.unwrap().path()).unwrap()).unwrap();
        for delivery in &scenario.deliveries {
            let mut engine = Engine::new(&scenario.epoch, &scenario.containers).unwrap();
            for id in delivery {
                let group = scenario
                    .groups
                    .iter()
                    .find(|group| &group.id == id)
                    .unwrap();
                engine.deliver(group).unwrap();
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
                                    "{} {id} {anchor}",
                                    scenario.name
                                );
                                assert_eq!(
                                    read.position(*parent, anchor, PositionAffinity::Left),
                                    Some(before + usize::from(*visible)),
                                    "{} {id} {anchor}",
                                    scenario.name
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
                            "{} {id}",
                            scenario.name
                        );
                        for entry in &expected {
                            if let Some(node) = &entry.production_node_id {
                                assert_eq!(read.get(node), Some(*entry));
                            }
                        }
                    }
                }
            }
        }
    }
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
        assert!(visits <= 3 * size + 2, "{size} nodes took {visits} walks");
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
        let cold = started.elapsed();
        read.visits.store(0, Ordering::Relaxed);
        let started = Instant::now();
        for index in [0, size / 2, size - 1] {
            let entry = read.list(None, index).next().unwrap();
            assert_eq!(read.get(&entry.production_node_id.unwrap()), Some(entry));
        }
        assert_eq!(read.visits.load(Ordering::Relaxed), 6);
        let single = started.elapsed();
        read.visits.store(0, Ordering::Relaxed);
        let started = Instant::now();
        for offset in 0..size {
            let page = read.list(None, offset).take(1).collect::<Vec<_>>();
            assert_eq!(page.len(), 1);
        }
        assert_eq!(read.visits.load(Ordering::Relaxed), size);
        eprintln!("tree reads N={size} k=1 cold={cold:?} three_get_pages={single:?} complete={:?} visits={size}", started.elapsed());
    }
}
