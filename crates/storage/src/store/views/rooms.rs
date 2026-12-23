use super::scoped;
use crate::store::StorageError;

scoped! { Rooms }

/// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Marker
impl Rooms<'_> {
    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn seat(&self, room: crate::room::Room) -> u64 {
        self.store.rooms.lock().seat(room)
    }

    pub fn close(&self, handle: u64) {
        self.store.rooms.lock().close(handle);
    }

    /// docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub fn seated(&self, handle: u64) -> bool {
        self.store.rooms.lock().seated(handle)
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn me(&self, handle: u64) -> Option<sequence::room::Author> {
        self.store.rooms.lock().me(handle)
    }

    #[must_use]
    pub fn orders(&self) -> usize {
        self.store.rooms.lock().len()
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn departing(&self) -> Vec<String> {
        self.store.rooms.lock().departing()
    }

    /// docs/spec/storage/durability.md, Savepoint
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

    pub fn view<T>(&self, handle: u64, read: impl FnOnce(&crate::room::Room) -> T) -> Option<T> {
        let mut read = Some(read);
        self.store
            .read(|txn| txn.room_view(handle, &mut |room| read.take().map(|read| read(room))))
            .flatten()
    }

    pub fn read(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.room_read(&identity, room))
        })
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub fn framed(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.room_framed(&txn.identity_key.read()))
        })
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded
    pub fn pushed(&self, mutation_id: &str) -> Result<Vec<crate::room::Pushed>, StorageError> {
        self.store.read(|txn| txn.queued_frames(mutation_id))
    }

    /// docs/spec/sync/peers.yaml, Released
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

    /// docs/spec/sync/peers.yaml, Scope
    pub fn projected(
        &self,
        rows: &[crate::RemotePrint],
    ) -> Result<Vec<crate::RemotePrint>, StorageError> {
        self.store.read(|txn| txn.room_projected(rows))
    }

    /// docs/spec/sync/peers.yaml, Scope, Released
    pub fn rowing(&self, table: &str, id: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.room_rowing(table, id))
    }

    /// docs/spec/storage/layout.md, `RoomKeys`
    #[cfg(feature = "counters")]
    pub fn links(&self, room: &str, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.room_links(room, table, id))
    }

    /// docs/spec/sync/peers.yaml, Released
    #[cfg(feature = "counters")]
    pub fn units(&self, table: &str, row: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ok(txn
                .origin_projection(table, row)?
                .is_some_and(|projection| !projection.units.is_empty()))
        })
    }

    /// docs/spec/sync/peers.yaml, Waited
    pub fn foreign(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store
            .read(|txn| Ok(txn.origin_standing(table, id)?.foreign()))
    }

    /// docs/spec/sync/peers.yaml, Scope, Released
    pub fn stands(&self, table: &str, row: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.room_stands(table, row))
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn states(
        &self,
        rows: &[(String, String)],
    ) -> Result<Vec<Option<crate::room::RowState>>, StorageError> {
        self.store.snapshot(|txn| txn.room_states(rows))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrun() -> StorageError {
    StorageError::Invariant("a room's event ran no work".to_owned())
}
