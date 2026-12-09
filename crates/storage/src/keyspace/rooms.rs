//! What a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked, Ranked,
//! Released; docs/spec/storage/durability.md, Marker), each room under the partition's identity
//! ordinal, as every partition's table is, so a clear lets go of exactly the partition's rooms
//! (docs/spec/sync/auth/partitions.yaml, Clear), then the ordinal of the room's id, its audience
//! row's:
//!
//! - frames: `[RoomFrames][identity][room][author][turn]` → its flags (whether the record holds a
//!   frame, and whether it is this device's own frame whose record's answer has not come, which
//!   the settle of that record's push clears in its commit), then the frame's wire form (its signed header's bytes, its signature, and its writes by name where it
//!   holds its body) and its author's signature of the `rejected` verdict that names it, each
//!   where held. A frame decided is rewritten as its header or dropped in place, and a verdict
//!   outlives its frame until it retires, so the key goes once it holds neither. An author's last
//!   key is its turn in the room's vector, and the own author's names the turn, chain and fence
//!   this end resumes at (Forked keeps an author's last header), so no head is kept beside them; a
//!   reopen reads what the room holds undecided and the headers its chains still need, never its
//!   history.
//! - facts: `[RoomFacts][identity][room][kind][key]` → one signed fact the room holds, overwritten in place
//!   and dropped as the fact goes: a membership delete by its statement's digest and an author's
//!   proof of least cut by the author;
//! - units: `[RoomUnits][identity][room][table][row][unit]` → a fold unit's last landing in the room (its
//!   marks, its cells' sources, the rows it minted and the row's epoch it landed in), `table` the
//!   table's name ordinal, `row` packed as a document id is and `unit` empty for the row's plain
//!   fields or the collaborative field's name, overwritten in place as the unit lands again, so a
//!   landing writes one record however many came before it (docs/spec/sync/peers.yaml, Ranked); the
//!   plain unit's landing states the row's epoch, the decided moves' one trace
//!   (docs/spec/sync/peers.yaml, Departed).
//!
//! How a room's render left each row is the row's Origin `RemoteProjection` record
//! (`crate::types::Standing`), beside its landed copy (docs/spec/sync/peers.yaml, Released).

use super::Keys;
use super::key::Key;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::room::{Fact, Keep, Kept, Landed, Stored};

/// The record holds a frame.
const FRAMED: i64 = 1;
/// docs/spec/sync/peers.yaml, Released: the frame is this device's own, its record owed its
/// answer.
const OWED: i64 = 2;

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::IncompatibleStore("a kept room record does not decode".to_owned())
}

impl Keys<'_> {
    fn room_prefix(&self, table: Table, identity: &str, room: &str) -> Result<Key, StorageError> {
        Ok(self
            .scoped(table, identity)?
            .ordinal(self.ordinal(Kind::Room, room)?))
    }

    /// `table`'s prefix of `room` in `identity`'s partition, none where no record names the room.
    fn room_held(
        &self,
        table: Table,
        identity: &str,
        room: &str,
    ) -> Result<Option<Key>, StorageError> {
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(None);
        };
        Ok(Some(self.scoped(table, identity)?.ordinal(ordinal)))
    }

    /// Writes what `room` changed since the store last took it, each record in place.
    pub(crate) fn room_keep(
        &mut self,
        identity: &str,
        room: &str,
        keep: &Keep,
    ) -> Result<(), StorageError> {
        for kept in &keep.frames {
            self.room_frame_write(identity, room, kept)?;
        }
        for fact in &keep.facts {
            self.room_fact_write(identity, room, fact)?;
        }
        Ok(())
    }

    /// Writes `kept`'s frame record of `room`, or drops it where it holds neither a frame nor a
    /// verdict.
    pub(crate) fn room_frame_write(
        &mut self,
        identity: &str,
        room: &str,
        kept: &Kept,
    ) -> Result<(), StorageError> {
        let key = self
            .room_prefix(Table::RoomFrames, identity, room)?
            .ordinal(kept.author)
            .ordinal(u64::from(kept.turn));
        if kept.frame.is_none() && kept.verdict.is_none() {
            self.delete(key);
            return Ok(());
        }
        let frame = kept.frame.as_deref().unwrap_or_default();
        let flags =
            if kept.frame.is_some() { FRAMED } else { 0 } | if kept.owed { OWED } else { 0 };
        let record = Record::with_capacity(frame.len() + 80)
            .int(flags)
            .bytes(frame)
            .opt_bytes(kept.verdict.as_ref().map(<[u8; 64]>::as_slice));
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the answer of the record whose push carried
    /// `author`'s frame at `turn` in `room` came, in its settle's commit: the frame's record owes
    /// it no more.
    pub(crate) fn room_answered(
        &mut self,
        identity: &str,
        room: &str,
        (author, turn): (u64, u32),
    ) -> Result<(), StorageError> {
        let Some(prefix) = self.room_held(Table::RoomFrames, identity, room)? else {
            return Ok(());
        };
        let key = prefix.ordinal(author).ordinal(u64::from(turn));
        let Some(bytes) = self.read(key.clone())? else {
            return Ok(());
        };
        let mut values = Values::new(&bytes);
        let flags = values.int()?;
        if flags & OWED == 0 {
            return Ok(());
        }
        let frame = values.bytes()?;
        let verdict = values.opt_bytes()?;
        let record = Record::with_capacity(frame.len() + 80)
            .int(flags & !OWED)
            .bytes(frame)
            .opt_bytes(verdict);
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// Writes `fact` of `room` in place, or drops it.
    pub(crate) fn room_fact_write(
        &mut self,
        identity: &str,
        room: &str,
        fact: &Fact,
    ) -> Result<(), StorageError> {
        let key = self
            .room_prefix(Table::RoomFacts, identity, room)?
            .tag(fact.kind)
            .bytes(&fact.key);
        self.room_entry(key, fact.entry.as_deref());
        Ok(())
    }

    /// Writes `entry` at `key` in place, or drops the key.
    fn room_entry(&mut self, key: Key, entry: Option<&[u8]>) {
        match entry {
            Some(entry) => {
                let record = Record::with_capacity(entry.len() + 9).bytes(entry);
                self.write(key, record.into_bytes());
            }
            None => self.delete(key),
        }
    }

    /// Writes `landed`, a fold unit's last landing in `room`, in place.
    pub(crate) fn room_unit_write(
        &mut self,
        identity: &str,
        room: &str,
        landed: &Landed,
    ) -> Result<(), StorageError> {
        let key = self
            .room_prefix(Table::RoomUnits, identity, room)?
            .ordinal(self.ordinal(Kind::Table, &landed.table)?)
            .packed(&landed.row)
            .text(&landed.unit);
        self.room_entry(key, Some(&landed.entry));
        Ok(())
    }

    /// The last landing `room` keeps of each fold unit `units` names by its row's table and id
    /// and its name: a point read each, none where it keeps none.
    pub(crate) fn room_units_read(
        &self,
        identity: &str,
        room: &str,
        units: &mut dyn ExactSizeIterator<Item = (&str, &str, &str)>,
    ) -> Result<Vec<Option<Vec<u8>>>, StorageError> {
        let rows = units;
        let Some(prefix) = self.room_held(Table::RoomUnits, identity, room)? else {
            return Ok(vec![None; rows.len()]);
        };
        let mut read = Vec::with_capacity(rows.len());
        for (table, row, unit) in rows {
            let Some(table) = self.name(Kind::Table, table)? else {
                read.push(None);
                continue;
            };
            let key = prefix.clone().ordinal(table).packed(row).text(unit);
            read.push(match self.read(key)? {
                Some(bytes) => Some(Values::new(&bytes).bytes()?.to_vec()),
                None => None,
            });
        }
        Ok(read)
    }

    /// Every frame record and fact kept of `room`, and, where `units`, every unit landing: its
    /// frames by author and turn, its facts by kind, its landings by row.
    pub(crate) fn room_read(
        &self,
        identity: &str,
        room: &str,
        units: bool,
    ) -> Result<Stored, StorageError> {
        let mut stored = Stored::default();
        let Some(frames) = self.room_held(Table::RoomFrames, identity, room)? else {
            return Ok(stored);
        };
        self.range(
            frames,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let author = fields.ordinal()?;
                let turn = u32::try_from(fields.ordinal()?).map_err(|_| corrupt())?;
                let mut values = Values::new(bytes);
                let flags = values.int()?;
                let holds = flags & FRAMED != 0;
                let frame = values.bytes()?;
                let verdict = match values.opt_bytes()? {
                    Some(signature) => {
                        Some(<[u8; 64]>::try_from(signature).map_err(|_| corrupt())?)
                    }
                    None => None,
                };
                stored.frames.push(Kept {
                    author,
                    turn,
                    frame: holds.then(|| frame.to_vec()),
                    verdict,
                    owed: flags & OWED != 0,
                });
                Ok(true)
            },
        )?;
        let Some(facts) = self.room_held(Table::RoomFacts, identity, room)? else {
            return Ok(stored);
        };
        self.range(
            facts,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let kind = fields.tag()?;
                let entry = Values::new(bytes).bytes()?.to_vec();
                stored.facts.push((kind, entry));
                Ok(true)
            },
        )?;
        if !units {
            return Ok(stored);
        }
        let Some(units) = self.room_held(Table::RoomUnits, identity, room)? else {
            return Ok(stored);
        };
        self.range(units, None, lsm::Order::Asc, usize::MAX, &mut |_, bytes| {
            stored.units.push(Values::new(bytes).bytes()?.to_vec());
            Ok(true)
        })?;
        Ok(stored)
    }

    /// docs/spec/sync/peers.yaml, Forked, Released: every frame record of `author` in `room`, by
    /// turn, as the store keeps it: the author's undecided frames and the headers its chain still
    /// needs, so a range bounded by what the room holds undecided, never its history.
    pub(crate) fn room_own(
        &self,
        identity: &str,
        room: &str,
        author: u64,
    ) -> Result<Vec<(u64, Vec<u8>)>, StorageError> {
        let mut own = Vec::new();
        let Some(frames) = self.room_held(Table::RoomFrames, identity, room)? else {
            return Ok(own);
        };
        self.range(
            frames.ordinal(author),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                own.push((fields.ordinal()?, bytes.to_vec()));
                Ok(true)
            },
        )?;
        Ok(own)
    }

    /// docs/spec/sync/peers.yaml, Room, Forked: every record kept of `room` in `identity`'s
    /// partition dropped but `author`'s frame records, read from the store in this transaction:
    /// the own frames a queued push still carries stay whole, so a refusal of it after the clear
    /// still has its frame to sign the verdict of, and the own last stays, so the own chain resumes
    /// past it whether or not the room's order is resident.
    pub(crate) fn room_clear_but(
        &mut self,
        identity: &str,
        room: &str,
        author: u64,
    ) -> Result<(), StorageError> {
        let own = self.room_own(identity, room, author)?;
        self.rooms_clear(identity, room)?;
        self.room_own_write(identity, room, author, &own)
    }

    /// Writes `own`, records of `author` in `room` as [`Self::room_own`] read them, back in place.
    pub(crate) fn room_own_write(
        &mut self,
        identity: &str,
        room: &str,
        author: u64,
        own: &[(u64, Vec<u8>)],
    ) -> Result<(), StorageError> {
        if own.is_empty() {
            return Ok(());
        }
        let prefix = self
            .room_prefix(Table::RoomFrames, identity, room)?
            .ordinal(author);
        for (turn, bytes) in own {
            self.write(prefix.clone().ordinal(*turn), bytes.clone());
        }
        Ok(())
    }

    /// Drops every record kept of `room` in `identity`'s partition.
    pub(crate) fn rooms_clear(&mut self, identity: &str, room: &str) -> Result<(), StorageError> {
        for table in [Table::RoomFrames, Table::RoomFacts, Table::RoomUnits] {
            if let Some(prefix) = self.room_held(table, identity, room)? {
                self.clear(&prefix);
            }
        }
        Ok(())
    }
}
