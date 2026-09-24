//! Hegel step 0: a map authored through `Author` by two actors that sync at arbitrary points
//! converges on the Rust engine whatever order its groups are delivered in.

#[path = "support/author.rs"]
mod author;

use std::{env, sync::Arc, time::Instant};

use hegel::generators as gs;
use hegel::{tuples, HealthCheck, Hegel, Settings, TestCase};
use merge::{
    decode_group,
    protocol::{CanonicalValue, Container, ContainerKind, Group},
    Author, Engine, GroupHeader,
};

const ACTORS: [[u8; 16]; 2] = [[0xaa; 16], [0x99; 16]];
const KEYS: [&str; 3] = ["a", "b", "c"];

fn setting(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn field() -> Engine {
    Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }],
    )
    .unwrap()
}

/// One author: the groups it has seen, held in its own engine, and its next counter.
struct Writer {
    actor: [u8; 16],
    engine: Engine,
    seen: Vec<bool>,
    counter: u64,
}

impl Writer {
    fn learn(&mut self, index: usize, group: &Group) {
        if self.seen.get(index).copied().unwrap_or(false) {
            return;
        }
        if self.seen.len() <= index {
            self.seen.resize(index + 1, false);
        }
        self.seen[index] = true;
        self.engine.deliver(group).unwrap();
    }

    fn write(&mut self, key: &str, value: Option<u64>) -> Vec<u8> {
        let mut author = Author::new(
            GroupHeader {
                actor: self.actor,
                counter: self.counter,
                epoch: 0,
                context_root: self.engine.context_root().unwrap(),
                context: self.engine.context_leaves().unwrap(),
            },
            ContainerKind::Map,
            Arc::new(author::Observed::default()),
        )
        .unwrap();
        match value {
            Some(value) => author
                .map_assign(
                    None,
                    key,
                    CanonicalValue::Integer {
                        value: value.to_string(),
                    },
                )
                .unwrap(),
            None => author.map_retract(None, key).unwrap(),
        };
        self.counter += 1;
        author.finish().unwrap().frame().to_vec()
    }
}

fn delivered(groups: &[Group], order: &[usize]) -> (serde_json::Value, Vec<bool>) {
    let mut engine = field();
    for index in order {
        engine.deliver(&groups[*index]).unwrap();
    }
    let applied = groups
        .iter()
        .map(|group| engine.applied(&group.id))
        .collect();
    (engine.observe(), applied)
}

/// A delivery order as one sort key per group, so the shrinker deletes a group's key with it and
/// drives every key to zero, which is authored order.
fn order(tc: &TestCase, count: usize) -> Vec<usize> {
    let keys = tc.draw(
        gs::vecs(gs::integers::<u32>())
            .min_size(count)
            .max_size(count),
    );
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|index| (keys[*index], *index));
    order
}

#[test]
fn map_converges_under_any_two_delivery_orders() {
    let most = usize::try_from(setting("HEGEL_GROUPS", 20)).unwrap();
    let least = usize::try_from(setting("HEGEL_MIN_GROUPS", 1)).unwrap();
    let mut settings = Settings::new()
        .test_cases(setting("HEGEL_CASES", 100))
        .suppress_health_check([
            HealthCheck::FilterTooMuch,
            HealthCheck::TooSlow,
            HealthCheck::TestCasesTooLarge,
            HealthCheck::LargeInitialTestCase,
        ])
        .database(env::var("HEGEL_DB").ok());
    if let Ok(seed) = env::var("HEGEL_SEED") {
        settings = settings.seed(seed.parse().ok()).derandomize(false);
    }
    let mut cases = 0u64;
    let (mut draw, mut work) = (0f64, 0f64);
    let started = Instant::now();
    Hegel::new(|tc: TestCase| {
        cases += 1;
        let at = Instant::now();
        let steps: Vec<(usize, bool, bool, &str, u64)> = tc.draw(
            gs::vecs(tuples!(
                gs::integers::<usize>().max_value(1),
                gs::booleans(),
                gs::booleans(),
                gs::sampled_from(KEYS.to_vec()),
                gs::integers::<u64>().max_value(3),
            ))
            .min_size(least)
            .max_size(most),
        );
        let count = steps.len();
        let first = order(&tc, count);
        let second = order(&tc, count);
        draw += at.elapsed().as_secs_f64();

        let at = Instant::now();
        let mut writers: Vec<Writer> = ACTORS
            .iter()
            .map(|actor| Writer {
                actor: *actor,
                engine: field(),
                seen: Vec::new(),
                counter: 0,
            })
            .collect();
        let mut groups: Vec<Group> = Vec::with_capacity(count);
        for (who, sync, retract, key, value) in steps {
            if sync {
                let other: Vec<usize> = writers[1 - who]
                    .seen
                    .iter()
                    .enumerate()
                    .filter_map(|(index, seen)| seen.then_some(index))
                    .collect();
                for index in other {
                    writers[who].learn(index, &groups[index]);
                }
            }
            let frame = writers[who].write(key, (!retract).then_some(value));
            groups.push(decode_group(&frame).unwrap());
            let index = groups.len() - 1;
            writers[who].learn(index, &groups[index]);
        }
        let left = delivered(&groups, &first);
        let right = delivered(&groups, &second);
        work += at.elapsed().as_secs_f64();
        assert_eq!(
            left, right,
            "delivery orders {first:?} and {second:?} diverge"
        );
    })
    .settings(settings)
    .run();
    let total = started.elapsed().as_secs_f64();
    println!(
        "HEGEL-RUST groups<={most} cases={cases} total={:.0}ms rate={:.1}/s draw={:.0}ms work={:.0}ms runner={:.0}ms",
        total * 1e3,
        f64::from(u32::try_from(cases).unwrap()) / total,
        draw * 1e3,
        work * 1e3,
        (total - draw - work) * 1e3
    );
}
