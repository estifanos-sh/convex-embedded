use std::time::{SystemTime, UNIX_EPOCH};

use storage::StorageError;
use value::Time;

pub(crate) struct Inputs {
    pub(crate) entropy: [u8; 32],
    pub(crate) now: Time,
}

impl Inputs {
    #[expect(
        clippy::disallowed_methods,
        reason = "the harness supplies its host clock and entropy to the store"
    )]
    pub(crate) fn open() -> Result<Self, StorageError> {
        let mut entropy = [0; 32];
        getrandom04::fill(&mut entropy).map_err(|_| unavailable())?;
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| StorageError::Clock)?;
        let now = Time::decode(0.0, wall.as_secs_f64() * 1_000.0).ok_or(StorageError::Clock)?;
        Ok(Self { entropy, now })
    }
}

#[cold]
#[inline(never)]
fn unavailable() -> StorageError {
    StorageError::Unsatisfiable("the harness could not read system entropy".to_owned())
}
