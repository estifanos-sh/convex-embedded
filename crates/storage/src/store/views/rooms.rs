use super::scoped;
use crate::store::StorageError;

scoped! { Rooms }

/// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Marker
impl Rooms<'_> {
    /// Keeps the frame records `frames`, the facts `facts` and the unit landings `units` of the
    /// room `room` (its audience row's id), each written or dropped in place, in one commit.
    pub fn keep(
        &self,
        room: &str,
        frames: &[crate::room::Kept],
        facts: &[crate::room::Fact],
        units: &[crate::room::Landed],
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    for kept in frames {
                        keys.room_frame_write(room, kept)?;
                    }
                    for fact in facts {
                        keys.room_fact_write(room, fact)?;
                    }
                    for landed in units {
                        keys.room_unit_write(room, landed)?;
                    }
                    Ok(())
                })
            })
        })
    }

    /// Every frame record, fact and unit landing kept of `room`.
    pub fn read(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.room_read(room)))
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

    /// docs/spec/sync/peers.yaml, Released: what a room shows at the cells of the row `id` of
    /// `table`, by the id the store files it under, written into the row the device's reads see:
    /// whether the row moved, and the room records its held fields took and let go.
    pub fn show(
        &self,
        table: &str,
        id: &str,
        cells: &[(String, crate::room::Shown)],
    ) -> Result<crate::Rendered, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.room_show(table, id, cells)))
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row landed; where a
    /// room's render stands on it, or a room holds a frame of it (`holds`), it shows this
    /// device's own writes alone over that answer until the device is offline again, rendered
    /// again over it; answers whether it does.
    pub fn landed(&self, table: &str, id: &str, holds: bool) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.room_landed(table, id, holds)))
    }

    /// docs/spec/sync/peers.yaml, Released: whether the row shows this device's own writes alone
    /// over its landed answer.
    pub fn switched(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.room_switched(table, id))
    }

    /// docs/spec/sync/peers.yaml, Released: the device went offline: every row that showed its own
    /// writes alone over its answer shows its room's frames again; answers those rows.
    pub fn unswitch(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.room_rows(true)))
    }

    /// docs/spec/sync/peers.yaml, Released: every row a room's render stands on, by table and the
    /// id the store files it under, which an open renders again from its room's frames.
    pub fn rows(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.store.read(|txn| txn.room_rows(false))
    }

    /// The device left `room`: its frames go.
    pub fn clear(&self, room: &str) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.driver.keys(&mut |keys| keys.rooms_clear(room))))
    }
}
