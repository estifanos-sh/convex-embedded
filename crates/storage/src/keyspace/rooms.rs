//! What a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked, Ranked;
//! docs/spec/storage/durability.md, Marker): `[Rooms][room][place]` → one entry, `room` its
//! audience row's id and `place` the order the device took it in: a frame's wire form (its signed
//! header's bytes, its signature and its writes by name, or its header alone), a `rejected`, a
//! membership delete held, or a fold unit's last landing (its marks and sources), so a reopen takes
//! them again in that order and the room's order, conviction index, decided frames and own turns
//! stand as they stood. A place is never reused: a decided frame's entry is rewritten as its header
//! or dropped, and a unit's earlier landing is dropped as its next is kept.
//!
//! How a room's render left each row (docs/spec/sync/peers.yaml, Released):
//! `[RoomRows][identity][table][row]` → one byte, the row shown with a write standing on it, hidden
//! as deleted, or withheld. A row the render shows nothing on holds no key; while one stands, the
//! row's landed copy is the Origin `RemoteProjection` record, so the row's document is a cache of
//! that copy and the room's frames.

use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

impl Keys<'_> {
    fn rooms_prefix(&self, room: &str) -> Key {
        self.table(Table::Rooms).text(room)
    }

    fn rooms_key(&self, room: &str, at: u64) -> Vec<u8> {
        self.rooms_prefix(room)
            .int(i64::try_from(at).unwrap_or(i64::MAX))
            .into_bytes()
    }

    /// Keeps each entry of `written` of `room` at its place, then drops the places `dropped`.
    pub(crate) fn rooms_keep(&mut self, room: &str, written: &[(u64, Vec<u8>)], dropped: &[u64]) {
        for (at, entry) in written {
            let key = self.rooms_key(room, *at);
            let record = Record::with_capacity(entry.len() + 9).bytes(entry);
            self.write(key, record.into_bytes());
        }
        for at in dropped {
            let key = self.rooms_key(room, *at);
            self.delete(key);
        }
    }

    /// Every entry kept of `room` with its place, in the order it was taken.
    pub(crate) fn rooms_read(&self, room: &str) -> Result<Vec<(u64, Vec<u8>)>, StorageError> {
        let prefix = self.rooms_prefix(room);
        let width = prefix.as_bytes().len();
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let mut entries = Vec::new();
        let mut failed = None;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| {
                let place = Fields::new(key, width).int();
                match (place, Values::new(bytes).bytes()) {
                    (Ok(at), Ok(entry)) => {
                        entries.push((at.cast_unsigned(), entry.to_vec()));
                        ControlFlow::Continue(())
                    }
                    (Err(error), _) | (_, Err(error)) => {
                        failed = Some(error);
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        failed.map_or(Ok(entries), Err)
    }

    /// Drops every frame kept of `room`.
    pub(crate) fn rooms_clear(&mut self, room: &str) {
        let prefix = self.rooms_prefix(room);
        self.clear(&prefix);
    }
}

/// docs/spec/sync/peers.yaml, Released: how a room's render left a row a write stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rowed {
    Shown,
    Deleted,
    Withheld,
}

impl Rowed {
    const fn byte(self) -> i64 {
        match self {
            Self::Shown => 0,
            Self::Deleted => 1,
            Self::Withheld => 2,
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let byte = values.int()?;
        values.end()?;
        match byte {
            0 => Ok(Self::Shown),
            1 => Ok(Self::Deleted),
            2 => Ok(Self::Withheld),
            _ => Err(unrowed()),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrowed() -> StorageError {
    StorageError::IncompatibleStore("a room row's state names no state".to_owned())
}

impl Keys<'_> {
    pub(crate) fn room_row(
        &self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<Option<Rowed>, StorageError> {
        let mut found = Ok(None);
        self.read_with(
            self.rowed(Table::RoomRows, identity, table, row)?,
            &mut |bytes| {
                found = Rowed::decode(bytes).map(Some);
            },
        )?;
        found
    }

    pub(crate) fn room_row_write(
        &mut self,
        identity: &str,
        (table, row): (&str, &str),
        rowed: Option<Rowed>,
    ) -> Result<(), StorageError> {
        let key = self
            .rowed(Table::RoomRows, identity, table, row)?
            .into_bytes();
        match rowed {
            Some(rowed) => self.write(key, Record::default().int(rowed.byte()).into_bytes()),
            None => self.delete(key),
        }
        Ok(())
    }

    /// Whether a room's render left a write standing on any row: one entry read at most.
    pub(crate) fn rooms_rowed(&self, identity: &str) -> Result<bool, StorageError> {
        let prefix = self.scoped(Table::RoomRows, identity)?;
        let mut rowed = false;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            rowed = true;
            Ok(false)
        })?;
        Ok(rowed)
    }

    /// Every row a room's render left a write standing on, by table and the id the store files it
    /// under.
    pub(crate) fn room_rows(&self, identity: &str) -> Result<Vec<(String, String)>, StorageError> {
        let prefix = self.scoped(Table::RoomRows, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(self.row_of(&mut fields)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }
}
