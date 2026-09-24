use super::scoped;
use crate::store::{wall_ms, StorageError};

scoped! { Clock }

impl Clock<'_> {
    pub fn read(&self) -> Result<f64, StorageError> {
        self.store.read(|txn| {
            let wall = wall_ms()?;
            Ok(txn.store().clock.lock().now(wall))
        })
    }
}
