//! What a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked, Ranked;
//! docs/spec/storage/durability.md, Marker): `[Rooms][room][place]` → one entry, `room` its
//! audience row's id and `place` the order the device took it in: a frame's wire form (its signed
//! header's bytes, its signature and its writes by name, or its header alone), a `rejected`, a
//! membership delete held, or a fold unit's last landing (its marks and sources), so a reopen takes
//! them again in that order and the room's order, conviction index, decided frames and own turns
//! stand as they stood. A place is never reused: a decided frame's entry is rewritten as its header
//! or dropped, and a unit's earlier landing is dropped as its next is kept.
//!
//! How a room's render left each row is the row's Origin `RemoteProjection` record
//! (`crate::types::Standing`), beside its landed copy (docs/spec/sync/peers.yaml, Released).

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
