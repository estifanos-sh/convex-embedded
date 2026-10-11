/// The one schedule of waits before asking again what failed: a page the store refused, a
/// download, a connect. The first wait is 250 ms and each failure in a row doubles it, up to
/// 30 s; a success starts it over. A retry only asks again, so what it decides never depends on
/// how long it waited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Retry {
    failures: u32,
}

const FIRST_MS: u64 = 250;
const LONGEST_MS: u64 = 30_000;

impl Retry {
    /// Counts a failure, answering how long to wait before asking again.
    pub(crate) fn fail(&mut self) -> u64 {
        let wait = FIRST_MS
            .saturating_mul(1 << self.failures.min(16))
            .min(LONGEST_MS);
        self.failures = self.failures.saturating_add(1);
        wait
    }

    pub(crate) fn reset(&mut self) {
        self.failures = 0;
    }
}
