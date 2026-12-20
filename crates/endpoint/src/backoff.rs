//! docs/spec/principles.yaml, Events

use std::time::Duration;

use value::Clocks;

#[derive(Debug, Default)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// docs/spec/principles.yaml, Events; docs/spec/sync/peers.yaml, Relayed
    pub fn wait(&mut self, draw: u64) -> Duration {
        let doubled = Clocks::FIRST_MS.saturating_mul(1_u64 << self.failures.min(30));
        self.failures = self.failures.saturating_add(1);
        let wait = doubled.min(Clocks::LONGEST_MS);
        Duration::from_millis(wait / 2 + draw % wait.saturating_add(1))
    }

    pub const fn served(&mut self) {
        self.failures = 0;
    }
}
