use std::sync::Arc;

use crate::Error;
use crate::cipher::TAG;
use crate::frame::{self, HEADER};
use crate::staged::Layer;

/// Where an engine's commits lie when a file the engine does not own holds them: the store's
/// outbox, whose frames each carry one commit's batch beside the calls it committed
/// (docs/spec/storage/outbox.md, Batch). The engine names each batch by its sequence and the
/// first sequence no completed sync covered, and the journal seals it.
pub trait Journal: Send + Sync {
    /// Appends the batch `sequence` of store `store`, recording `synced`, its payload the `size`
    /// bytes `encode` appends to the buffer it is handed, so the batch is encoded once, into the
    /// journal's own frame: one frame, with whatever the journal staged for the same commit. A
    /// failed write answers `Withdrawn` once what it laid is cut, and a failed cut
    /// `Indeterminate`.
    fn append(
        &self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        size: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Result<(), Error>;
    /// Makes every batch appended so far durable.
    fn sync(&self) -> Result<(), Error>;
    /// Orders every batch appended so far before every later write, on any file.
    fn order(&self) -> Result<(), Error>;
    /// Hands each batch of `store` from sequence `from` on to `apply`, in the order appended:
    /// its sequence, synced mark and payload. The journal reads no frame past its torn tail
    /// (docs/spec/storage/outbox.md, Tail), and refuses, corrupt, a replay rot it passed may have
    /// taken a batch of (docs/spec/storage/outbox.md, Rot).
    fn replay(
        &self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<(), Error>;
    /// No batch of `store` below `sequence` is replayed again: a fold made it durable in a
    /// segment a published manifest names (docs/spec/storage/outbox.md, Recycled).
    fn retire(&self, store: &[u8; 16], sequence: u64);
}

/// One generation of the commit log: a span of the journal's batches, not a file. The journal
/// cuts what follows its last whole frame and seals each batch (docs/spec/storage/outbox.md, Tail
/// and Cut), so a log holds only where its next batch goes and what a sync covered.
/// docs/spec/storage/durability.md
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
    /// The end the log was last synced to: a sync with nothing past it has nothing to make
    /// durable, so every fence after one sync, until the next commit, is answered by it. Nothing
    /// while an earlier log's writes are owed a sync ([`Self::inherit`]).
    synced: Synced,
    /// The sequence of the first frame no completed sync covered, which every frame records.
    durable: u64,
}

impl Log {
    /// The log of store `store` whose frames `journal` keeps: its next frame, the bytes its
    /// frames since its first already take, and the first frame no sync is known to cover.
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

    /// The next generation's log, its first frame `first`.
    pub(crate) fn following(&self, first: u64) -> Self {
        Self::journaled(&self.journal, self.store, (first, 0, self.durable))
    }

    /// Lets the journal drop every batch `manifest` no longer replays: those below its frozen
    /// log's first frame, or its live log's when no fold is under way.
    pub(crate) fn retire(&self, manifest: &crate::manifest::Manifest) {
        self.journal.retire(
            &self.store,
            manifest.frozen.map_or(manifest.first, |(_, first)| first),
        );
    }

    /// The bytes a frame of `size` payload bytes takes, its header and tag beside it.
    pub(crate) const fn spanned(size: usize) -> usize {
        HEADER + size + TAG
    }

    /// Appends `ops`, whose payload is `size` bytes, as one batch. A failed write answers
    /// `Withdrawn` once its frame is cut, and a failed sync or cut `Indeterminate`. The log keeps
    /// no buffer of its own: one kept from one commit to the next would hold the largest commit's
    /// bytes resident.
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

    /// Orders the log's writes before every later write, as a freeze needs before a manifest
    /// names the next log; only a fence's [`Self::sync`] makes them durable.
    pub(crate) fn order(&self) -> Result<(), Error> {
        self.journal.order().map_err(|_| Error::Indeterminate)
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

    /// Owes this log's next sync for `earlier`'s writes no sync covered. A freeze only orders the
    /// log it retires: on Apple that is `F_BARRIERFSYNC`, which the next full sync of any file
    /// makes durable, and a fold may retire that log before a fence, so the fence that follows
    /// syncs this one even when nothing was appended to it.
    pub(crate) fn inherit(&mut self, earlier: &Self) {
        if earlier.synced != Synced::To(earlier.end) {
            self.synced = Synced::Owed;
        }
    }

    /// Owes the next sync for writes no sync of this log covers, made on other files.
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
