use super::scoped;
use crate::store::StorageError;
use crate::types::{
    RunFinish, RunFinished, RunRoom, RunRow, RunStart, RunStarted, RunWrite, RunWritten,
};

scoped! {
    /// A mutation's run, the handler port: `start` takes the gate on the core's thread,
    /// `read` and `write` answer on that thread from the store and what
    /// the run staged, and `finish` commits it and ends its hold (`store/run.rs`).
    Run
}

impl Run<'_> {
    pub fn start(&self, start: RunStart) -> Result<RunStarted, StorageError> {
        self.store.read(|txn| txn.run_start(start))
    }

    pub fn read(
        &self,
        table: &str,
        id: &str,
        tracked: bool,
    ) -> Result<Option<RunRow>, StorageError> {
        self.store.read(|txn| txn.run_read(table, id, tracked))
    }

    /// Stages `write`, its value encoded as `value`, unless it costs more than `room` leaves.
    pub fn write(
        &self,
        write: &RunWrite,
        room: RunRoom,
        value: &[u8],
    ) -> Result<RunWritten, StorageError> {
        self.store.read(|txn| txn.run_write(write, room, value))
    }

    /// Records `id`, handed out for hosted id `convex_id` of `table`, as a pull records one for a
    /// row the device does not hold yet: the row adopts it when it arrives, and a push binds it.
    pub fn alias(&self, table: &str, id: &str, convex_id: &str) -> Result<(), StorageError> {
        self.store.read(|txn| txn.run_alias(table, id, convex_id))
    }

    /// The rows the run staged of `table`, and the ids it deleted.
    pub fn overlay(&self, table: &str) -> Result<crate::types::Overlay, StorageError> {
        self.store.read(|txn| txn.run_overlay(table))
    }

    /// The rows the run adds to `table` less the stored rows it deletes from it.
    pub fn delta(&self, table: &str) -> Result<i64, StorageError> {
        self.store.read(|txn| txn.run_delta(table))
    }

    /// A point the run can roll back to, as a nested mutation's failure rolls back its writes.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn mark(&self) -> Result<u32, StorageError> {
        self.store.read(|txn| txn.run_mark())
    }

    /// Forgets the point `mark` named once no enclosing call can roll back to one: what the run
    /// staged since is final.
    pub fn release(&self, mark: u32) -> Result<(), StorageError> {
        self.store.read(|txn| txn.run_release(mark))
    }

    pub fn rewind(&self, mark: u32) -> Result<(), StorageError> {
        self.store.read(|txn| txn.run_rewind(mark))
    }

    pub fn finish(&self, finish: RunFinish) -> Result<RunFinished, StorageError> {
        self.store.read(|txn| txn.run_finish(finish))
    }
}
