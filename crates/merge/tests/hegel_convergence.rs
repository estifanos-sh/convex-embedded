//! Any history, authored through `Author` by three actors that learn from each other at drawn
//! points, over every root kind and every nested container kind, converges on the Rust engine:
//! two delivery orders of one history reach the same observation and the same verdicts.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use hegel::generators as gs;
use hegel::{Generator, Hegel, TestCase};
use merge::{
    protocol::{Container, ContainerKind, Group},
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

#[test]
fn every_history_converges_under_any_two_delivery_orders() {
    Hegel::new(|tc: TestCase| {
        let root = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let groups = history::groups(&tc, root);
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
}
