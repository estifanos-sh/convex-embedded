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
