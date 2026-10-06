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

/// A tree published under a map key goes dormant while a concurrent assignment holds the key,
/// and so does every container its nodes publish, whether it rendered before or not; once a
/// retraction that saw only that
/// assignment takes it out, the tree renders again with every node it held. Every delivery order
/// of the groups reads the same, whichever writer's assignment outranks the other.
#[test]
fn a_dormant_tree_and_what_its_nodes_publish_render_again_together() {
    for (publisher, rival) in [(0, 1), (1, 0)] {
        let groups: Vec<Group> = History::new(ContainerKind::Map)
            .author(&[
                Step(
                    publisher,
                    publisher,
                    vec![
                        Edit(0, 0, 0, 0, 160),
                        Edit(1, 0, 0, 0, 164),
                        Edit(1, 0, 1, 0, 16),
                    ],
                ),
                Step(rival, rival, vec![Edit(0, 0, 0, 0, 8)]),
                Step(2, rival, vec![Edit(0, 1, 0, 0, 0)]),
            ])
            .into_iter()
            .flatten()
            .map(|frame| decode_group(&frame).expect("an authored frame decodes"))
            .collect();
        assert_eq!(groups.len(), 3, "every step authors");
        let orders: [&[usize]; 8] = [
            &[0, 1],
            &[1, 0],
            &[0, 1, 2],
            &[0, 2, 1],
            &[1, 0, 2],
            &[1, 2, 0],
            &[2, 0, 1],
            &[2, 1, 0],
        ];
        let mut observed: Vec<(usize, serde_json::Value)> = Vec::new();
        for order in orders {
            let mut engine = Engine::new(&[Container {
                id: String::new(),
                kind: ContainerKind::Map,
            }])
            .expect("an empty field");
            for index in order {
                engine.deliver(&groups[*index]).expect("a group delivers");
            }
            let held = engine.materialized();
            let dispositions: Vec<String> = groups
                .iter()
                .flat_map(|group| {
                    let actor = merge::bytes::decode_hex(&group.actor_id).expect("a hex actor");
                    let counter: u64 = group.counter.parse().expect("a numeric counter");
                    (0..group.operations.len()).map(move |ordinal| {
                        let mut bytes = actor.clone();
                        bytes.extend_from_slice(&counter.to_be_bytes());
                        bytes.extend_from_slice(
                            &u16::try_from(ordinal).expect("an ordinal").to_be_bytes(),
                        );
                        merge::OperationId::try_from(bytes.as_slice()).expect("an operation id")
                    })
                })
                .map(|operation| {
                    format!(
                        "{:?}",
                        held.contribution(&operation, None)
                            .map(|contribution| contribution.disposition)
                    )
                })
                .collect();
            let value = serde_json::json!({ "value": engine.observe(), "held": dispositions });
            match observed.iter().find(|(length, _)| *length == order.len()) {
                None => observed.push((order.len(), value)),
                Some((_, first)) => assert_eq!(&value, first, "{order:?}"),
            }
        }
        let whole = &observed[1].1["value"];
        assert_eq!(
            whole.as_object().map(serde_json::Map::len),
            Some(3),
            "the tree and the map its node publishes do not render again: {whole}"
        );
    }
}
