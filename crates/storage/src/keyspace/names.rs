//! Names that prefix keys (identity partitions, tables, fields, indexes) as ordinals the store
//! assigns once and never reuses, one name table a store: `[NAMES][kind][FORWARD][name]` → the
//! ordinal as a varint, and `[NAMES][kind][REVERSE][ordinal]` → the name. A key then carries a
//! byte or two where it carried the name's text.
//!
//! The ordinals a store has read or assigned are held in memory; they name its identities, its
//! tables, their fields and indexes, so they are as many as its schema and partitions. One a
//! transaction assigns is staged until it commits, so a rollback cannot leave a key naming an
//! ordinal the store never recorded, and is written into the transaction once the work that
//! assigned it ends ([`Keys::names_flush`]), so a key builder assigns it through a shared borrow.
//! They are locked apart from the transaction, for each lookup alone, so a snapshot read names
//! keys while a store job runs; a staged ordinal it sees names nothing its snapshot holds, and a
//! name it does not find it reads as [`ABSENT`], which no key holds.

use std::ops::{Bound, ControlFlow};

use rustc_hash::FxHashMap;

use super::Keys;
use super::key::{Fields, Key};
use crate::error::StorageError;

pub(crate) const NAMES: u8 = 0x12;
const FORWARD: u8 = 0;
const REVERSE: u8 = 1;

/// The ordinal a read that finds no name keys with: never assigned, so its keys hold nothing.
pub(crate) const ABSENT: u64 = u64::MAX;

/// What a name names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Table = 0,
    Identity = 1,
    /// An index, named `<table>\0<index>`.
    Index = 2,
    /// A field of a table's rows.
    Field = 3,
    /// A room, by its audience row's id.
    Room = 4,
}

const KINDS: usize = 5;

/// Where the transaction in flight stood at a savepoint: how many ordinals it had assigned, and
/// the next of each kind (docs/spec/storage/durability.md, Savepoint).
pub(crate) struct Mark {
    staged: usize,
    next: [Option<u64>; KINDS],
}

/// The ordinals the store holds in memory, by kind.
#[derive(Debug, Default)]
pub(crate) struct Names {
    held: [FxHashMap<String, u64>; KINDS],
    named: [FxHashMap<u64, String>; KINDS],
    /// Ordinals assigned by the transaction in flight.
    staged: Vec<(Kind, String, u64)>,
    /// Of those, the ones whose entries are not written into it yet.
    unwritten: Vec<(Kind, String, u64)>,
    /// The next ordinal of each kind, once the transaction in flight has assigned one.
    next: [Option<u64>; KINDS],
}

impl Names {
    fn hold(&mut self, kind: Kind, name: &str, ordinal: u64) {
        self.held[kind as usize].insert(name.to_owned(), ordinal);
        self.named[kind as usize].insert(ordinal, name.to_owned());
    }

    /// The transaction that assigned the staged ordinals committed.
    pub(crate) fn commit(&mut self) {
        self.staged.clear();
        self.next = [None; KINDS];
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            staged: self.staged.len(),
            next: self.next,
        }
    }

    /// Lets go of the ordinals the transaction in flight assigned since `mark`: a savepoint took
    /// their entries back.
    pub(crate) fn rollback_to(&mut self, mark: &Mark) {
        for (kind, name, ordinal) in self.staged.drain(mark.staged.min(self.staged.len())..) {
            self.held[kind as usize].remove(&name);
            self.named[kind as usize].remove(&ordinal);
        }
        self.unwritten.clear();
        self.next = mark.next;
    }

    /// The transaction that assigned the staged ordinals is gone.
    pub(crate) fn rollback(&mut self) {
        for (kind, name, ordinal) in self.staged.drain(..) {
            self.held[kind as usize].remove(&name);
            self.named[kind as usize].remove(&ordinal);
        }
        self.unwritten.clear();
        self.next = [None; KINDS];
    }
}

/// The key of `name`'s ordinal, built after `key`, a key of [`NAMES`] alone.
fn forward(key: Key, kind: Kind, name: &str) -> Key {
    key.tag(kind as u8).tag(FORWARD).text(name)
}

fn reverse(kind: Kind) -> Key {
    Key::new(NAMES).tag(kind as u8).tag(REVERSE)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::IncompatibleStore("a name's ordinal is malformed".to_owned())
}

impl Keys<'_> {
    /// The ordinal of `name`, if the store assigned it one.
    pub(crate) fn name(&self, kind: Kind, name: &str) -> Result<Option<u64>, StorageError> {
        if let Some(ordinal) = self.names.lock().held[kind as usize].get(name) {
            return Ok(Some(*ordinal));
        }
        let Some(bytes) = self.read(forward(self.key(NAMES), kind, name))? else {
            return Ok(None);
        };
        let ordinal = Fields::new(&bytes, 0).ordinal()?;
        self.names.lock().hold(kind, name, ordinal);
        Ok(Some(ordinal))
    }

    /// The ordinal of `name`: assigned in this transaction when it has none, or [`ABSENT`] for a
    /// read that cannot write.
    pub(crate) fn ordinal(&self, kind: Kind, name: &str) -> Result<u64, StorageError> {
        if let Some(ordinal) = self.name(kind, name)? {
            return Ok(ordinal);
        }
        if !self.writable {
            return Ok(ABSENT);
        }
        let next = self.names.lock().next[kind as usize];
        let ordinal = if let Some(next) = next {
            next
        } else {
            let base = reverse(kind);
            let last = self.peek_last(base.as_bytes(), &base.end())?;
            match last {
                Some(key) => Fields::new(&key, base.as_bytes().len())
                    .ordinal()?
                    .checked_add(1)
                    .ok_or_else(corrupt)?,
                None => 0,
            }
        };
        let mut names = self.names.lock();
        names.hold(kind, name, ordinal);
        names.staged.push((kind, name.to_owned(), ordinal));
        names.unwritten.push((kind, name.to_owned(), ordinal));
        names.next[kind as usize] = Some(ordinal + 1);
        Ok(ordinal)
    }

    /// Writes the entries of every ordinal this transaction assigned since the last flush.
    pub(crate) fn names_flush(&mut self) {
        let unwritten = std::mem::take(&mut self.names.lock().unwritten);
        for (kind, name, ordinal) in unwritten {
            self.write(
                forward(Key::new(NAMES), kind, &name).into_bytes(),
                Key::default().ordinal(ordinal).into_bytes(),
            );
            self.write(reverse(kind).ordinal(ordinal), name.into_bytes());
        }
    }

    pub(crate) fn names_of(&self, kind: Kind) -> Result<Vec<String>, StorageError> {
        let base = reverse(kind);
        let mut names = Vec::new();
        let mut failed = None;
        self.visit(
            Bound::Included(base.as_bytes()),
            Bound::Excluded(&base.end()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                if let Ok(name) = String::from_utf8(value.to_vec()) {
                    names.push(name);
                    ControlFlow::Continue(())
                } else {
                    failed = Some(corrupt());
                    ControlFlow::Break(())
                }
            },
        )?;
        failed.map_or(Ok(names), Err)
    }

    /// The name the store assigned `ordinal`.
    pub(crate) fn named(&self, kind: Kind, ordinal: u64) -> Result<String, StorageError> {
        if let Some(name) = self.names.lock().named[kind as usize].get(&ordinal) {
            return Ok(name.clone());
        }
        let bytes = self
            .read(reverse(kind).ordinal(ordinal))?
            .ok_or_else(corrupt)?;
        let name = String::from_utf8(bytes).map_err(|_| corrupt())?;
        self.names.lock().hold(kind, &name, ordinal);
        Ok(name)
    }
}
