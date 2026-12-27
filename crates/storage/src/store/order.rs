//! docs/spec/sync/peers.yaml, Seat, Lent; docs/spec/storage/durability.md, Savepoint

mod event;
mod facts;

pub use self::event::{Copied, Event};
pub use self::facts::{Facts, Rowed};

use std::collections::BTreeMap;

use super::Txn;
use crate::error::StorageError;
use crate::room::Room;

#[derive(Default)]
pub(crate) struct Orders {
    held: BTreeMap<u64, Seat>,
    next: u64,
    lent: Vec<u64>,
}

/// docs/spec/sync/peers.yaml, Seat
enum Seat {
    Seated(Room),
    Dropped(Room),
}

impl Orders {
    pub(crate) fn seated(&self, handle: u64) -> bool {
        matches!(self.held.get(&handle), Some(Seat::Seated(_)))
    }

    pub(super) fn seat(&mut self, room: Room) -> u64 {
        let handle = self.next;
        self.next = self.next.wrapping_add(1);
        self.held.insert(handle, Seat::Seated(room));
        handle
    }

    pub(super) fn close(&mut self, handle: u64) {
        self.held.remove(&handle);
    }

    pub(super) const fn mark(&self) -> usize {
        self.lent.len()
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(super) fn undo(&mut self, to: usize) {
        for handle in self.lent.drain(to.min(self.lent.len())..) {
            if let Some(seat) = self.held.get_mut(&handle)
                && let Seat::Seated(room) = seat
            {
                *seat = Seat::Dropped(room.bare());
            }
        }
    }

    pub(super) fn committed(&mut self) {
        self.lent.clear();
    }

    pub(crate) fn me(&self, handle: u64) -> Option<sequence::room::Author> {
        match self.held.get(&handle)? {
            Seat::Seated(room) | Seat::Dropped(room) => Some(room.me()),
        }
    }
}

pub struct Order<'o, 't> {
    pub room: &'o mut Room,
    pub facts: Facts<'o, 't>,
}

/// docs/spec/sync/peers.yaml, Projected, Departed
#[derive(Default)]
pub(super) struct Stood {
    deleted: BTreeMap<String, BTreeMap<String, value::Value>>,
    moved: BTreeMap<String, BTreeMap<String, value::Value>>,
}

impl Stood {
    pub(super) fn keep(
        &mut self,
        txn: &Txn<'_>,
        deleted: bool,
        (table, id): (&str, &str),
    ) -> Result<(), StorageError> {
        let Some(image) = txn.doc_image(table, id)? else {
            return Ok(());
        };
        let rows = if deleted {
            &mut self.deleted
        } else {
            &mut self.moved
        };
        rows.entry(table.to_owned())
            .or_default()
            .insert(id.to_owned(), image);
        Ok(())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unseated() -> StorageError {
    StorageError::Invariant("a room's event lent an order the store does not hold so".to_owned())
}

impl Txn<'_> {
    /// docs/spec/storage/durability.md, Savepoint
    fn room_order(
        &self,
        (handle, room): (u64, &str),
        dropped: bool,
        work: &mut dyn FnMut(&mut Order<'_, '_>),
    ) -> Result<(), StorageError> {
        let mut lent = {
            let mut orders = self.store().rooms.lock();
            match (orders.held.remove(&handle), dropped) {
                (Some(Seat::Seated(room)), false) | (Some(Seat::Dropped(room)), true) => room,
                (Some(seat), _) => {
                    orders.held.insert(handle, seat);
                    return Err(unseated());
                }
                (None, _) => return Err(unseated()),
            }
        };
        let mut order = Order {
            room: &mut lent,
            facts: Facts::new(self, room),
        };
        work(&mut order);
        let failed = order.facts.take_failure();
        let mut orders = self.store().rooms.lock();
        if let Some(error) = failed {
            orders.held.insert(handle, Seat::Dropped(lent.bare()));
            return Err(error);
        }
        orders.held.insert(handle, Seat::Seated(lent));
        orders.lent.push(handle);
        Ok(())
    }

    pub(super) fn room_view<T>(&self, handle: u64, read: &mut dyn FnMut(&Room) -> T) -> Option<T> {
        match self.store().rooms.lock().held.get(&handle) {
            Some(Seat::Seated(room)) => Some(read(room)),
            Some(Seat::Dropped(_)) | None => None,
        }
    }
}
