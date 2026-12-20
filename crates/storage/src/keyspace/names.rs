//! docs/spec/storage/layout.md, Names

use std::ops::{Bound, ControlFlow};

use rustc_hash::FxHashMap;

use super::Keys;
use super::key::{Fields, Key};
use crate::error::StorageError;

pub(crate) const NAMES: u8 = 0x12;
const FORWARD: u8 = 0;
const REVERSE: u8 = 1;

pub(crate) const ABSENT: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Table = 0,
    Identity = 1,
    Index = 2,
    Field = 3,
    Room = 4,
}

const KINDS: usize = 5;

/// docs/spec/storage/durability.md, Savepoint
pub(crate) struct Mark {
    staged: usize,
    next: [Option<u64>; KINDS],
}

#[derive(Debug, Default)]
pub(crate) struct Names {
    held: [FxHashMap<String, u64>; KINDS],
    named: [FxHashMap<u64, String>; KINDS],
    staged: Vec<(Kind, String, u64)>,
    unwritten: Vec<(Kind, String, u64)>,
    next: [Option<u64>; KINDS],
}

impl Names {
    fn hold(&mut self, kind: Kind, name: &str, ordinal: u64) {
        self.held[kind as usize].insert(name.to_owned(), ordinal);
        self.named[kind as usize].insert(ordinal, name.to_owned());
    }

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

    pub(crate) fn rollback_to(&mut self, mark: &Mark) {
        for (kind, name, ordinal) in self.staged.drain(mark.staged.min(self.staged.len())..) {
            self.held[kind as usize].remove(&name);
            self.named[kind as usize].remove(&ordinal);
        }
        self.unwritten.clear();
        self.next = mark.next;
    }

    pub(crate) fn rollback(&mut self) {
        for (kind, name, ordinal) in self.staged.drain(..) {
            self.held[kind as usize].remove(&name);
            self.named[kind as usize].remove(&ordinal);
        }
        self.unwritten.clear();
        self.next = [None; KINDS];
    }
}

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
    StorageError::corrupt("a name record", "a name's ordinal is malformed".to_owned())
}

impl Keys<'_> {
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
