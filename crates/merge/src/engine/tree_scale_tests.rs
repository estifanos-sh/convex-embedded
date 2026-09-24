use std::borrow::Cow;
use std::hint::black_box;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use super::super::{Closure, GroupRecord, OpRef};
use super::TreeState;
use crate::protocol::{CanonicalValue, Operation};
use crate::token::PositionAffinity;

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
    let actor = crate::identity::ActorId::decode(&[1; 16]).unwrap();
    let mut state = TreeState::default();
    for (group_index, chunk) in operations.chunks(128).enumerate() {
        let counter = group_index + 1;
        let group = Arc::new(GroupRecord {
            id: Arc::from(format!("group:{counter}")),
            actor: Arc::from("01".repeat(16)),
            counter: Arc::from(counter.to_string()),
            actor_key: None,
            counter_number: None,
            identity: Some(crate::GroupId::from_parts(actor, counter as u64)),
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
            .entries
            .iter()
            .find(|entry| entry.node_id == "node:0")
            .unwrap()
            .production_node_id
            .unwrap();
        let anchor = format!("move:{}", (placements - nodes - 1) / 2);

        read.visits.store(0, Ordering::Relaxed);
        let (get_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.get(&node).unwrap());
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), 1_024);

        read.visits.store(0, Ordering::Relaxed);
        let (page_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.list(None, root_count / 2).next().unwrap());
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), 1_024);

        read.visits.store(0, Ordering::Relaxed);
        let (child_page_time, ()) = measure(|| {
            for _ in 0..1_024 {
                black_box(read.list(Some("node:0"), 0).next().unwrap());
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), 1_024);

        read.visits.store(0, Ordering::Relaxed);
        let (full_time, ()) = measure(|| {
            for offset in (0..root_count).step_by(64) {
                for entry in read.list(None, offset).take(64) {
                    black_box(entry);
                }
            }
        });
        assert_eq!(read.visits.load(Ordering::Relaxed), root_count);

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

fn live_op(index: usize, operation: Operation) -> OpRef {
    op_at(index, index + 1, 1, operation)
}

/// One operation in its own group, at `height` by actor `actor`: a lower height than an earlier
/// delivery is a concurrent group that sorts below it.
fn op_at(index: usize, height: usize, actor: u8, operation: Operation) -> OpRef {
    let identity = crate::identity::ActorId::decode(&[actor; 16]).unwrap();
    let counter = index + 1;
    OpRef {
        group: Arc::new(GroupRecord {
            id: Arc::from(format!("group:{counter}")),
            actor: Arc::from(format!("{actor:02x}").repeat(16)),
            counter: Arc::from(counter.to_string()),
            actor_key: None,
            counter_number: None,
            identity: Some(crate::GroupId::from_parts(identity, counter as u64)),
            height,
            sequence: index,
            dependencies: Vec::new(),
            operations: vec![operation],
            closure: Closure::Prefix,
        }),
        ordinal: 0,
    }
}

/// The incremental view gives the derived topology's answer for every parent's children, every
/// placement's position on both sides, and every node.
fn agree(state: &TreeState, nodes: &[String], placements: &[(Option<String>, String)], at: &str) {
    let derived = state.derive_read();
    let view = state.view();
    for parent in nodes.iter().map(|node| Some(node.as_str())).chain([None]) {
        let live: Vec<_> = view.list(parent, 0).map(Cow::into_owned).collect();
        let whole: Vec<_> = derived.list(parent, 0).cloned().collect();
        assert_eq!(live, whole, "{at}: children of {parent:?}");
        for offset in [1, 2] {
            let live: Vec<_> = view.list(parent, offset).map(Cow::into_owned).collect();
            let whole: Vec<_> = derived.list(parent, offset).cloned().collect();
            assert_eq!(live, whole, "{at}: children of {parent:?} from {offset}");
        }
        for (_, placement) in placements {
            for affinity in [PositionAffinity::Left, PositionAffinity::Right] {
                assert_eq!(
                    view.position(parent, placement, affinity),
                    derived.position(parent, placement, affinity),
                    "{at}: position {placement} under {parent:?}"
                );
            }
        }
    }
    for entry in &derived.entries {
        let node = entry.production_node_id.unwrap();
        assert_eq!(view.get(&node).as_deref(), Some(entry), "{at}");
    }
}

/// A seeded operation mix: inserts, moves (cycles among them), retractions, anchors taken from
/// another parent, and heights drawn so concurrent groups sort below earlier deliveries.
struct Mix {
    random: u64,
    nodes: Vec<String>,
    placements: Vec<(Option<String>, String)>,
}

impl Mix {
    fn new(seed: u64) -> Self {
        Self {
            random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            nodes: Vec::new(),
            placements: Vec::new(),
        }
    }

    fn next(&mut self, bound: usize) -> usize {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        usize::try_from(self.random % bound as u64).unwrap()
    }

    fn pick(&mut self) -> String {
        let at = self.next(self.nodes.len());
        self.nodes[at].clone()
    }

    fn operation(&mut self, index: usize, strays: bool) -> Operation {
        let choice = if self.nodes.is_empty() {
            0
        } else {
            self.next(10)
        };
        let parent = (!self.nodes.is_empty() && self.next(3) > 0).then(|| self.pick());
        let stray = strays && self.next(8) == 0;
        let siblings: Vec<String> = self
            .placements
            .iter()
            .filter(|(under, _)| stray || *under == parent)
            .map(|(_, id)| id.clone())
            .collect();
        let after = (!siblings.is_empty() && self.next(4) > 0)
            .then(|| siblings[self.next(siblings.len())].clone());
        let id = format!("op:{index}");
        match choice {
            0..=4 => {
                self.nodes.push(id.clone());
                self.placements.push((parent.clone(), id.clone()));
                Operation::TreeInsert {
                    id: id.clone(),
                    container_id: "tree".into(),
                    node_id: id,
                    parent_node_id: parent,
                    after_position_id: after,
                    value: CanonicalValue::Null,
                }
            }
            5..=8 => {
                self.placements.push((parent.clone(), id.clone()));
                let node = self.pick();
                Operation::TreeMove {
                    id,
                    container_id: "tree".into(),
                    node_id: node,
                    parent_node_id: parent,
                    after_position_id: after,
                }
            }
            _ => Operation::TreeRetract {
                id,
                container_id: "tree".into(),
                node_id: self.pick(),
            },
        }
    }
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

/// The incremental view and the derived topology give one answer for every parent, placement,
/// and node after every operation of a seeded mix of inserts, moves, cycles, and retractions.
#[test]
fn the_parent_local_view_agrees_with_the_derived_topology() {
    for seed in 1..=48_u64 {
        let mut mix = Mix::new(seed);
        let mut state = TreeState::default();
        for index in 0..96 {
            let operation = mix.operation(index, false);
            state.add(&live_op(index, operation));
            agree(
                &state,
                &mix.nodes,
                &mix.placements,
                &format!("seed {seed} op {index}"),
            );
        }
    }
}

/// Cycles, placements anchored under another parent, and groups that sort below earlier
/// deliveries all stay incremental: membership never falls to the whole-tree derivation.
#[test]
fn cycles_strays_and_concurrent_priorities_stay_incremental() {
    let mut demotions = 0;
    let mut strays = 0;
    for seed in 1..=64_u64 {
        let mut mix = Mix::new(seed ^ 0x5eed);
        let mut state = TreeState::default();
        for index in 0..120 {
            let operation = mix.operation(index, true);
            let height = index + 1 - mix.next(index.min(6) + 1);
            let actor = u8::try_from(1 + mix.next(3)).unwrap();
            state.add(&op_at(index, height, actor, operation));
            assert!(
                !state.membership.fallen,
                "seed {seed} op {index} fell to the derived topology"
            );
            agree(
                &state,
                &mix.nodes,
                &mix.placements,
                &format!("seed {seed} op {index}"),
            );
        }
        demotions += state.membership.cycles.demotions;
        strays += state.membership.unreachable_count();
    }
    assert!(
        demotions > 0 && strays > 0,
        "the mix exercised no cycle or stray"
    );
}

/// Hiding operations and revealing them again — resurrection by taking a retraction back, an
/// anchor hidden under placements after it, an insert hidden under its moves and children —
/// agrees with the derivation throughout, and never falls to it.
#[test]
fn hidden_and_revealed_operations_agree_with_the_derived_topology() {
    for seed in 1..=96_u64 {
        let mut mix = Mix::new(seed ^ 0x41dd);
        let mut state = TreeState::default();
        let mut delivered: Vec<OpRef> = Vec::new();
        let mut hidden: Vec<OpRef> = Vec::new();
        for index in 0..120 {
            let at = format!("seed {seed} op {index}");
            match mix.next(6) {
                0 if !delivered.is_empty() => {
                    let op = delivered.remove(mix.next(delivered.len()));
                    state.remove(&op);
                    hidden.push(op);
                }
                1 if !hidden.is_empty() => {
                    let op = hidden.remove(mix.next(hidden.len()));
                    state.add(&op);
                    delivered.push(op);
                }
                _ => {
                    let operation = mix.operation(index, true);
                    let height = index + 1 - mix.next(index.min(6) + 1);
                    let actor = u8::try_from(1 + mix.next(3)).unwrap();
                    let op = op_at(index, height, actor, operation);
                    state.add(&op);
                    delivered.push(op);
                }
            }
            assert!(
                !state.membership.fallen,
                "{at} fell to the derived topology"
            );
            agree(&state, &mix.nodes, &mix.placements, &at);
        }
    }
}

fn insert(id: &str, parent: Option<&str>, after: Option<&str>) -> Operation {
    Operation::TreeInsert {
        id: id.into(),
        container_id: "tree".into(),
        node_id: id.into(),
        parent_node_id: parent.map(Into::into),
        after_position_id: after.map(Into::into),
        value: CanonicalValue::Null,
    }
}

fn movement(id: &str, node: &str, parent: Option<&str>, after: Option<&str>) -> Operation {
    Operation::TreeMove {
        id: id.into(),
        container_id: "tree".into(),
        node_id: node.into(),
        parent_node_id: parent.map(Into::into),
        after_position_id: after.map(Into::into),
    }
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
    state.membership.cycles = super::membership::CycleWork::default();
}

/// `nodes` roots, then `cycles` disjoint two-node cycles — each pair moved under the other by two
/// concurrent authors — then edits and reads in and beside the cycles: their work, and the
/// cycle-law counters.
fn work_beside_cycles(nodes: usize, cycles: usize) -> (usize, super::membership::CycleWork) {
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
    assert_eq!(state.membership.fallback.order.length(), exhausted);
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

/// Concurrent moves that close cycles, delivered in every order that keeps each insert before
/// the moves of its node: every order picks the same placements, and the derivation agrees.
#[test]
fn every_delivery_order_picks_the_same_placements() {
    let inserts = ["a", "b", "c", "d"].map(|id| insert(id, None, None));
    let moves = [
        ("1", "a", "b", 7, 2),
        ("2", "b", "c", 7, 3),
        ("3", "c", "a", 7, 4),
        ("4", "d", "a", 6, 2),
        ("5", "b", "d", 8, 3),
    ];
    let mut orders = vec![vec![]];
    for step in 0..moves.len() {
        let _ = step;
        orders = orders
            .into_iter()
            .flat_map(|order: Vec<usize>| {
                (0..moves.len())
                    .filter(|at| !order.contains(at))
                    .map(|at| {
                        let mut next = order.clone();
                        next.push(at);
                        next
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    let mut expected = None;
    let nodes: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
    let placements: Vec<(Option<String>, String)> = ["a", "b", "c", "d"]
        .map(|id| (None, id.to_owned()))
        .into_iter()
        .chain(
            moves
                .iter()
                .map(|(id, _, parent, _, _)| (Some((*parent).to_owned()), (*id).to_owned())),
        )
        .collect();
    for order in orders {
        let mut state = TreeState::default();
        for (at, operation) in inserts.iter().enumerate() {
            state.add(&op_at(at, 1, 1, operation.clone()));
        }
        for (step, at) in order.iter().enumerate() {
            let (id, node, parent, height, actor) = moves[*at];
            state.add(&op_at(
                4 + step,
                height,
                actor,
                movement(id, node, Some(parent), None),
            ));
        }
        assert!(!state.membership.fallen, "{order:?} fell");
        agree(&state, &nodes, &placements, &format!("{order:?}"));
        let entries: Vec<_> = state
            .derive_read()
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.node_id.clone(),
                    entry.parent_node_id.clone(),
                    entry.position_id.clone(),
                )
            })
            .collect();
        match &expected {
            None => expected = Some(entries),
            Some(expected) => assert_eq!(&entries, expected, "{order:?}"),
        }
    }
}
