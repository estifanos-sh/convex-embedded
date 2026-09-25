#![allow(
    dead_code,
    reason = "shared by several test crates, each using a subset"
)]
//! Drawn histories for the merge laws: steps drawn as a collection, authored once through
//! `merge::testkit::History`, and the Hegel settings every law shares.
//!
//! The lane pass is derandomized; `HEGEL_SOAK` (set by `tool parity --soak`) draws from
//! `HEGEL_SEED` with `HEGEL_CASES` cases and keeps failures in `HEGEL_DB`.

use std::env;

use hegel::generators as gs;
use hegel::{tuples, Generator, HealthCheck, Settings, TestCase};
use merge::{
    decode_group,
    protocol::{ContainerKind, Group},
    testkit::{Edit, History, Step},
};

fn setting(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

pub(crate) fn settings(cases: u64) -> Settings {
    let settings = Settings::new().suppress_health_check([
        HealthCheck::FilterTooMuch,
        HealthCheck::TooSlow,
        HealthCheck::TestCasesTooLarge,
        HealthCheck::LargeInitialTestCase,
    ]);
    if env::var_os("HEGEL_SOAK").is_some() {
        settings
            .test_cases(setting("HEGEL_CASES", 10_000))
            .seed(
                env::var("HEGEL_SEED")
                    .ok()
                    .and_then(|seed| seed.parse().ok()),
            )
            .derandomize(false)
            .database(env::var("HEGEL_DB").ok())
    } else {
        settings
            .test_cases(setting("HEGEL_CASES", cases))
            .derandomize(true)
            .database(None)
    }
}

/// A history drawn as a collection of steps, so the shrinker removes whole groups and edits.
type Drawn = (u8, u8, u8, u8, u8);

/// Three groups that close a tree cycle by concurrency alone: the first publishes a tree (value
/// 160) and places two nodes at its top, then two other authors who learned only it each move one
/// node under the other. Authoring refuses a cycle its author can see, so free draws reach a
/// concurrent one too rarely for the cycle law to be exercised.
const CYCLE: [(u8, u8, &[Drawn]); 3] = [
    (0, 0, &[(0, 0, 0, 0, 160), (1, 0, 0, 0, 0), (1, 0, 0, 0, 8)]),
    (1, 0, &[(1, 1, 2, 0, 0)]),
    (2, 0, &[(1, 1, 1, 1, 0)]),
];

/// A group's edits are drawn freely or as one publication retracted in its own group: a root-map
/// key assigned a tree (value 160) or a map (164) the group creates, then retracted. Free draws
/// reach that pair too rarely for the retraction-coverage law to be exercised. A drawn history
/// may open with the concurrent tree cycle.
pub(crate) fn steps(tc: &TestCase) -> Vec<Step> {
    let most = usize::try_from(setting("HEGEL_GROUPS", 16)).expect("a group bound");
    let cycle = tc.draw(gs::booleans());
    let opening = CYCLE
        .iter()
        .filter(|_| cycle)
        .map(|(author, peer, edits)| (*author, *peer, edits.to_vec()));
    let drawn = tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            hegel::one_of!(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                ))
                .min_size(1)
                .max_size(3),
                tuples!(gs::sampled_from(vec![160_u8, 164]), gs::integers::<u8>())
                    .map(|(value, key)| vec![(0, 0, key, 0, value), (0, 1, key, 0, 0)]),
            ),
        ))
        .min_size(1)
        .max_size(most),
    );
    opening
        .chain(drawn)
        .map(|(author, peer, edits)| {
            Step(
                author,
                peer,
                edits
                    .into_iter()
                    .map(|(target, action, a, b, value)| Edit(target, action, a, b, value))
                    .collect(),
            )
        })
        .collect()
}

/// The frames a drawn history authors into a field whose root is `root`, in authored order.
pub(crate) fn frames(tc: &TestCase, root: ContainerKind) -> Vec<Vec<u8>> {
    frames_in(tc, root, [0; 32])
}

/// The frames a drawn history authors into the field of canonical lineage `lineage`.
pub(crate) fn frames_in(tc: &TestCase, root: ContainerKind, lineage: [u8; 32]) -> Vec<Vec<u8>> {
    History::new(root)
        .scoped(lineage)
        .author(&steps(tc))
        .into_iter()
        .flatten()
        .collect()
}

/// The groups a drawn history authors into a field whose root is `root`, in authored order.
pub(crate) fn groups(tc: &TestCase, root: ContainerKind) -> Vec<Group> {
    frames(tc, root)
        .iter()
        .map(|frame| decode_group(frame).expect("an authored frame decodes"))
        .collect()
}

/// A delivery order as one sort key per group, so the shrinker deletes a group's key with it and
/// drives every key to zero, which is authored order.
pub(crate) fn order(tc: &TestCase, count: usize) -> Vec<usize> {
    let keys = tc.draw(
        gs::vecs(gs::integers::<u32>())
            .min_size(count)
            .max_size(count),
    );
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|index| (keys[*index], *index));
    order
}
