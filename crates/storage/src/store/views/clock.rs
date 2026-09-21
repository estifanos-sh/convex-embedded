use super::scoped;
use super::Scope;
use crate::store::{wall_ms, StorageError};

scoped! { Clock }

impl Clock<'_> {
    pub fn read(&self) -> Result<f64, StorageError> {
        self.scope.run(|txn| {
            let wall = wall_ms()?;
            Ok(txn.store().clock.lock().now(wall))
        })
    }
}
