//! The frames a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked;
//! docs/spec/storage/durability.md, Marker): `[Rooms][room][place]` → one frame's wire form (its
//! signed header's bytes, its signature and its writes by name), `room` its audience row's id and
//! `place` the order the device took it in, so a reopen takes them again in that order and the
//! room's order, conviction index and own turns stand as they stood.

use std::ops::{Bound, ControlFlow};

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
