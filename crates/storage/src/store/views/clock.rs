use super::Scope;
use crate::store::{lock, wall_ms, StorageError};

#[derive(Clone, Copy)]
pub struct Clock<'a> {
    pub(super) scope: Scope<'a>,
}

impl Clock<'_> {
    pub fn read(&self) -> Result<f64, StorageError> {
        self.scope.run(|txn| {
            let wall = wall_ms()?;
            Ok(lock(&txn.store().clock).now(wall))
        })
    }
}
