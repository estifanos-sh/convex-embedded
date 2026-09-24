//! Any history, authored through `Author` by three actors that learn from each other at drawn
//! points, over every root kind and every nested container kind, converges on the Rust engine:
//! two delivery orders of one history reach the same observation and the same verdicts.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use hegel::generators as gs;
use hegel::{Generator, Hegel, TestCase};
use merge::{
    decode_group,
    protocol::{Container, ContainerKind, Group, Operation},
    testkit::{Edit, History, Step},
    Engine,
};

/// A doc field's root map reaches every nested kind, so it is drawn as often as the rest together.
const ROOTS: [ContainerKind; 6] = [
    ContainerKind::Map,
    ContainerKind::Map,
    ContainerKind::Map,
    ContainerKind::Text,
    ContainerKind::Count,
    ContainerKind::Set,
];

fn delivered(
    root: ContainerKind,
    groups: &[Group],
    order: &[usize],
) -> (serde_json::Value, Vec<String>) {
    let mut engine = Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: root,
        }],
    )
    .expect("an empty field");
    for index in order {
        engine.deliver(&groups[*index]).expect("a group delivers");
    }
    let verdicts = groups
        .iter()
        .map(|group| {
            engine.refusal(&group.id).map_or_else(
                || engine.applied(&group.id).to_string(),
                |refusal| refusal.to_string(),
            )
        })
        .collect();
    (engine.observe(), verdicts)
}

/// Whether a group creates a tree or a map, publishes it under a key, and then retracts that key.
fn publishes_then_retracts(group: &Group) -> bool {
    let published = |id: &str| {
        group.operations.iter().any(|operation| {
            matches!(
                operation,
                Operation::ContainerCreate { kind: ContainerKind::Tree | ContainerKind::Map, owner, .. }
                    if owner.operation_id == id
            )
        })
    };
    group.operations.iter().enumerate().any(|(at, operation)| {
        let Operation::MapAssign {
            id,
            container_id,
            key,
            ..
        } = operation
        else {
            return false;
        };
        published(id)
            && group.operations[at..].iter().any(|later| {
                matches!(later, Operation::MapRetract { container_id: retracted, key: named, .. }
                    if retracted == container_id && named == key)
            })
    })
}

#[test]
fn every_history_converges_under_any_two_delivery_orders() {
    let mut retracted = 0;
    Hegel::new(|tc: TestCase| {
        let root = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let groups = history::groups(&tc, root);
        if groups.iter().any(publishes_then_retracts) {
            retracted += 1;
        }
        let first = history::order(&tc, groups.len());
        let second = history::order(&tc, groups.len());
        let left = delivered(root, &groups, &first);
        let right = delivered(root, &groups, &second);
        assert_eq!(
            left, right,
            "delivery orders {first:?} and {second:?} diverge"
        );
    })
    .settings(history::settings(500))
    .run();
    assert!(
        retracted > 0,
        "no drawn group published a tree or map and retracted it"
    );
}

/// Every order `count` groups can be delivered in.
fn permutations(count: usize) -> Vec<Vec<usize>> {
    if count == 0 {
        return vec![Vec::new()];
    }
    permutations(count - 1)
        .into_iter()
        .flat_map(|shorter| {
            (0..count).map(move |at| {
                let mut longer = shorter.clone();
                longer.insert(at, count - 1);
                longer
            })
        })
        .collect()
}

// Root-map edits for the pinned histories: `Edit(0, action, key, 0, value)` targets the root, an
// even action assigns and an odd one retracts, key 0 is "a" and 1 is "b", value 0 and 8 are the
// integers 0 and 1, 160 publishes a new tree and 164 a new map.
const fn assign(key: u8, value: u8) -> Edit {
    Edit(0, 0, key, 0, value)
}

const fn retract(key: u8) -> Edit {
    Edit(0, 1, key, 0, 0)
}

const TREE: u8 = 160;
const MAP: u8 = 164;

/// `steps` authored into a doc field, read under every delivery order: each reads `entries` and
/// applies every group.
fn pinned(steps: &[Step], entries: &serde_json::Value) {
    let groups: Vec<Group> = History::new(ContainerKind::Map)
        .author(steps)
        .into_iter()
        .map(|frame| decode_group(&frame.expect("a pinned step authors")).expect("a frame decodes"))
        .collect();
    let expected = serde_json::json!({ "": { "kind": "map", "entries": entries } });
    for order in permutations(groups.len()) {
        let (observed, verdicts) = delivered(ContainerKind::Map, &groups, &order);
        assert_eq!(observed, expected, "delivery order {order:?}");
        assert_eq!(
            verdicts,
            vec!["true".to_owned(); groups.len()],
            "delivery order {order:?}"
        );
    }
}

/// A retraction covers its own group's earlier assignment of the key, and the tree that
/// assignment published is never live, whether or not a concurrent retraction of an earlier
/// assignment arrives first.
#[test]
fn retraction_covers_its_own_group_under_every_order() {
    pinned(
        &[
            Step(0, 0, vec![assign(0, 0)]),
            Step(0, 0, vec![retract(0)]),
            Step(1, 1, vec![assign(0, TREE), retract(0)]),
        ],
        &serde_json::json!([]),
    );
}

/// A retraction covers an assignment its author saw replaced, so the tree that assignment
/// published stays dormant after the retraction.
#[test]
fn retraction_covers_a_replaced_publication_under_every_order() {
    pinned(
        &[
            Step(0, 0, vec![assign(1, TREE)]),
            Step(0, 0, vec![assign(1, 0), retract(1)]),
        ],
        &serde_json::json!([]),
    );
}

/// A retraction that saw a replaced publication and its replacer covers both.
#[test]
fn retraction_covers_a_replaced_publication_and_its_replacer_under_every_order() {
    pinned(
        &[
            Step(0, 0, vec![assign(1, MAP)]),
            Step(0, 0, vec![assign(1, 8)]),
            Step(1, 0, vec![retract(1)]),
        ],
        &serde_json::json!([]),
    );
}

/// A retraction that saw a publication but not its concurrent replacer leaves the replacer.
#[test]
fn retraction_leaves_a_replacer_it_did_not_see_under_every_order() {
    pinned(
        &[
            Step(0, 0, vec![assign(1, MAP)]),
            Step(1, 0, vec![retract(1)]),
            Step(0, 0, vec![assign(1, 8)]),
        ],
        &serde_json::json!([{ "key": "b", "value": { "type": "integer", "value": "1" } }]),
    );
}
