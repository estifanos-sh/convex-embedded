use crate::store::receivers::scoped;
use crate::store::{Account, StorageError, Tally};
use crate::types::{Admit, RunFinish, RunFinished, RunRow, RunStart, RunStarted, RunWrite};

scoped! {
    Run
}

impl Run<'_> {
    pub fn start(&self, start: RunStart) -> Result<RunStarted, StorageError> {
        self.store.read(|txn| txn.run_start(start))
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/sync/reclaim.yaml, Fresh
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn acked(&self) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| txn.run_acked())
    }

    pub fn read(&self, table: &str, id: &str) -> Result<Option<RunRow>, StorageError> {
        self.store.read(|txn| txn.run_read(table, id))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub fn get(
        &self,
        table: &str,
        id: &str,
        tally: &mut Tally,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(read) = self.read(table, id)? else {
            return Ok(None);
        };
        tally.read(Account::Handler, 1, read.size)?;
        Ok(Some(read.row))
    }

    /// docs/spec/runtime/limits/transactions.yaml, Predicted
    pub fn write(
        &self,
        write: &RunWrite,
        audience: Option<&str>,
        value: &[u8],
        admit: &mut Admit<'_>,
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.run_write(write, audience, value, admit))
    }

    pub fn overlay(&self, table: &str) -> Result<crate::types::Overlay, StorageError> {
        self.store.read(|txn| txn.run_overlay(table))
    }

    /// docs/spec/sync/keys.yaml, Owed, Moved
    pub fn changed(&self, table: &str) -> Result<Vec<crate::types::Touched>, StorageError> {
        self.store.read(|txn| txn.run_changed(table))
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
