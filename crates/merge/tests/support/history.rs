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
use hegel::{tuples, HealthCheck, Settings, TestCase};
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
pub(crate) fn steps(tc: &TestCase) -> Vec<Step> {
    let most = usize::try_from(setting("HEGEL_GROUPS", 16)).expect("a group bound");
    tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
            ))
            .min_size(1)
            .max_size(3),
        ))
        .min_size(1)
        .max_size(most),
    )
    .into_iter()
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
    History::new(root)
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
