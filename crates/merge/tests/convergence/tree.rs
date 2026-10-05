//! A tree-rooted history of inserts, moves and retractions by three actors converges under any
//! two delivery orders: the cycle law settles concurrent moves alike however their groups arrive,
//! including when a later move unblocks a placement an earlier cycle refused.
#![cfg(feature = "testkit")]

use crate::history;

use hegel::generators as gs;
use hegel::{tuples, Hegel, TestCase};
use merge::{
    decode_group,
    protocol::{Container, ContainerKind, Group},
    testkit::{Edit, History, Step},
    Engine,
};

fn delivered(groups: &[Group], order: &[usize]) -> (serde_json::Value, Vec<String>) {
    let mut engine = Engine::new(&[Container {
        id: String::new(),
        kind: ContainerKind::Tree,
    }])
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
fn every_tree_history_converges_under_any_two_delivery_orders() {
    Hegel::new(|tc: TestCase| {
        let drawn = tc.draw(
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::vecs(tuples!(
                    gs::integers::<u8>().max_value(2),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                ))
                .min_size(1)
                .max_size(4),
            ))
            .min_size(1)
            .max_size(20),
        );
        let steps: Vec<Step> = drawn
            .into_iter()
            .map(|(author, peer, edits)| {
                Step(
                    author,
                    peer,
                    edits
                        .into_iter()
                        .map(|(action, a, b, value)| Edit(0, action, a, b, value % 160))
                        .collect(),
                )
            })
            .collect();
        let groups: Vec<Group> = History::new(ContainerKind::Tree)
            .author(&steps)
            .into_iter()
            .flatten()
            .map(|frame| decode_group(&frame).expect("an authored frame decodes"))
            .collect();
        let first = history::order(&tc, groups.len());
        let second = history::order(&tc, groups.len());
        assert_eq!(
            delivered(&groups, &first),
            delivered(&groups, &second),
            "delivery orders {first:?} and {second:?} diverge"
        );
    })
    .settings(history::settings(400))
    .run();
}
