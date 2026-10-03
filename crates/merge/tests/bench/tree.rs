use std::hint::black_box;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use merge::engine::Engine;
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group, Operation};
use merge::testkit::{Closure, GroupRecord, OpRef, TreeState};
use merge::token::PositionAffinity;

use crate::forest::{insert, live_op, movement, op_at};

fn measure<R>(run: impl FnOnce() -> R) -> (std::time::Duration, R) {
    let started = Instant::now();
    let result = run();
    let elapsed = started.elapsed();
    (elapsed, result)
}

fn retained_tree(nodes: usize, placements: usize) -> TreeState {
    let moves = placements - nodes;
    let mut operations = (0..nodes)
        .map(|index| Operation::TreeInsert {
            id: format!("node:{index}"),
            container_id: "tree".into(),
            node_id: format!("node:{index}"),
            parent_node_id: None,
            after_position_id: None,
            value: CanonicalValue::Null,
        })
        .collect::<Vec<_>>();
    for index in 0..moves - 1 {
        operations.push(Operation::TreeMove {
            id: format!("move:{index}"),
            container_id: "tree".into(),
            node_id: "node:0".into(),
            parent_node_id: Some("node:1".into()),
            after_position_id: (index > 0).then(|| format!("move:{}", index - 1)),
        });
    }
    operations.push(Operation::TreeMove {
        id: "move:keeper".into(),
        container_id: "tree".into(),
        node_id: "node:1".into(),
        parent_node_id: Some("node:0".into()),
        after_position_id: None,
    });
    let actor = merge::testkit::ActorId::decode(&[1; 16]).unwrap();
    let mut state = TreeState::default();
    for (group_index, chunk) in operations.chunks(128).enumerate() {
        let counter = group_index + 1;
        let group = Arc::new(GroupRecord {
            id: Arc::from(format!("group:{counter}")),
            actor: Arc::from("01".repeat(16)),
            counter: Arc::from(counter.to_string()),
            actor_key: None,
            counter_number: None,
            identity: Some(merge::GroupId::from_parts(actor, counter as u64)),
            height: counter,
            sequence: group_index,
            dependencies: Vec::new(),
            operations: chunk.to_vec(),
            closure: Closure::Prefix,
        });
        for ordinal in 0..group.operations.len() {
            let op = OpRef {
                group: Arc::clone(&group),
                ordinal,
            };
            state.operations.insert(op.priority(), op);
        }
    }
    state
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn retained_tree_placements_bound_cold_and_warm_reads() {
    for (nodes, placements) in [
        (4_000, 4_016),
        (4_000, 16_000),
        (4_000, 100_000),
        (100_000, 100_016),
        (100_000, 200_000),
    ] {
        let state = retained_tree(nodes, placements);
        let mut visits = 0;
        let (topology_time, topology) = measure(|| state.topology_counted(&mut visits));
        assert_eq!(topology.roots.len(), nodes - 1);
        drop(topology);
        let (cold_time, read) = measure(|| state.read());
        let root_count = read.list(None, 0).len();
        let node = read
            .entries()
            .iter()
            .find(|entry| entry.node_id == "node:0")
            .unwrap()
            .production_node_id
            .unwrap();
        let anchor = format!("move:{}", (placements - nodes - 1) / 2);

        read.visits().store(0, Ordering::Relaxed);
        let (get_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.get(&node).unwrap());
            }
        });
        assert_eq!(read.visits().load(Ordering::Relaxed), 1_024);

        read.visits().store(0, Ordering::Relaxed);
        let (page_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.list(None, root_count / 2).next().unwrap());
            }
        });
        assert_eq!(read.visits().load(Ordering::Relaxed), 1_024);

        read.visits().store(0, Ordering::Relaxed);
        let (child_page_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.list(Some("node:0"), 0).next().unwrap());
            }
        });
        assert_eq!(read.visits().load(Ordering::Relaxed), 1_024);

        read.visits().store(0, Ordering::Relaxed);
        let (full_time, ()) = measure(|| {
            for offset in (0..root_count).step_by(64) {
                for entry in read.list(None, offset).take(64) {
                    black_box(entry);
                }
            }
        });
        assert_eq!(read.visits().load(Ordering::Relaxed), root_count);

        assert_eq!(
            read.position(Some("node:0"), "move:keeper", PositionAffinity::Right),
            Some(0)
        );
        assert_eq!(
            read.position(Some("node:0"), "move:keeper", PositionAffinity::Left),
            Some(1)
        );
        assert_eq!(
            read.position(Some("node:1"), &anchor, PositionAffinity::Right),
            Some(0)
        );
        assert_eq!(
            read.position(Some("node:1"), &anchor, PositionAffinity::Left),
            Some(0)
        );

        let (position_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(
                    read.position(Some("node:1"), &anchor, PositionAffinity::Right)
                        .unwrap(),
                );
            }
        });
        assert!(visits <= 8 * placements);
        eprintln!(
            "TREE_RETAINED N={nodes} P={placements} topology={topology_time:?}/{visits}visits cold={cold_time:?} get={get_time:?} page1={page_time:?} child_page1={child_page_time:?} full64={full_time:?} position={position_time:?}",
        );
    }
}

/// A tree built through `add`, so incremental membership holds: `nodes` roots in order, then
/// `placements - nodes` moves of `node:0` under `node:1`, each anchored after the last. No cycle.
fn live_tree(nodes: usize, placements: usize) -> TreeState {
    let mut operations = (0..nodes)
        .map(|index| Operation::TreeInsert {
            id: format!("node:{index}"),
            container_id: "tree".into(),
            node_id: format!("node:{index}"),
            parent_node_id: None,
            after_position_id: (index > 0).then(|| format!("node:{}", index - 1)),
            value: CanonicalValue::Null,
        })
        .collect::<Vec<_>>();
    for index in 0..placements - nodes {
        operations.push(Operation::TreeMove {
            id: format!("move:{index}"),
            container_id: "tree".into(),
            node_id: "node:0".into(),
            parent_node_id: Some("node:1".into()),
            after_position_id: (index > 0).then(|| format!("move:{}", index - 1)),
        });
    }
    let mut state = TreeState::default();
    for (index, operation) in operations.into_iter().enumerate() {
        state.add(&live_op(index, operation));
    }
    state
}

/// One edit at the root, then the first reads after it: a point read, a root page, and a page of
/// the parent holding every retained move. Their work must follow what they touch, not `P`.
fn work_after_root_edit(nodes: usize, placements: usize) -> usize {
    let mut state = live_tree(nodes, placements);
    let view = state.view();
    let warm = view.list(Some("node:1"), 0).len();
    assert_eq!(warm, 1);
    state.add(&live_op(
        placements,
        Operation::TreeInsert {
            id: "edit".into(),
            container_id: "tree".into(),
            node_id: "edit".into(),
            parent_node_id: None,
            after_position_id: Some(format!("node:{}", nodes - 1)),
            value: CanonicalValue::Null,
        },
    ));
    state.work.store(0, Ordering::Relaxed);
    let started = Instant::now();
    let view = state.view();
    let node = view
        .list(None, nodes / 2)
        .next()
        .and_then(|entry| entry.production_node_id)
        .unwrap();
    black_box(view.get(&node).unwrap());
    assert_eq!(
        view.list(Some("node:1"), 0).next().unwrap().node_id,
        "node:0"
    );
    assert_eq!(view.list(None, 0).len(), nodes);
    eprintln!(
        "TREE_READ_AFTER_EDIT_TIME N={nodes} P={placements} elapsed={:?}",
        started.elapsed()
    );
    state.work.load(Ordering::Relaxed)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn reads_after_an_edit_follow_the_touched_parent_not_retained_placements() {
    let small = work_after_root_edit(4_000, 4_016);
    let large = work_after_root_edit(4_000, 100_000);
    eprintln!("TREE_READ_AFTER_EDIT N=4000 P=4016 work={small} P=100000 work={large}");
    assert!(
        large <= 2 * small,
        "work grew with retained placements: {small} -> {large}"
    );
}

/// Every read and cycle-law step since the counters were last cleared.
fn spent(state: &TreeState) -> usize {
    let cycles = &state.membership.cycles;
    state.work.load(Ordering::Relaxed)
        + cycles.searches
        + cycles.steps
        + cycles.demotions
        + cycles.rerun_nodes
}

fn clear(state: &mut TreeState) {
    state.work.store(0, Ordering::Relaxed);
    state.membership.cycles = merge::testkit::CycleWork::default();
}

/// `nodes` roots, then `cycles` disjoint two-node cycles — each pair moved under the other by two
/// concurrent authors — then edits and reads in and beside the cycles: their work, and the
/// cycle-law counters.
fn work_beside_cycles(nodes: usize, cycles: usize) -> (usize, merge::testkit::CycleWork) {
    let mut state = TreeState::default();
    let mut index = 0;
    let mut push = |state: &mut TreeState, height: usize, actor: u8, operation: Operation| {
        state.add(&op_at(index, height, actor, operation));
        index += 1;
    };
    for node in 0..nodes {
        let after = node.checked_sub(1).map(|before| format!("n:{before}"));
        push(
            &mut state,
            node + 1,
            1,
            insert(&format!("n:{node}"), None, after.as_deref()),
        );
    }
    for pair in 0..cycles {
        let (left, right) = (format!("n:{}", 2 * pair), format!("n:{}", 2 * pair + 1));
        let height = nodes + 1 + pair;
        push(
            &mut state,
            height,
            2,
            movement(&format!("l:{pair}"), &left, Some(&right), None),
        );
        push(
            &mut state,
            height,
            3,
            movement(&format!("r:{pair}"), &right, Some(&left), None),
        );
    }
    let setup = state.membership.cycles.clone();
    clear(&mut state);
    let top = nodes + cycles + 1;
    for edit in 0..32 {
        let pair = edit % cycles.max(1);
        let (left, right) = (format!("n:{}", 2 * pair), format!("n:{}", 2 * pair + 1));
        push(
            &mut state,
            top + edit,
            1,
            movement(&format!("e:{edit}"), &left, Some(&right), None),
        );
        push(
            &mut state,
            top + edit,
            1,
            insert(
                &format!("x:{edit}"),
                None,
                Some(&format!("n:{}", nodes - 1)),
            ),
        );
        let view = state.view();
        let entry = view
            .list(None, view.list(None, 0).len() / 2)
            .next()
            .unwrap();
        black_box(view.get(&entry.production_node_id.unwrap()).unwrap());
        black_box(view.position(Some(&right), &format!("e:{edit}"), PositionAffinity::Left));
        assert!(!state.membership.fallen);
    }
    let _ = setup;
    (spent(&state), state.membership.cycles.clone())
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn disjoint_cycles_keep_edits_and_reads_beside_them_local() {
    let nodes = 4_096;
    let (quiet, _) = work_beside_cycles(nodes, 0);
    for cycles in [1, 16, 256, nodes / 2] {
        let (work, counters) = work_beside_cycles(nodes, cycles);
        eprintln!("TREE_CYCLES N={nodes} C={cycles} work={work} quiet={quiet} {counters:?}");
        assert!(
            work <= 4 * quiet,
            "{cycles} disjoint cycles made edits and reads cost {work}, against {quiet} without"
        );
    }
}

/// `exhausted` nodes every candidate of which the cycle law refused — each inserted under a node
/// later moved under it — then reads that page into them at the top, and an edit.
fn work_among_exhausted(exhausted: usize) -> usize {
    let mut state = TreeState::default();
    let mut index = 0;
    let mut push = |state: &mut TreeState, operation: Operation| {
        state.add(&live_op(index, operation));
        index += 1;
    };
    for node in 0..exhausted {
        let (upper, lower) = (format!("u:{node}"), format!("l:{node}"));
        push(&mut state, insert(&upper, None, None));
        push(&mut state, insert(&lower, Some(&upper), None));
        push(
            &mut state,
            movement(&format!("m:{node}"), &upper, Some(&lower), None),
        );
    }
    assert_eq!(state.membership.fallback_length(), exhausted);
    clear(&mut state);
    push(&mut state, insert("edit", None, None));
    let view = state.view();
    let size = view.list(None, 0).len();
    assert_eq!(size, exhausted + 1);
    for offset in [1, size / 2, size - 1] {
        let entry = view.list(None, offset).next().unwrap();
        assert_eq!(entry.parent_node_id, None);
        black_box(view.get(&entry.production_node_id.unwrap()).unwrap());
    }
    assert!(!state.membership.fallen);
    spent(&state)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn exhausted_nodes_page_by_rank_not_by_count() {
    let small = work_among_exhausted(16);
    for exhausted in [1_024, 16_384] {
        let large = work_among_exhausted(exhausted);
        eprintln!("TREE_EXHAUSTED F={exhausted} work={large} F=16 work={small}");
        assert!(
            large <= 4 * small,
            "{exhausted} exhausted nodes cost {large}, against {small} for 16"
        );
    }
}

fn change_origin(group_id: &str) -> merge::change::ChangeOrigin {
    merge::change::ChangeOrigin::Ordinary(merge::change::OrdinaryOrigin {
        source: merge::change::OriginSource::Authoring,
        group_kind: merge::change::OrdinaryKindTag::Ordinary,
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
                lineage: [0; 32],
                id: id.clone(),
                actor_id: actor.to_owned(),
                counter: counter.to_string(),
                epoch: "1".into(),
                dependency_group_ids: previous.iter().cloned().collect(),
                context_root: None,
                witness: merge::witness::Witness::default(),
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
        lineage: [0; 32],
        id: format!("{actor}:{counter}"),
        actor_id: actor.clone(),
        counter: counter.to_string(),
        epoch: "1".into(),
        dependency_group_ids: previous.iter().cloned().collect(),
        context_root: None,
        witness: merge::witness::Witness::default(),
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
                merge::change::ChangeItem::Tree(change) => Some((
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
