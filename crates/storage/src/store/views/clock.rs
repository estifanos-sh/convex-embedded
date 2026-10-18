use super::scoped;
use crate::store::StorageError;

scoped! { Clock }

impl Clock<'_> {
    /// Creation times share the host's latest reading and the store's recovered ordering floor.
    pub fn read(&self) -> f64 {
        self.store.clock.lock().next()
    }

    pub fn write(&self, now: value::Time) {
        self.store.clock.lock().reading = now;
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
