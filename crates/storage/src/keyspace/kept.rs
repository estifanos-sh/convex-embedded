//! docs/spec/storage/durability.md, Savepoint
//! docs/spec/storage/layout.md, Kept

use rustc_hash::FxHashMap;

use super::Keys;
use super::key::Spelled;
use crate::error::StorageError;

#[derive(Clone, Copy)]
pub(crate) enum Reads {
    Locked,
    Pinned(Option<u64>),
}

pub(crate) struct Mark {
    id: u64,
    undo: usize,
}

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

#[derive(Debug, Default)]
struct Slot {
    known: bool,
    committed: Value,
    staged: bool,
    next: Value,
    undone: Option<u64>,
}

#[derive(Debug)]
struct Undo {
    slot: usize,
    staged: bool,
    next: Option<Vec<u8>>,
    undone: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct Kept {
    at: FxHashMap<Vec<u8>, usize>,
    slots: Vec<Slot>,
    touched: Vec<usize>,
    undo: Vec<Undo>,
    marks: Vec<(u64, usize)>,
    last: u64,
    locked: Locked,
}

/// docs/spec/storage/durability.md, Savepoint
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
    fn locked(&self, key: &[u8]) -> Option<&Value> {
        let slot = self.slots.get(*self.at.get(key)?)?;
        if slot.staged {
            Some(&slot.next)
        } else {
            slot.known.then_some(&slot.committed)
        }
    }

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

    pub(super) fn write(&mut self, key: &[u8], value: Option<&[u8]>) {
        if let Some(&at) = self.at.get(key) {
            self.stage_at(at, value);
        }
    }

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

    pub(crate) const fn stamp(&self) -> Option<u64> {
        match self.locked {
            Locked::Shut(stamp) => Some(stamp),
            Locked::Open(_) => None,
        }
    }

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
    pub(super) fn kept_write(&self, key: &[u8], value: Option<&[u8]>) {
        if matches!(self.reads, Reads::Locked) {
            self.kept.lock().write(key, value);
        }
    }

    pub(super) fn kept_range(&self, lower: &[u8], upper: &[u8]) {
        if matches!(self.reads, Reads::Locked) {
            self.kept.lock().range(lower, upper);
        }
    }

    pub(crate) fn kept<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = key.into();
        let value = self.kept_spelled(key.as_bytes());
        self.done(key);
        value
    }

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

    pub(crate) fn kept_decoded<'k, T>(
        &self,
        key: impl Into<Spelled<'k>>,
        decode: impl Fn(&[u8]) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError> {
        let mut decoded = None;
        self.kept_with(key, &mut |bytes| decoded = bytes.map(&decode))?;
        decoded.transpose()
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
