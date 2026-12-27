use crate::store::StorageError;
use crate::store::receivers::Lifecycle;

impl<At> Lifecycle<'_, At> {
    pub fn clock(&self, now: value::Time) {
        self.store.clock.lock().reading = now;
    }

    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn commit_clock(&self) -> Result<i64, StorageError> {
        self.store.snapshot(|txn| txn.commit_ts_floor())
    }
}
