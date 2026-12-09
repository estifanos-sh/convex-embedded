//! Keys a commit reads again and again and rarely writes: a queue's front, a count, a table's
//! deployment number, the deployment's epoch (Principle 7: a commit reads what it needs once).
//! Each is read through [`Keys::kept`], which answers the store's committed value from memory
//! once it read it, so a key the store never wrote costs one read in the store's life rather than
//! one in each commit.
//!
//! What a locked transaction reads, and what it writes to a key held here, is staged in the key's
//! slot until it commits, into a buffer the commit swaps with the committed one, so a commit
//! writing a held key allocates nothing; a rollback takes it back with the transaction, and a
//! savepoint's takes back what an undo entry recorded at the first write of each key since the
//! savepoint (docs/spec/storage/durability.md, Savepoint), one a key for each open savepoint,
//! so memory never answers a value no commit left. Every write and deletion goes through
//! [`Keys`], which stages each one of a key held here; a range deleted stages each held key it
//! covers as absent; a snapshot's keyspaces stage nothing, since no commit takes what they wrote.
//! A key never read through [`Keys::kept`] is not held. A snapshot read answers from memory, and
//! holds what it read, only while no locked transaction began since before its pin, and while it
//! staged nothing: a locked transaction that began may have committed a value later than the
//! version the snapshot pinned, or written the key without memory knowing it, and what a snapshot
//! staged it reads back as its own, though no commit takes it.

use rustc_hash::FxHashMap;

use super::Keys;
use super::key::Spelled;
use crate::error::StorageError;

/// How a [`Keys`] reads what memory holds: under the store's lock, in the transaction a commit
/// takes, or in a pinned version, with the stamp memory had when it was pinned while no locked
/// transaction was open.
#[derive(Clone, Copy)]
pub(crate) enum Reads {
    Locked,
    Pinned(Option<u64>),
}

/// Where the transaction in flight stood at a savepoint.
pub(crate) struct Mark {
    id: u64,
    undo: usize,
}

/// A value, its buffer kept while absent so the next write reuses it.
#[derive(Debug, Default)]
struct Value {
    present: bool,
    bytes: Vec<u8>,
}

impl Value {
    fn get(&self) -> Option<Vec<u8>> {
        self.present.then(|| self.bytes.clone())
    }

    fn view(&self) -> Option<&[u8]> {
        self.present.then_some(self.bytes.as_slice())
    }

    fn set(&mut self, value: Option<&[u8]>) {
        self.bytes.clear();
        self.present = value.is_some();
        if let Some(value) = value {
            self.bytes.extend_from_slice(value);
        }
    }
}

/// One key held here.
#[derive(Debug, Default)]
struct Slot {
    /// Whether `committed` is the store's committed value: not yet for a key the transaction in
    /// flight read first, nor after that transaction rolled back.
    known: bool,
    committed: Value,
    /// Whether the transaction in flight staged `next`.
    staged: bool,
    next: Value,
    /// The savepoint whose undo entries hold its value before it.
    undone: Option<u64>,
}

/// What a savepoint's rollback restores of one slot.
#[derive(Debug)]
struct Undo {
    slot: usize,
    staged: bool,
    next: Option<Vec<u8>>,
    undone: Option<u64>,
}

/// The keys read through [`Keys::kept`], each a slot.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    at: FxHashMap<Vec<u8>, usize>,
    slots: Vec<Slot>,
    /// The slots the transaction in flight staged.
    touched: Vec<usize>,
    undo: Vec<Undo>,
    /// The savepoints open in the transaction in flight, innermost last, each with where its
    /// undo entries start.
    marks: Vec<(u64, usize)>,
    /// The last savepoint's id.
    last: u64,
    locked: Locked,
}

/// docs/spec/storage/durability.md, Savepoint: whether a locked transaction is open, and the
/// stamp that moves as each begins and ends.
#[derive(Debug, Clone, Copy)]
enum Locked {
    Shut(u64),
    Open(u64),
}

impl Default for Locked {
    fn default() -> Self {
        Self::Shut(0)
    }
}

impl Kept {
    /// The value `key` holds in the transaction in flight, when memory knows it.
    fn locked(&self, key: &[u8]) -> Option<&Value> {
        let slot = self.slots.get(*self.at.get(key)?)?;
        if slot.staged {
            Some(&slot.next)
        } else {
            slot.known.then_some(&slot.committed)
        }
    }

    /// The value `key` holds in the version a snapshot pinned under `stamp`, when memory knows it:
    /// only while no locked transaction began since.
    fn pinned(&self, key: &[u8], stamp: Option<u64>) -> Option<&Value> {
        if stamp.is_none() || self.stamp() != stamp {
            return None;
        }
        let slot = self.slots.get(*self.at.get(key)?)?;
        slot.known.then_some(&slot.committed)
    }

    fn slot(&mut self, key: &[u8]) -> usize {
        if let Some(&at) = self.at.get(key) {
            return at;
        }
        let at = self.slots.len();
        self.slots.push(Slot::default());
        self.at.insert(key.to_vec(), at);
        at
    }

    /// Stages `value` for the key in `slot`, recording what a savepoint open since its last
    /// record takes back.
    fn stage_at(&mut self, at: usize, value: Option<&[u8]>) {
        let Some(slot) = self.slots.get_mut(at) else {
            return;
        };
        if let Some(&(id, _)) = self.marks.last()
            && slot.undone != Some(id)
        {
            self.undo.push(Undo {
                slot: at,
                staged: slot.staged,
                next: slot.staged.then(|| slot.next.get()).flatten(),
                undone: slot.undone,
            });
            slot.undone = Some(id);
        }
        if !slot.staged {
            slot.staged = true;
            self.touched.push(at);
        }
        slot.next.set(value);
    }

    /// Stages what the transaction in flight wrote to `key`, once memory holds it.
    pub(super) fn write(&mut self, key: &[u8], value: Option<&[u8]>) {
        if let Some(&at) = self.at.get(key) {
            self.stage_at(at, value);
        }
    }

    /// Stages each held key in `[lower, upper)` as absent: the transaction in flight deleted it.
    fn range(&mut self, lower: &[u8], upper: &[u8]) {
        let covered: Vec<usize> = self
            .at
            .iter()
            .filter(|(key, _)| lower <= key.as_slice() && key.as_slice() < upper)
            .map(|(_, at)| *at)
            .collect();
        for at in covered {
            self.stage_at(at, None);
        }
    }

    /// A locked transaction began.
    pub(crate) const fn begin(&mut self) {
        self.locked = match self.locked {
            Locked::Shut(stamp) | Locked::Open(stamp) => Locked::Open(stamp + 1),
        };
    }

    fn end(&mut self) {
        self.undo.clear();
        self.marks.clear();
        if let Locked::Open(stamp) = self.locked {
            self.locked = Locked::Shut(stamp + 1);
        }
    }

    /// The stamp a snapshot pinned now reads under, while no locked transaction is open.
    pub(crate) const fn stamp(&self) -> Option<u64> {
        match self.locked {
            Locked::Shut(stamp) => Some(stamp),
            Locked::Open(_) => None,
        }
    }

    /// The transaction in flight committed.
    pub(crate) fn commit(&mut self) {
        for at in self.touched.drain(..) {
            if let Some(slot) = self.slots.get_mut(at)
                && std::mem::take(&mut slot.staged)
            {
                std::mem::swap(&mut slot.committed, &mut slot.next);
                slot.known = true;
                slot.undone = None;
            }
        }
        self.end();
    }

    pub(crate) fn mark(&mut self) -> Mark {
        self.last += 1;
        self.marks.push((self.last, self.undo.len()));
        Mark {
            id: self.last,
            undo: self.undo.len(),
        }
    }

    fn close(&mut self, mark: &Mark) {
        if let Some(at) = self.marks.iter().rposition(|(id, _)| *id == mark.id) {
            self.marks.remove(at);
        }
    }

    /// The savepoint `mark` was taken at closed, what it staged kept: its undo entries become the
    /// enclosing savepoint's, but for a key that savepoint already recorded, so each key holds at
    /// most one undo entry for each open savepoint.
    pub(crate) fn release(&mut self, mark: &Mark) {
        self.close(mark);
        let outer = self.marks.last().map(|(id, _)| *id);
        let from = mark.undo.min(self.undo.len());
        let mut kept = from;
        for at in from..self.undo.len() {
            let Some(undo) = self.undo.get(at) else {
                break;
            };
            let (slot, recorded) = (undo.slot, outer.is_some() && undo.undone != outer);
            if let Some(slot) = self.slots.get_mut(slot) {
                slot.undone = outer;
            }
            if recorded {
                self.undo.swap(kept, at);
                kept += 1;
            }
        }
        self.undo.truncate(kept);
    }

    /// A savepoint took back what the transaction in flight did since `mark`.
    pub(crate) fn rollback_to(&mut self, mark: &Mark) {
        let from = mark.undo.min(self.undo.len());
        for undo in self.undo.drain(from..).rev() {
            if let Some(slot) = self.slots.get_mut(undo.slot) {
                slot.staged = undo.staged;
                slot.next.set(undo.next.as_deref());
                if !undo.staged {
                    slot.next.present = false;
                }
                slot.undone = undo.undone;
            }
        }
        self.close(mark);
    }

    /// The transaction in flight is gone.
    pub(crate) fn rollback(&mut self) {
        for at in self.touched.drain(..) {
            if let Some(slot) = self.slots.get_mut(at) {
                slot.staged = false;
                slot.undone = None;
            }
        }
        self.end();
    }
}

impl Keys<'_> {
    /// Stages what this transaction wrote to `key`, once memory holds it and a commit may take it.
    pub(super) fn kept_write(&self, key: &[u8], value: Option<&[u8]>) {
        if matches!(self.reads, Reads::Locked) {
            self.kept.lock().write(key, value);
        }
    }

    /// Stages each held key in `[lower, upper)` as absent, as [`Self::kept_write`] does.
    pub(super) fn kept_range(&self, lower: &[u8], upper: &[u8]) {
        if matches!(self.reads, Reads::Locked) {
            self.kept.lock().range(lower, upper);
        }
    }

    /// The value `key` holds, read from the store once and from memory after.
    pub(crate) fn kept<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = key.into();
        let value = self.kept_spelled(key.as_bytes());
        self.done(key);
        value
    }

    /// [`Self::kept`] handed to `visit` where memory holds it, copying nothing once it is read.
    pub(crate) fn kept_with<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<(), StorageError> {
        let key = key.into();
        let held = {
            let kept = self.kept.lock();
            let held = match self.reads {
                Reads::Locked => kept.locked(key.as_bytes()),
                Reads::Pinned(stamp) if !self.txn.staged() => kept.pinned(key.as_bytes(), stamp),
                Reads::Pinned(_) => None,
            };
            held.map(|value| visit(value.view())).is_some()
        };
        if held {
            self.done(key);
            return Ok(());
        }
        let value = self.kept_spelled(key.as_bytes());
        self.done(key);
        visit(value?.as_deref());
        Ok(())
    }

    fn kept_spelled(&self, key: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        let reads = match self.reads {
            Reads::Pinned(_) if self.txn.staged() => Reads::Pinned(None),
            reads => reads,
        };
        {
            let kept = self.kept.lock();
            let held = match reads {
                Reads::Locked => kept.locked(key),
                Reads::Pinned(stamp) => kept.pinned(key, stamp),
            };
            if let Some(value) = held {
                return Ok(value.get());
            }
        }
        let value = self.read(key)?;
        let mut kept = self.kept.lock();
        match reads {
            Reads::Locked => {
                let at = kept.slot(key);
                kept.stage_at(at, value.as_deref());
            }
            Reads::Pinned(Some(stamp)) if kept.stamp() == Some(stamp) => {
                let at = kept.slot(key);
                if let Some(slot) = kept.slots.get_mut(at) {
                    slot.committed.set(value.as_deref());
                    slot.known = true;
                }
            }
            Reads::Pinned(_) => {}
        }
        Ok(value)
    }
}
