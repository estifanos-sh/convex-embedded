use value::Backoff;

/// The one schedule of waits before asking again what failed: a page the store refused, a
/// download, a connect. It is Convex's reconnect schedule (`WebSocketManager.nextBackoff` for a
/// close it cannot classify), declared once with the TypeScript `Retry` (`value::Backoff`): the
/// first wait doubles with each failure in a row up to the longest, then is jittered by up to half
/// either way; a success starts it over. A retry only asks again, so what it decides never
/// depends on how long it waited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Retry {
    failures: u32,
}

impl Retry {
    /// Counts a failure, answering how long to wait before asking again.
    pub(crate) fn fail(&mut self) -> u64 {
        let wait = Backoff::FIRST_MS
            .saturating_mul(1 << self.failures.min(30))
            .min(Backoff::LONGEST_MS);
        self.failures = self.failures.saturating_add(1);
        // An entropy source that fails leaves the wait unjittered.
        let draw = getrandom04::u64().unwrap_or(1 << 63);
        let spread = (u128::from(wait) * u128::from(draw)) >> 64;
        wait / 2 + u64::try_from(spread).unwrap_or(wait)
    }

    pub(crate) fn reset(&mut self) {
        self.failures = 0;
    }
}
