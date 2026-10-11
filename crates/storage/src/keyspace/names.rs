//! Names that prefix keys (tables, identity partitions, indexes) as ordinals the store assigns
//! once and never reuses: `[NAMES][kind][FORWARD][name]` → the ordinal as a varint, and
//! `[NAMES][kind][REVERSE][ordinal]` → the name. A key then carries a byte or two where it carried
//! the name's text.
//!
//! The ordinals a store has read or assigned are held in memory. One assigned in a transaction is
//! staged until it commits, so a rollback cannot leave a key naming an ordinal the store never
//! recorded. They are locked apart from the transaction, for each lookup alone, so a snapshot
//! read names keys while a store job runs; a staged ordinal it sees names nothing its snapshot
//! holds.

use std::ops::Bound;

use rustc_hash::FxHashMap;

use super::key::{Fields, Key};
use super::Keys;
use crate::error::StorageError;

const NAMES: u8 = 0x12;
const FORWARD: u8 = 0;
const REVERSE: u8 = 1;

/// What a name names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Table = 0,
    Identity = 1,
    /// An index, named `<table>\0<index>`.
    Index = 2,
}

const KINDS: usize = 3;

/// The ordinals the store holds in memory, by kind.
#[derive(Debug, Default)]
pub(crate) struct Names {
    held: [FxHashMap<String, u64>; KINDS],
    named: [FxHashMap<u64, String>; KINDS],
    /// Ordinals assigned by the transaction in flight.
    staged: Vec<(Kind, String, u64)>,
}

impl Names {
    fn hold(&mut self, kind: Kind, name: &str, ordinal: u64) {
        self.held[kind as usize].insert(name.to_owned(), ordinal);
        self.named[kind as usize].insert(ordinal, name.to_owned());
    }

    /// The transaction that assigned the staged ordinals committed.
    pub(crate) fn commit(&mut self) {
        self.staged.clear();
    }

    /// The transaction that assigned the staged ordinals is gone.
    pub(crate) fn rollback(&mut self) {
        for (kind, name, ordinal) in self.staged.drain(..) {
            self.held[kind as usize].remove(&name);
            self.named[kind as usize].remove(&ordinal);
        }
    }
}

fn forward(kind: Kind, name: &str) -> Vec<u8> {
    Key::new(NAMES)
        .tag(kind as u8)
        .tag(FORWARD)
        .text(name)
        .into_bytes()
}

fn reverse(kind: Kind) -> Key {
    Key::new(NAMES).tag(kind as u8).tag(REVERSE)
}

#[cold]
fn corrupt() -> StorageError {
    StorageError::IncompatibleStore("a name's ordinal is malformed".to_owned())
}

impl Keys<'_> {
    /// The ordinal of `name`, if the store assigned it one.
    pub(crate) fn name(&mut self, kind: Kind, name: &str) -> Result<Option<u64>, StorageError> {
        if let Some(ordinal) = self.names.lock().held[kind as usize].get(name) {
            return Ok(Some(*ordinal));
        }
        let Some(bytes) = self.read(&forward(kind, name))? else {
            return Ok(None);
        };
        let ordinal = Fields::new(&bytes, 0).ordinal()?;
        self.names.lock().hold(kind, name, ordinal);
        Ok(Some(ordinal))
    }

    /// The ordinal of `name`, assigned in this transaction when it has none.
    pub(crate) fn name_create(&mut self, kind: Kind, name: &str) -> Result<u64, StorageError> {
        if let Some(ordinal) = self.name(kind, name)? {
            return Ok(ordinal);
        }
        let base = reverse(kind);
        let last = self.scan(
            Bound::Included(base.as_bytes()),
            Bound::Excluded(&base.end()),
            lsm::Order::Desc,
            1,
        )?;
        let ordinal = match last.first() {
            Some((key, _)) => Fields::new(key, base.as_bytes().len())
                .ordinal()?
                .checked_add(1)
                .ok_or_else(corrupt)?,
            None => 0,
        };
        self.write(
            forward(kind, name),
            Key::default().ordinal(ordinal).into_bytes(),
        );
        self.write(base.ordinal(ordinal).into_bytes(), name.as_bytes().to_vec());
        let mut names = self.names.lock();
        names.hold(kind, name, ordinal);
        names.staged.push((kind, name.to_owned(), ordinal));
        Ok(ordinal)
    }

    /// The name the store assigned `ordinal`.
    pub(crate) fn named(&mut self, kind: Kind, ordinal: u64) -> Result<String, StorageError> {
        if let Some(name) = self.names.lock().named[kind as usize].get(&ordinal) {
            return Ok(name.clone());
        }
        let bytes = self
            .read(reverse(kind).ordinal(ordinal).as_bytes())?
            .ok_or_else(corrupt)?;
        let name = String::from_utf8(bytes).map_err(|_| corrupt())?;
        self.names.lock().hold(kind, &name, ordinal);
        Ok(name)
    }
}
