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

    /// The timestamp a run reads at, on the clock `db.vars.commitTs` uses: the newest commit
    /// timestamp the store has allocated or seen the deployment answer at. Every row the store
    /// holds carries one at or below it, and every commit after it allocates one past it.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn commit(&self) -> Result<i64, StorageError> {
        self.store.snapshot(|txn| txn.commit_ts_floor())
    }
}
