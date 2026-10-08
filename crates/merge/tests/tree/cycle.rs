use crate::forest::{insert, live_op, movement, op_at};
use merge::protocol::{CanonicalValue, Operation};
use merge::testkit::TreeState;
use merge::token::PositionAffinity;
use std::borrow::Cow;

/// The incremental view gives the derived topology's answer for every parent's children and
/// every node, and places each placement where an insert anchored after it renders: a child
/// inserted after a placement, newest in its gap, renders at the placement's left position, and
/// its right position is one less exactly when the placement itself renders under that parent.
/// A parent that does not render renders no child, so only a rendered parent's placements are
/// held to it.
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
    }
    for (under, placement) in placements {
        let parent = under.as_deref();
        let left = view.position(parent, placement, PositionAffinity::Left);
        let right = view.position(parent, placement, PositionAffinity::Right);
        assert_eq!(
            left.is_some(),
            right.is_some(),
            "{at}: {placement} under {parent:?}"
        );
        let Some(left) = left else { continue };
        if parent.is_some_and(|parent| {
            !derived
                .entries()
                .iter()
                .any(|entry| entry.node_id == parent)
        }) {
            continue;
        }
        let renders = derived
            .list(parent, 0)
            .any(|entry| entry.position_id == *placement);
        assert_eq!(
            right,
            Some(left - usize::from(renders)),
            "{at}: {placement} under {parent:?}"
        );
        let mut probed = state.clone();
        probed.add(&live_op(
            1_000_000,
            Operation::TreeInsert {
                id: "probe".into(),
                container_id: "tree".into(),
                node_id: "probe".into(),
                parent_node_id: under.clone(),
                after_position_id: Some(placement.clone()),
                value: CanonicalValue::Null,
            },
        ));
        assert_eq!(
            probed
                .view()
                .list(parent, 0)
                .position(|entry| entry.node_id == "probe"),
            Some(left),
            "{at}: an insert after {placement} under {parent:?}"
        );
    }
    for entry in derived.entries() {
        assert_eq!(
            view.get(&entry.production_node_id).as_deref(),
            Some(entry),
            "{at}"
        );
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
        agree(&state, &nodes, &placements, &format!("{order:?}"));
        let entries: Vec<_> = state
            .derive_read()
            .entries()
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

/// Cycle-law work per edit in one forest tree that holds refused placements: `writers` actors
/// each move one node of a pair under the other's (a cycle no author sees, so one of each pair
/// is refused), beside `nodes` nodes inserted under the same top node, then 32 moves within that
/// tree by the newest writer. The work counts the nodes every rerun visits and every search and
/// step of the cycle law, per edit.
fn work_per_edit_in_a_refusing_tree(writers: usize, nodes: usize) -> usize {
    let mut state = TreeState::default();
    let mut index = 0;
    let mut push = |state: &mut TreeState, height: usize, actor: u8, operation: Operation| {
        state.add(&op_at(index, height, actor, operation));
        index += 1;
    };
    push(&mut state, 1, 1, insert("top", None, None));
    for node in 0..nodes {
        let after = node.checked_sub(1).map(|before| format!("n:{before}"));
        push(
            &mut state,
            node + 2,
            1,
            insert(&format!("n:{node}"), Some("top"), after.as_deref()),
        );
    }
    let height = nodes + 2;
    for writer in 0..writers {
        let (left, right) = (format!("n:{}", 2 * writer), format!("n:{}", 2 * writer + 1));
        let actor = u8::try_from(2 + 2 * writer).unwrap();
        push(
            &mut state,
            height,
            actor,
            movement(&format!("l:{writer}"), &left, Some(&right), None),
        );
        push(
            &mut state,
            height,
            actor + 1,
            movement(&format!("r:{writer}"), &right, Some(&left), None),
        );
    }
    assert!(state.membership.cycles.demotions > 0, "a pair was refused");
    state.membership.cycles = merge::testkit::CycleWork::default();
    let edits = 32;
    for edit in 0..edits {
        let node = format!("n:{}", nodes - 1 - edit);
        let parent = format!("n:{}", nodes - 2 - edit);
        push(
            &mut state,
            height + 1 + edit,
            1,
            movement(&format!("e:{edit}"), &node, Some(&parent), None),
        );
    }
    let cycles = &state.membership.cycles;
    (cycles.searches + cycles.steps + cycles.demotions + cycles.rerun_nodes) / edits
}

/// No-quadratics gate for the cycle law: a move's work in a tree holding refused placements
/// follows what the move reaches, not the tree's size or the writers whose cycles it holds.
#[test]
fn a_move_in_a_tree_holding_refusals_costs_what_it_reaches() {
    let small = work_per_edit_in_a_refusing_tree(2, 200);
    let large = work_per_edit_in_a_refusing_tree(20, 2_000);
    eprintln!("refusing tree: work per edit 2x200 {small}, 20x2000 {large}");
    assert!(
        large <= 2 * small,
        "work per edit grew with the tree: {small} -> {large}"
    );
}

/// A move that takes a node out from under the node whose placement the cycle law refused
/// unblocks that refused placement: `a` moved under `x` lost to `x` placed under `a` at a higher
/// priority, and once `x` moves to the top, `a` renders under `x`, as the derivation places it,
/// however deep the refusal sits below the moved node.
#[test]
fn a_move_out_of_a_refused_cycle_unblocks_the_refused_placement() {
    for depth in 0..3_usize {
        let chain: Vec<String> = (0..depth).map(|level| format!("c{level}")).collect();
        let mut state = TreeState::default();
        let mut index = 0;
        let mut add = |state: &mut TreeState, height: usize, operation: Operation| {
            state.add(&op_at(index, height, 1, operation));
            index += 1;
        };
        add(&mut state, 1, insert("top", None, None));
        add(&mut state, 2, insert("a", Some("top"), None));
        add(&mut state, 3, insert("s", Some("a"), None));
        let mut parent = "a".to_owned();
        for (level, node) in chain.iter().enumerate() {
            add(&mut state, 4 + level, insert(node, Some(&parent), None));
            parent.clone_from(node);
        }
        add(&mut state, 4 + depth, insert("x", Some(&parent), None));
        add(&mut state, 3, movement("m", "a", Some("x"), None));
        let refused = state.derive_read();
        assert!(
            refused
                .entries()
                .iter()
                .any(|entry| entry.node_id == "a" && entry.parent_node_id.as_deref() == Some("top")),
            "depth {depth}: the move of a under x was not refused"
        );
        add(
            &mut state,
            9 + depth,
            movement("aside", "s", Some("top"), None),
        );
        assert_eq!(
            state.membership.cycles.reruns, 0,
            "depth {depth}: a move that frees no refused placement reran the cycle law"
        );
        add(
            &mut state,
            10 + depth,
            movement("out", "x", Some("top"), None),
        );
        assert_eq!(
            state.membership.cycles.reruns, 1,
            "depth {depth}: the move that frees the refused placement reran it once"
        );
        let mut nodes: Vec<String> = ["top", "a", "x", "s"].map(String::from).to_vec();
        nodes.extend(chain.iter().cloned());
        let mut placements: Vec<(Option<String>, String)> = vec![
            (None, "top".to_owned()),
            (Some("top".to_owned()), "a".to_owned()),
            (Some(parent.clone()), "x".to_owned()),
            (Some("x".to_owned()), "m".to_owned()),
            (Some("top".to_owned()), "out".to_owned()),
            (Some("a".to_owned()), "s".to_owned()),
            (Some("top".to_owned()), "aside".to_owned()),
        ];
        let mut above = "a".to_owned();
        for node in &chain {
            placements.push((Some(above.clone()), node.clone()));
            above.clone_from(node);
        }
        agree(&state, &nodes, &placements, &format!("depth {depth}"));
        let read = state.derive_read();
        let parent_of = |node: &str| {
            read.entries()
                .iter()
                .find(|entry| entry.node_id == node)
                .and_then(|entry| entry.parent_node_id.clone())
        };
        assert_eq!(parent_of("x").as_deref(), Some("top"), "depth {depth}");
        assert_eq!(parent_of("a").as_deref(), Some("x"), "depth {depth}");
    }
}
