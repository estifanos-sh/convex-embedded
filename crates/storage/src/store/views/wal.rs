use super::Scope;
use crate::store::{Ordering, StorageError};

#[derive(Clone, Copy)]
pub struct Wal<'a> {
    pub(super) scope: Scope<'a>,
}

impl Wal<'_> {
    pub fn write(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.wal_write()?;
            txn.store()
                .wal_checkpoint_due
                .store(false, Ordering::Release);
            Ok(())
        })
    }

    /// Frames appended to the WAL since its last reset.
    pub fn frames(&self) -> Result<u64, StorageError> {
        self.scope.run(|txn| txn.driver.wal_frames())
    }

    /// Whether the last commit left the WAL past [`crate::WAL_CHECKPOINT_FRAMES`]. Lock-free, so a
    /// host whose commit fast path returns only a sequence can still read the store's demand.
    #[must_use]
    pub fn checkpoint_due(&self) -> bool {
        self.scope
            .run(|txn| txn.store().wal_checkpoint_due.load(Ordering::Acquire))
    }
}
