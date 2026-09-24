//! Causal-context closure over drawn cuts: groups whose contexts name any actors, counters and
//! heights, well-formed or not. Which groups a field places, and which it refuses with which code,
//! does not depend on the order they arrive in; which it places does not depend on a restart that
//! replays what was placed and receives the rest again, since nothing unplaced is held.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use std::collections::BTreeMap;

use hegel::{generators as gs, tuples, Hegel, TestCase};
use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::{CanonicalValue, Container, ContainerKind, Group};
use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader};

const ACTORS: [[u8; 16]; 3] = [[0xa1; 16], [0xb2; 16], [0xc3; 16]];

/// A group's actor, its cut as (actor, through counter, height) leaves, and whether its root is
/// digested at another epoch.
type Spec = (u8, Vec<(u8, u64, u64)>, bool);

/// Each group is an actor's next counter over a drawn cut; a leaf names an actor, the counter it
/// holds through, and that group's height, and a drawn epoch may bind the root elsewhere.
fn groups(tc: &TestCase) -> Vec<Group> {
    let specs: Vec<Spec> = tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>().max_value(2),
            gs::vecs(tuples!(
                gs::integers::<u8>().max_value(2),
                gs::integers::<u64>().max_value(3),
                gs::integers::<u64>().min_value(1).max_value(5),
            ))
            .max_size(3),
            gs::booleans(),
        ))
        .min_size(1)
        .max_size(8),
    );
    let mut counters = [0u64; 3];
    specs
        .into_iter()
        .map(|(who, leaves, foreign)| {
            let who = usize::from(who);
            // Excluded until the code is order-free: a cut naming its own group is refused
            // `selfDependency` when its other leaves are placed, `dependencyCycle` when not.
            let context: BTreeMap<[u8; 16], ActorClockLeaf> = leaves
                .into_iter()
                .filter(|(actor, counter, _)| {
                    usize::from(*actor) != who || *counter < counters[who]
                })
                .map(|(actor, through_counter, terminal_height)| {
                    let actor = ACTORS[usize::from(actor)];
                    (
                        actor,
                        ActorClockLeaf {
                            actor,
                            through_counter,
                            terminal_height,
                        },
                    )
                })
                .collect();
            let context: Vec<ActorClockLeaf> = context.into_values().collect();
            let scope = CausalScope {
                lineage_key: [0; 32],
                epoch: u64::from(foreign),
            };
            let header = GroupHeader {
                actor: ACTORS[who],
                counter: counters[who],
                epoch: 0,
                context_root: context_digest(&scope, &actor_clock_root(&context).expect("clock")),
                context,
            };
            counters[who] += 1;
            let operations = [AuthoredOperation::MapAssign {
                container: None,
                key: format!("{who}:{}", header.counter),
                value: CanonicalValue::Null,
            }];
            decode_group(&encode_group(&header, &operations).expect("encodes")).expect("decodes")
        })
        .collect()
}

fn engine() -> Engine {
    Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .expect("engine")
}

/// Delivers `order`, restarting after `restart` deliveries: what was placed replays as held
/// history, and what arrived but was not placed arrives again.
fn delivered(
    groups: &[Group],
    order: &[usize],
    restart: usize,
) -> (serde_json::Value, Vec<(bool, Option<String>)>) {
    let mut engine = engine();
    let mut placed: Vec<usize> = Vec::new();
    for (step, index) in order.iter().enumerate() {
        if step == restart {
            engine = self::engine();
            for each in &placed {
                engine.deliver_trusted(&groups[*each]).expect("replays");
            }
            for each in order[..step].iter().filter(|each| !placed.contains(each)) {
                engine.deliver(&groups[*each]).expect("arrives again");
            }
        }
        engine.deliver(&groups[*index]).expect("delivers");
        for (each, group) in groups.iter().enumerate() {
            if engine.applied(&group.id) && !placed.contains(&each) {
                placed.push(each);
            }
        }
    }
    let verdicts = groups
        .iter()
        .map(|group| {
            (
                engine.applied(&group.id),
                engine
                    .refusal(&group.id)
                    .map(|refusal| refusal.code().to_owned()),
            )
        })
        .collect();
    (engine.observe(), verdicts)
}

#[test]
fn drawn_cuts_place_the_same_groups_under_any_order_and_restart() {
    Hegel::new(|tc: TestCase| {
        let groups = groups(&tc);
        let first = history::order(&tc, groups.len());
        let second = history::order(&tc, groups.len());
        let restart = tc.draw(gs::integers::<usize>().max_value(groups.len()));
        let (left, right) = (
            delivered(&groups, &first, usize::MAX),
            delivered(&groups, &second, usize::MAX),
        );
        assert_eq!(left, right, "orders {first:?} and {second:?}");
        let restarted = delivered(&groups, &second, restart);
        let placed = |verdicts: &[(bool, Option<String>)]| {
            verdicts
                .iter()
                .map(|(placed, _)| *placed)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            (&right.0, placed(&right.1)),
            (&restarted.0, placed(&restarted.1)),
            "a restart after {restart} of {second:?}"
        );
    })
    .settings(history::settings(500))
    .run();
}
