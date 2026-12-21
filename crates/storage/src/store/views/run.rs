use super::scoped;
use crate::store::StorageError;
use crate::types::{
    RunFinish, RunFinished, RunRoom, RunRow, RunStart, RunStarted, RunWrite, RunWritten,
};

scoped! {
    Run
}

impl Run<'_> {
    pub fn start(&self, start: RunStart) -> Result<RunStarted, StorageError> {
        self.store.read(|txn| txn.run_start(start))
    }

    pub fn read(&self, table: &str, id: &str) -> Result<Option<RunRow>, StorageError> {
        self.store.read(|txn| txn.run_read(table, id))
    }

    pub fn write(
        &self,
        write: &RunWrite,
        room: RunRoom,
        value: &[u8],
    ) -> Result<RunWritten, StorageError> {
        self.store.read(|txn| txn.run_write(write, room, value))
    }

    pub fn overlay(&self, table: &str) -> Result<crate::types::Overlay, StorageError> {
        self.store.read(|txn| txn.run_overlay(table))
    }

    pub fn delta(&self, table: &str) -> Result<i64, StorageError> {
        self.store.read(|txn| txn.run_delta(table))
    }

    #[must_use]
    pub fn minted(&self, table: &str, id: &str) -> bool {
        self.store.read(|txn| txn.run_minted(table, id))
    }

    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn mark(&self) -> Result<u32, StorageError> {
        self.store.read(|txn| txn.run_mark())
    }

    pub fn release(&self, mark: u32) -> Result<(), StorageError> {
        self.store.read(|txn| txn.run_release(mark))
    }

    pub fn rewind(&self, mark: u32) -> Result<(), StorageError> {
        self.store.read(|txn| txn.run_rewind(mark))
    }

    pub fn finish(&self, finish: RunFinish) -> Result<RunFinished, StorageError> {
        self.projected(finish, None)
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub fn projected(
        &self,
        finish: RunFinish,
        project: Option<(&mut crate::room::Projector<'_>, &crate::room::Audience<'_>)>,
    ) -> Result<RunFinished, StorageError> {
        self.store.read(|txn| txn.run_finish(finish, project))
    }
}
