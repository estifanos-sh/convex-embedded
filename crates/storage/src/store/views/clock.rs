use super::scoped;
use crate::store::{wall_ms, StorageError};

scoped! { Clock }

impl Clock<'_> {
    /// The store's clock, read under its own lock alone, never the store's: a caller on the
    /// application's thread never waits behind a job or a maintenance step.
    pub fn read(&self) -> Result<f64, StorageError> {
        let wall = wall_ms()?;
        Ok(self.store.clock.lock().now(wall))
    }
}
