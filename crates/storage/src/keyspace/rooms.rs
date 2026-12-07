//! The frames a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked;
//! docs/spec/storage/durability.md, Marker): `[Rooms][room][place]` → one frame's wire form (its
//! signed header's bytes, its signature and its writes by name), `room` its audience row's id and
//! `place` the order the device took it in, so a reopen takes them again in that order and the
//! room's order, conviction index and own turns stand as they stood.
//!
//! The cells a room's overlay holds (docs/spec/sync/peers.yaml, Released):
//! `[RoomCells][identity][table][row][field]` → what the overlay wrote to the field (`shown`) and
//! what the field held before its first write (`base`), so a cell no foreign write stands at any
//! longer goes back to it; the field `""` is the row's own cell, a row the overlay hid as deleted or
//! withheld, its `base` the row's fields and creation time, or a row another account's insert
//! brought, its `shown` the insert's image and no `base`.

use std::ops::{Bound, ControlFlow};

use value::Value;

use super::Keys;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

impl Keys<'_> {
    fn rooms_prefix(&self, room: &str) -> Key {
        self.table(Table::Rooms).text(room)
    }

    /// Keeps `frames` of `room` at the places from `from` on.
    pub(crate) fn rooms_keep(&mut self, room: &str, from: u64, frames: &[Vec<u8>]) {
        for (at, frame) in (from..).zip(frames) {
            let key = self
                .rooms_prefix(room)
                .int(i64::try_from(at).unwrap_or(i64::MAX))
                .into_bytes();
            let record = Record::with_capacity(frame.len() + 9).bytes(frame);
            self.write(key, record.into_bytes());
        }
    }

    /// Every frame kept of `room`, in the order it was taken.
    pub(crate) fn rooms_read(&self, room: &str) -> Result<Vec<Vec<u8>>, StorageError> {
        let prefix = self.rooms_prefix(room);
        let (lower, upper) = (prefix.as_bytes().to_vec(), prefix.end());
        let mut frames = Vec::new();
        let mut failed = None;
        self.visit(
            Bound::Included(&lower),
            Bound::Excluded(&upper),
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, bytes| match Values::new(bytes).bytes() {
                Ok(frame) => {
                    frames.push(frame.to_vec());
                    ControlFlow::Continue(())
                }
                Err(error) => {
                    failed = Some(error);
                    ControlFlow::Break(())
                }
            },
        )?;
        failed.map_or(Ok(frames), Err)
    }

    /// Drops every frame kept of `room`.
    pub(crate) fn rooms_clear(&mut self, room: &str) {
        let prefix = self.rooms_prefix(room);
        self.clear(&prefix);
    }
}

/// docs/spec/sync/peers.yaml, Released: one cell a room's overlay wrote over a row the store holds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Overlaid {
    pub(crate) shown: Option<Value>,
    pub(crate) base: Option<Value>,
    pub(crate) created: f64,
    pub(crate) withheld: bool,
}

impl Overlaid {
    /// The row's own cell of a row another account's insert brought: no row stood before it.
    pub(crate) const fn inserted(&self) -> bool {
        self.base.is_none() && self.shown.is_some()
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        Record::default()
            .flag(self.withheld)
            .opt_value(self.shown.as_ref())
            .opt_value(self.base.as_ref())
            .int(self.created.to_bits().cast_signed())
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let withheld = values.flag()?;
        let shown = values.opt_value()?;
        let base = values.opt_value()?;
        let created = f64::from_bits(values.int()?.cast_unsigned());
        values.end()?;
        Ok(Self {
            shown,
            base,
            created,
            withheld,
        })
    }
}

impl Keys<'_> {
    fn room_cell_key(
        &self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Key, StorageError> {
        Ok(self
            .rowed(Table::RoomCells, identity, table, row)?
            .text(field))
    }

    pub(crate) fn room_cell(
        &self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<Overlaid>, StorageError> {
        let mut found = Ok(None);
        self.read_with(
            self.room_cell_key(identity, table, row, field)?,
            &mut |bytes| {
                found = Overlaid::decode(bytes).map(Some);
            },
        )?;
        found
    }

    pub(crate) fn room_cell_write(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
        cell: &Overlaid,
    ) -> Result<(), StorageError> {
        let key = self
            .room_cell_key(identity, table, row, field)?
            .into_bytes();
        self.write(key, cell.encode());
        Ok(())
    }

    pub(crate) fn room_cell_delete(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        let key = self
            .room_cell_key(identity, table, row, field)?
            .into_bytes();
        self.delete(key);
        Ok(())
    }

    /// The overlay's cells of one row, by field, its own cell first.
    pub(crate) fn room_row_cells(
        &self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.rowed(Table::RoomCells, identity, table, row)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Whether the overlay holds any cell of one row.
    pub(crate) fn room_row_shown(
        &self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<bool, StorageError> {
        let prefix = self.rowed(Table::RoomCells, identity, table, row)?;
        self.held(&prefix)
    }
}
