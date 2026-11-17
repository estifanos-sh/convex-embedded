use std::time::{Instant, SystemTime, UNIX_EPOCH};

use binding::Failure;
use kernel::Time;

pub(crate) struct Clock {
    start: Instant,
    pub(crate) last: Time,
}

impl Clock {
    pub(crate) fn open() -> Result<(Self, [u8; 32]), Failure> {
        let mut seed = [0; 32];
        getrandom04::fill(&mut seed).map_err(|_| entropy())?;
        let mut clock = Self {
            start: Instant::now(),
            last: Time::ZERO,
        };
        clock.read()?;
        Ok((clock, seed))
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the mobile host samples time as input; the core never reads a system clock"
    )]
    pub(crate) fn read(&mut self) -> Result<Time, Failure> {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid())?;
        let now = Time::decode(
            self.start.elapsed().as_secs_f64() * 1_000.0,
            wall.as_secs_f64() * 1_000.0,
        )
        .ok_or_else(invalid)?;
        self.last = now;
        Ok(now)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid() -> Failure {
    storage::StorageError::Clock.into()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn entropy() -> Failure {
    Failure::coded(
        "EMBEDDED_STORAGE",
        "the mobile host could not read system entropy",
    )
}
