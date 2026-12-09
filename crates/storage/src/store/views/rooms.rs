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

    /// docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub fn seated(&self, handle: u64) -> bool {
        self.store.rooms.lock().seated(handle)
    }

    /// How many room orders the store holds.
    #[must_use]
    pub fn orders(&self) -> usize {
        self.store.rooms.lock().len()
    }

    /// docs/spec/storage/durability.md, Savepoint: `work` given one event's store transaction of
    /// its own ([`crate::room::Event`]), which commits what it wrote; the room orders it lends
    /// are each a savepoint of it.
    pub fn event<T>(
        &self,
        work: impl FnOnce(&crate::room::Event<'_, '_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut work = Some(work);
        let mut done = None;
        self.event_run(&mut |event| {
            done = work.take().map(|work| work(event)).transpose()?;
            Ok(())
        })?;
        done.ok_or_else(unrun)
    }

    #[inline(never)]
    fn event_run(
        &self,
        work: &mut dyn FnMut(&crate::room::Event<'_, '_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| work(&crate::room::Event::new(txn))))
    }

    /// `read` on the order seated under `handle`, none where none is.
    pub fn view<T>(&self, handle: u64, read: impl FnOnce(&crate::room::Room) -> T) -> Option<T> {
        let mut read = Some(read);
        self.store
            .read(|txn| txn.room_view(handle, &mut |room| read.take().map(|read| read(room))))
            .flatten()
    }

    /// docs/spec/storage/durability.md, Marker: the room frames the store has written.
    pub fn framed(&self) -> Result<u32, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.room_framed()))
    }

    /// Every frame record and fact kept of `room`.
    pub fn read(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.room_read(&identity, room))
        })
    }

    /// Every frame record and fact kept of `room`, which its reopen takes again; no landing.
    pub fn frames(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.room_read(&identity, room))
        })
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

    /// docs/spec/sync/peers.yaml, Released: the record whose push carried `author`'s frame at
    /// `turn` in `room` was answered: the frame's record owes its answer no more, as the settle of
    /// that push writes it in its commit.
    pub fn answered(
        &self,
        room: &str,
        author: sequence::room::Author,
        turn: u32,
    ) -> Result<(), StorageError> {
        let author = (u64::from(author.account) << 32) | u64::from(author.device);
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.room_answered(&identity, room, (author, turn)))
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Released: what a room shows at the cells of each row of `rows`,
    /// written into the rows the device's reads see, in one commit. Answers the rows that moved,
    /// and the room records their held fields took and let go.
    pub fn render(
        &self,
        rows: &[crate::room::Render],
    ) -> Result<(Vec<(String, String)>, crate::Rendered), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.room_render(rows)))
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
    /// it goes but the frame records of `me`, this device's room author, which the store reads in
    /// the same commit ([`crate::keyspace::Keys::room_clear_but`]).
    pub fn clear(
        &self,
        room: &str,
        me: sequence::room::Author,
        rows: &[(String, String)],
    ) -> Result<(), StorageError> {
        let author = (u64::from(me.account) << 32) | u64::from(me.device);
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.room_clear_but(&identity, room, author))?;
                drop(identity);
                for (table, row) in rows {
                    txn.origin_units_drop(table, row)?;
                }
                Ok(())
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
