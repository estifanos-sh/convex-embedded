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

#[derive(Debug, Default)]
struct Value {
    present: bool,
    bytes: Vec<u8>,
}

impl Value {
    fn view(&self) -> Option<&[u8]> {
        self.present.then_some(self.bytes.as_slice())
    }

    fn set(&mut self, value: Option<&[u8]>) {
        self.present = value.is_some();
        self.bytes.clear();
        self.bytes.extend_from_slice(value.unwrap_or_default());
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
struct Staged(Option<Vec<u8>>);

#[derive(Debug)]
struct Undo {
    slot: usize,
    before: Option<Staged>,
    undone: Option<u64>,
}

pub(crate) struct Mark {
    id: u64,
    undo: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Kept {
    at: FxHashMap<Vec<u8>, usize>,
    slots: Vec<Slot>,
    touched: Vec<usize>,
    undo: Vec<Undo>,
    marks: Vec<u64>,
    last: u64,
    locked: Locked,
}

impl Kept {
    fn found(&self, reads: Reads, key: &[u8]) -> Option<&Value> {
        let slot = self.slots.get(*self.at.get(key)?)?;
        match reads {
            Reads::Locked if slot.staged => Some(&slot.next),
            Reads::Locked => slot.known.then_some(&slot.committed),
            Reads::Pinned(stamp) => (slot.known && self.standing(stamp)).then_some(&slot.committed),
        }
    }

    fn standing(&self, stamp: Option<u64>) -> bool {
        stamp.is_some() && self.stamp() == stamp
    }

    fn fill(&mut self, reads: Reads, key: &[u8], value: Option<&[u8]>) {
        match reads {
            Reads::Locked => {
                let at = self.slot(key);
                self.stage(at, value);
            }
            Reads::Pinned(stamp) if self.standing(stamp) => {
                let at = self.slot(key);
                if let Some(slot) = self.slots.get_mut(at) {
                    slot.committed.set(value);
                    slot.known = true;
                }
            }
            Reads::Pinned(_) => {}
        }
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

    fn stage(&mut self, at: usize, value: Option<&[u8]>) {
        let Some(slot) = self.slots.get_mut(at) else {
            return;
        };
        let mark = self.marks.last().copied();
        if mark.is_some() && slot.undone != mark {
            let before = slot
                .staged
                .then(|| Staged(slot.next.view().map(<[u8]>::to_vec)));
            self.undo.push(Undo {
                slot: at,
                before,
                undone: slot.undone,
            });
            slot.undone = mark;
        }
        if !std::mem::replace(&mut slot.staged, true) {
            self.touched.push(at);
        }
        slot.next.set(value);
    }

    pub(super) fn write(&mut self, key: &[u8], value: Option<&[u8]>) {
        if let Some(&at) = self.at.get(key) {
            self.stage(at, value);
        }
    }

    fn range(&mut self, lower: &[u8], upper: &[u8]) {
        let covered: Vec<usize> = (self.at.iter())
            .filter(|(key, _)| lower <= key.as_slice() && key.as_slice() < upper)
            .map(|(_, at)| *at)
            .collect();
        for at in covered {
            self.stage(at, None);
        }
    }

    pub(crate) const fn begin(&mut self) {
        self.locked = match self.locked {
            Locked::Shut(stamp) | Locked::Open(stamp) => Locked::Open(stamp + 1),
        };
    }

    pub(crate) const fn stamp(&self) -> Option<u64> {
        match self.locked {
            Locked::Shut(stamp) => Some(stamp),
            Locked::Open(_) => None,
        }
    }

    pub(crate) fn commit(&mut self) {
        self.end(&mut |slot| {
            std::mem::swap(&mut slot.committed, &mut slot.next);
            slot.known = true;
        });
    }

    pub(crate) fn rollback(&mut self) {
        self.end(&mut |_| {});
    }

    fn end(&mut self, publish: &mut dyn FnMut(&mut Slot)) {
        for at in self.touched.drain(..) {
            if let Some(slot) = self.slots.get_mut(at) {
                slot.undone = None;
                if std::mem::take(&mut slot.staged) {
                    publish(slot);
                }
            }
        }
        self.undo.clear();
        self.marks.clear();
        self.locked = match self.locked {
            Locked::Open(stamp) => Locked::Shut(stamp + 1),
            shut @ Locked::Shut(_) => shut,
        };
    }

    pub(crate) fn mark(&mut self) -> Mark {
        self.last += 1;
        self.marks.push(self.last);
        Mark {
            id: self.last,
            undo: self.undo.len(),
        }
    }

    pub(crate) fn release(&mut self, mark: &Mark) {
        self.marks.retain(|id| *id != mark.id);
        let outer = self.marks.last().copied();
        let from = mark.undo.min(self.undo.len());
        let slots = &mut self.slots;
        self.undo
            .extract_if(from.., |undo| {
                if let Some(slot) = slots.get_mut(undo.slot) {
                    slot.undone = outer;
                }
                outer.is_none() || undo.undone == outer
            })
            .for_each(drop);
    }

    pub(crate) fn rollback_to(&mut self, mark: &Mark) {
        let from = mark.undo.min(self.undo.len());
        for undo in self.undo.drain(from..).rev() {
            if let Some(slot) = self.slots.get_mut(undo.slot) {
                slot.staged = undo.before.is_some();
                slot.next
                    .set(undo.before.and_then(|staged| staged.0).as_deref());
                slot.undone = undo.undone;
            }
        }
        self.marks.retain(|id| *id != mark.id);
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
        let mut value = None;
        self.kept_with(key, &mut |bytes| value = bytes.map(<[u8]>::to_vec))?;
        Ok(value)
    }

    pub(crate) fn kept_with<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<(), StorageError> {
        self.kept_spelled(key.into(), visit)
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

    fn kept_spelled(
        &self,
        key: Spelled<'_>,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<(), StorageError> {
        let reads = match self.reads {
            Reads::Pinned(_) if self.txn.staged() => Reads::Pinned(None),
            reads => reads,
        };
        let found = {
            let kept = self.kept.lock();
            let found = kept.found(reads, key.as_bytes());
            found.map(|value| visit(value.view())).is_some()
        };
        if !found {
            let value = self.read(key.as_bytes())?;
            self.kept
                .lock()
                .fill(reads, key.as_bytes(), value.as_deref());
            visit(value.as_deref());
        }
        self.done(key);
        Ok(())
    }
}
