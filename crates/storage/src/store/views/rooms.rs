use super::scoped;
use crate::store::StorageError;

scoped! { Rooms }

/// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Marker
impl Rooms<'_> {
    /// Keeps `frames`, each a room frame's wire form, of the room `room` (its audience row's id)
    /// at the places from `from` on, in one commit.
    pub fn keep(&self, room: &str, from: u64, frames: &[Vec<u8>]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    keys.rooms_keep(room, from, frames);
                    Ok(())
                })
            })
        })
    }

    /// Every frame kept of `room`, in the order the device took them.
    pub fn read(&self, room: &str) -> Result<Vec<Vec<u8>>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.rooms_read(room)))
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
    /// under, and rows as a room frame spells them, its writer name 0 and every other writer by
    /// its tie (`crate::held::ROOMED`); its rows empty for a record its field no longer holds.
    pub fn held(
        &self,
        held: &[crate::push::HeldRow],
    ) -> Result<Vec<(sequence::Writer, Vec<u8>)>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        self.store.read(|txn| txn.atomic(|| txn.held_roomed(held)))
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded: the room frames and claims the push
    /// `mutation_id` carries, none once it settled.
    pub fn pushed(&self, mutation_id: &str) -> Result<Vec<crate::room::Pushed>, StorageError> {
        self.store.read(|txn| txn.queued_frames(mutation_id))
    }

    /// docs/spec/sync/peers.yaml, Released: what a room shows at the cells of the row `id` of
    /// `table`, by the id the store files it under, written into the row the device's reads see;
    /// whether the row moved.
    pub fn show(
        &self,
        table: &str,
        id: &str,
        cells: &[(String, crate::room::Shown)],
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.room_show(table, id, cells)))
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row landed; whether a
    /// room's render stands on it, which renders it again over that answer.
    pub fn landed(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.room_rowed(table, id))
    }

    /// docs/spec/sync/peers.yaml, Released: every row a room's render stands on, by table and the
    /// id the store files it under, which an open renders again from its room's frames.
    pub fn rows(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.room_rows(&identity))
        })
    }

    /// The device left `room`: its frames go.
    pub fn clear(&self, room: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    keys.rooms_clear(room);
                    Ok(())
                })
            })
        })
    }
}
