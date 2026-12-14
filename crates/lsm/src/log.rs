use std::sync::Arc;

use crate::Error;
use crate::cipher::TAG;
use crate::frame::{self, HEADER};
use crate::staged::Layer;

/// docs/spec/storage/lsm.yaml, Journaled
pub trait Journal: Send + Sync {
    /// docs/spec/storage/lsm.yaml, Journaled
    fn append(
        &self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        size: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Result<(), Error>;
    /// docs/spec/storage/lsm.yaml, Journaled
    fn sync(&self) -> Result<(), Error>;
    /// docs/spec/storage/lsm.yaml, Journaled
    fn order(&self) -> Result<(), Error>;
    /// docs/spec/storage/maintenance.md, Fenced
    fn draining(&self) -> bool;
    /// docs/spec/storage/lsm.yaml, Journaled
    fn replay(
        &self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<(), Error>;
    /// docs/spec/storage/lsm.yaml, Journaled
    fn retire(&self, store: &[u8; 16], sequence: u64);
}

/// docs/spec/storage/lsm.yaml, Journaled
#[derive(Clone, Copy, PartialEq, Eq)]
enum Synced {
    Owed,
    To(u64),
}

pub(crate) struct Log {
    journal: Arc<dyn Journal>,
    store: [u8; 16],
    end: u64,
    next: u64,
    /// docs/spec/storage/lsm.yaml, Journaled
    synced: Synced,
    /// docs/spec/storage/lsm.yaml, Journaled
    durable: u64,
}

impl Log {
    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) fn journaled(
        journal: &Arc<dyn Journal>,
        store: [u8; 16],
        (next, end, durable): (u64, u64, u64),
    ) -> Self {
        Self {
            journal: Arc::clone(journal),
            store,
            end,
            next,
            synced: Synced::To(0),
            durable,
        }
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) fn following(&self, first: u64) -> Self {
        Self::journaled(&self.journal, self.store, (first, 0, self.durable))
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) fn retire(&self, manifest: &crate::manifest::Manifest) {
        self.journal.retire(
            &self.store,
            manifest.frozen.map_or(manifest.first, |(_, first)| first),
        );
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) const fn spanned(size: usize) -> usize {
        HEADER + size + TAG
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) fn append(&mut self, ops: &Layer, size: usize, durable: bool) -> Result<(), Error> {
        let mut encode = |out: &mut Vec<u8>| {
            for op in ops.ops() {
                if let Some(second) = frame::head(out, op) {
                    out.extend_from_slice(second);
                }
            }
        };
        self.journal
            .append(&self.store, self.next, self.durable, size, &mut encode)?;
        self.end += Self::spanned(size) as u64;
        self.next += 1;
        if durable {
            self.sync()?;
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) fn order(&self) -> Result<(), Error> {
        self.journal.order().map_err(|_| Error::Indeterminate)
    }

    /// docs/spec/storage/maintenance.md, Fenced
    pub(crate) fn draining(&self) -> bool {
        self.journal.draining()
    }

    /// docs/spec/storage/close.md, Steps
    pub(crate) fn empty(&mut self) {
        self.journal.retire(&self.store, self.next);
        self.end = 0;
        self.synced = Synced::To(0);
    }

    pub(crate) fn sync(&mut self) -> Result<(), Error> {
        if self.synced == Synced::To(self.end) {
            return Ok(());
        }
        self.journal.sync().map_err(|_| Error::Indeterminate)?;
        self.synced = Synced::To(self.end);
        self.durable = self.next;
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) fn inherit(&mut self, earlier: &Self) {
        if earlier.synced != Synced::To(earlier.end) {
            self.synced = Synced::Owed;
        }
    }

    /// docs/spec/storage/lsm.yaml, Journaled
    pub(crate) const fn owe(&mut self) {
        self.synced = Synced::Owed;
    }

    pub(crate) fn next(&self) -> u64 {
        self.next
    }

    pub(crate) fn size(&self) -> u64 {
        self.end
    }
}
