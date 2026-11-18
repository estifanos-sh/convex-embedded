//! The relay socket's reconnect wait, Convex's (convex-js `WebSocketManager`, `nextBackoff`): the
//! one clock a relay socket keeps, run only while the network is up and the relay out of reach
//! (`docs/spec/principles.yaml`, Events). Its owner, which holds the socket, asks it for the wait
//! after a socket that reached the relay closed.

use std::time::Duration;

use value::Clocks;

#[derive(Debug, Default)]
pub struct Backoff {
    /// Relay sockets in a row that reached the handshake and closed before the relay served them
    /// a frame, which double the wait as Convex's failures do.
    failures: u32,
}

impl Backoff {
    /// The wait before the next dial: the first wait doubled for each failure in a row up to the
    /// longest, jittered by up to half either way.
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

    /// The relay served the socket a frame: the next wait starts from the first again.
    pub const fn served(&mut self) {
        self.failures = 0;
    }
}
