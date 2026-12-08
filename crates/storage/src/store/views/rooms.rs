use super::scoped;
use crate::store::StorageError;

scoped! { Rooms }

/// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Marker
impl Rooms<'_> {
    /// docs/spec/sync/peers.yaml, Room: `room` seated among the store's residents; answers the
    /// handle its events borrow it by.
    #[must_use]
    pub fn seat(&self, room: crate::room::Room) -> u64 {
        self.store.rooms.lock().seat(room)
    }

    /// The order seated under `handle` let go.
    pub fn close(&self, handle: u64) {
        self.store.rooms.lock().close(handle);
    }

    /// How many room orders the store holds.
    #[must_use]
    pub fn orders(&self) -> usize {
        self.store.rooms.lock().len()
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released; docs/spec/storage/durability.md, Savepoint:
    /// one event of the room `room`, whose order is seated under `handle`: `work` on the order and
    /// the store's facts beside it, in one transaction, which commits what it wrote; a failed call
    /// fails it, and the order is dropped with what it moved.
    pub fn order<T>(
        &self,
        (handle, room): (u64, &str),
        work: impl FnOnce(&mut crate::room::Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        let mut work = Some(work);
        let mut done = None;
        self.order_run((handle, room), &mut |order| {
            done = work.take().map(|work| work(order));
        })?;
        done.ok_or_else(unrun)
    }

    #[inline(never)]
    fn order_run(
        &self,
        at: (u64, &str),
        work: &mut dyn FnMut(&mut crate::room::Order<'_, '_>),
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.room_order(at, work)))
    }

    /// `read` on the order seated under `handle`, none where none is.
    pub fn view<T>(&self, handle: u64, read: impl FnOnce(&crate::room::Room) -> T) -> Option<T> {
        let mut read = Some(read);
        self.store
            .read(|txn| txn.room_view(handle, &mut |room| read.take().map(|read| read(room))))
            .flatten()
    }

    /// Keeps the frame records `frames`, the facts `facts` and the unit landings `units` of the
    /// room `room` (its audience row's id), each written or dropped in place, in one commit.
    pub fn keep(&self, room: &str, keep: &crate::room::Keep) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.room_keep(&identity, room, keep))
            })
        })
    }

    /// Every frame record, fact and unit landing kept of `room`.
    pub fn read(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.room_read(&identity, room, true))
        })
    }

    /// Every frame record and fact kept of `room`, which its reopen takes again; no landing.
    pub fn frames(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.room_read(&identity, room, false))
        })
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room frames the commit of the push `mutation_id`
    /// built, which its push carries; its settle drops them.
    pub fn framed(
        &self,
        mutation_id: &str,
        frames: Vec<crate::room::Pushed>,
    ) -> Result<(), StorageError> {
        let origin = crate::types::Origin::PushFrames(frames);
        self.store
            .read(|txn| txn.atomic(|| txn.origin_record_put(mutation_id.as_bytes(), &origin)))
    }

    /// docs/spec/sync/peers.yaml, Ranked: each of `held`'s records' writer, the one it pushes
    /// under, that writer's dictionary index where the field holds one (Indexed), and rows as a
    /// room frame spells them, its writer name 0 and every other writer by its tie
    /// (`crate::held::ROOMED`); its rows empty for a record its field no longer holds.
    pub fn held(
        &self,
        held: &[crate::push::HeldRow],
    ) -> Result<Vec<crate::room::Framed>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        self.store.read(|txn| txn.atomic(|| txn.held_roomed(held)))
    }

    /// docs/spec/sync/peers.yaml, Ranked: this device's own records `held` write rows of the room
    /// `room`, whose frame built in their commit ranks them `rank`: they rank so from now on, under
    /// the room's principal, as every member and the deployment rank them, never by the session's
    /// stamp, each field's view folded again at it. Answers the rows whose views moved.
    pub fn ranked(
        &self,
        held: &[crate::push::HeldRow],
        room: &str,
        rank: sequence::room::Rank,
    ) -> Result<Vec<(String, String)>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        let roomed = (sequence::chunk::rank::Rank::roomed(room), rank);
        self.store
            .read(|txn| txn.atomic(|| txn.held_room_ranked(held, roomed)))
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded: the room frames and claims the push
    /// `mutation_id` carries, none once it settled.
    pub fn pushed(&self, mutation_id: &str) -> Result<Vec<crate::room::Pushed>, StorageError> {
        self.store.read(|txn| txn.queued_frames(mutation_id))
    }

    /// docs/spec/sync/peers.yaml, Released, Superseded: each queued push whose commit built a room
    /// frame, by mutation id, with the frames and claims it carries.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's path takes one Txn lifetime, the read a higher-ranked one"
    )]
    pub fn pushes(&self) -> Result<Vec<(String, Vec<crate::room::Pushed>)>, StorageError> {
        self.store.read(|txn| txn.queued_framed())
    }

    /// docs/spec/sync/peers.yaml, Released: the records `keep` of the room `room` and what it
    /// shows at the cells of each row of `rows`, written into the rows the device's reads see, in
    /// one commit. Answers the rows that moved, and the room records their held fields took and let
    /// go.
    pub fn render(
        &self,
        room: &str,
        keep: &crate::room::Keep,
        rows: &[crate::room::Render],
    ) -> Result<(Vec<(String, String)>, crate::Rendered), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.room_keep(&identity, room, keep))?;
                drop(identity);
                txn.room_render(rows)
            })
        })
    }

    /// What the store holds of each row of `rows`, by table and whichever id names it: the id it
    /// files the row under, whether the row shows this device's own writes alone, and its value;
    /// none for a row it files under no id (docs/spec/sync/peers.yaml, Released).
    pub fn states(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<Option<crate::room::RowState>>, StorageError> {
        self.store.snapshot(|txn| txn.room_states(rows))
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row landed; where a
    /// room's render stands on it, or a room holds a frame of it (`holds`), it shows this
    /// device's own writes alone over that answer until the device is offline again, rendered
    /// again over it; answers whether it does.
    pub fn landed(&self, table: &str, id: &str, holds: bool) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.room_landed(table, id, holds)))
    }

    /// docs/spec/sync/peers.yaml, Released: the device went offline: every row that showed its own
    /// writes alone over its answer shows its room's frames again; answers those rows.
    pub fn unswitch(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.room_rows()))
    }

    /// docs/spec/sync/peers.yaml, Room, Forked: the device left `room`: all the partition kept of
    /// it goes but `kept`, the device's own last header, kept in the same commit.
    pub fn clear(&self, room: &str, kept: &crate::room::Keep) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    keys.rooms_clear(&identity, room)?;
                    keys.room_keep(&identity, room, kept)
                })
            })
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrun() -> StorageError {
    StorageError::Invariant("a room's event ran no work".to_owned())
}
