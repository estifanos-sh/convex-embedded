//! docs/spec/principles.yaml, Events

use std::time::Duration;

use value::Clocks;

#[derive(Debug, Default)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    pub fn wait(&mut self) -> Duration {
        let doubled = Clocks::FIRST_MS.saturating_mul(1_u64 << self.failures.min(30));
        self.failures = self.failures.saturating_add(1);
        let wait = doubled.min(Clocks::LONGEST_MS);
        let mut bits = [0u8; 8];
        let draw = getrandom04::fill(&mut bits).map_or(wait / 2, |()| {
            u64::from_le_bytes(bits) % wait.saturating_add(1)
        });
        Duration::from_millis(wait / 2 + draw)
    }

    pub const fn served(&mut self) {
        self.failures = 0;
    }
}
