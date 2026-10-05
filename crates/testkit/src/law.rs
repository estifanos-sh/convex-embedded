use std::env;

use hegel::{HealthCheck, Phase, Settings};

fn setting(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Hegel settings for a law: derandomized at `cases` in the lane; `HEGEL_SOAK` (set by
/// `tool laws --long`) draws from `HEGEL_SEED` with `HEGEL_CASES` cases and keeps failures in
/// `HEGEL_DB`.
#[must_use]
pub fn settings(cases: u64) -> Settings {
    let settings = Settings::new().suppress_health_check([
        HealthCheck::FilterTooMuch,
        HealthCheck::TooSlow,
        HealthCheck::TestCasesTooLarge,
        HealthCheck::LargeInitialTestCase,
    ]);
    if env::var_os("HEGEL_SOAK").is_some() {
        return settings
            .test_cases(setting("HEGEL_CASES", 10_000))
            .seed(
                env::var("HEGEL_SEED")
                    .ok()
                    .and_then(|seed| seed.parse().ok()),
            )
            .derandomize(false)
            .database(env::var("HEGEL_DB").ok());
    }
    let settings = settings
        .test_cases(setting("HEGEL_CASES", cases))
        .derandomize(true)
        .database(None);
    // A mutant needs a witness, not a minimal one: shrinking a failing drawn history can outlast
    // the mutant's timeout and report a caught mutant as timed out.
    if env::var("NEXTEST_PROFILE").is_ok_and(|profile| profile.starts_with("mutants")) {
        settings.phases([
            Phase::Explicit,
            Phase::Reuse,
            Phase::Generate,
            Phase::Target,
        ])
    } else {
        settings
    }
}
