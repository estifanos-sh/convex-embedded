use super::scoped;
use crate::keyspace::table::Table;
use crate::store::StorageError;

scoped! { Rooms }

/// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Marker
impl Rooms<'_> {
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

    /// docs/spec/sync/peers.yaml, Departed: what the decided moves of each row of `rows` leave in
    /// `room`, none where they leave nothing.
    pub fn moves(
        &self,
        room: &str,
        rows: &[(String, String)],
    ) -> Result<Vec<Option<Vec<u8>>>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let mut rows = rows
                    .iter()
                    .map(|(table, row)| (table.as_str(), row.as_str(), None));
                keys.room_rows_read(Table::RoomMoves, &identity, room, &mut rows)
            })
        })
    }

    /// docs/spec/sync/peers.yaml, Departed: whether `room` keeps what any decided move left.
    pub fn moved(&self, room: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.room_moved(&identity, room))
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

    /// docs/spec/sync/peers.yaml, Ranked: the last landing `room` keeps of each fold unit `units`
    /// names by its row's table and id and its name, none where it keeps none.
    pub fn units(
        &self,
        room: &str,
        units: &[(String, String, String)],
    ) -> Result<Vec<Option<Vec<u8>>>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let mut units = units
                    .iter()
                    .map(|(table, row, unit)| (table.as_str(), row.as_str(), Some(unit.as_str())));
                keys.room_rows_read(Table::RoomUnits, &identity, room, &mut units)
            })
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

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/durability.md, Marker: one taken
    /// batch of the room `room` in one commit: the frame records, facts and landings it changed
    /// (`keep`), and what it shows at the cells of each row of `rows`, written into the rows the
    /// device's reads see. Answers the rows that moved, by table and the id the store files them
    /// under, and the room records their held fields took and let go.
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
