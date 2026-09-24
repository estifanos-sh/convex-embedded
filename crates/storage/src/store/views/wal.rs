use super::scoped;
use crate::store::{Ordering, StorageError};

scoped! { Wal }

/// What one bounded WAL write did: the frames it backfilled, and the frames still in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalWrite {
    pub frames: u64,
    pub remaining: u64,
}

impl Wal<'_> {
    pub fn fence_write(&self) -> Result<(), StorageError> {
        self.store.read(|txn| {
            if txn.store().path_key.starts_with(":memory:") {
                return Err(StorageError::Unsatisfiable(
                    "temporary in-memory storage cannot provide a durability fence".into(),
                ));
            }
            txn.driver.wal_fence_write()
        })
    }

    pub fn write(&self) -> Result<(), StorageError> {
        self.store.read(Self::truncated)
    }

    fn truncated(txn: &crate::store::txn::Txn<'_>) -> Result<(), StorageError> {
        txn.driver.wal_write()?;
        let store = txn.store();
        store.wal_backfilled.store(0, Ordering::Release);
        store.wal_checkpoint_due.store(false, Ordering::Release);
        Ok(())
    }

    /// One bounded step of [`Self::write`]: backfills at most `frames` WAL frames into the
    /// database file, and truncates the log once every frame is backfilled.
    ///
    /// A full checkpoint of a log past [`crate::WAL_CHECKPOINT_FRAMES`] is one store job that
    /// writes every frame back; every author call queued behind it waits for all of it. A host
    /// runs these steps as separate jobs so queued work interleaves between them.
    pub fn write_bounded(&self, frames: u64) -> Result<WalWrite, StorageError> {
        self.store.read(|txn| {
            let backfilled = &txn.store().wal_backfilled;
            let through = backfilled
                .load(Ordering::Acquire)
                .saturating_add(frames.max(1));
            let (written, total, max_frame) = txn.driver.wal_backfill(through)?;
            backfilled.store(total, Ordering::Release);
            if total < max_frame {
                return Ok(WalWrite {
                    frames: written,
                    remaining: max_frame - total,
                });
            }
            Self::truncated(txn)?;
            Ok(WalWrite {
                frames: written,
                remaining: 0,
            })
        })
    }

    /// Whether the last commit left the WAL past [`crate::WAL_CHECKPOINT_FRAMES`]. Lock-free, so a
    /// host whose commit fast path returns only a sequence can still read the store's demand.
    #[must_use]
    pub fn checkpoint_due(&self) -> bool {
        self.store
            .read(|txn| txn.store().wal_checkpoint_due.load(Ordering::Acquire))
    }
}
