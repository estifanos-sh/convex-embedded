//! What a device's rooms hold (docs/spec/sync/peers.yaml, Room, Checked, Forked, Ranked,
//! Released; docs/spec/storage/durability.md, Marker), each room under the ordinal of its id, its
//! audience row's:
//!
//! - frames: `[RoomFrames][room][author][turn]` → whether the record holds a frame, then the
//!   frame's wire form (its signed header's bytes, its signature, and its writes by name where it
//!   holds its body) and its author's signature of the `rejected` verdict that names it, each
//!   where held. A frame decided is rewritten as its header or dropped in place, and a verdict
//!   outlives its frame until it retires, so the key goes once it holds neither. An author's last
//!   key is its turn in the room's vector, and the own author's names the turn, chain and fence
//!   this end resumes at (Forked keeps an author's last header), so no head is kept beside them; a
//!   reopen reads what the room holds undecided and the headers its chains still need, never its
//!   history.
//! - facts: `[RoomFacts][room][kind][key]` → one signed fact the room holds, overwritten in place
//!   and dropped as the fact goes: a membership delete by its statement's digest and an author's
//!   proof of least cut by the author;
//! - units: `[RoomUnits][room][table][row][unit]` → a fold unit's last landing in the room (its
//!   marks, its cells' sources, the rows it minted and the row's epoch it landed in), `table` the
//!   table's name ordinal, `row` packed as a document id is and `unit` empty for the row's plain
//!   fields or the collaborative field's name, overwritten in place as the unit lands again, so a
//!   landing writes one record however many came before it (docs/spec/sync/peers.yaml, Ranked).
//!
//! How a room's render left each row is the row's Origin `RemoteProjection` record
//! (`crate::types::Standing`), beside its landed copy (docs/spec/sync/peers.yaml, Released).

use super::Keys;
use super::key::Key;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::room::{Fact, Kept, Landed, Stored};

/// The record holds a frame.
const FRAMED: i64 = 1;

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::IncompatibleStore("a kept room record does not decode".to_owned())
}

impl Keys<'_> {
    fn room_prefix(&self, table: Table, room: &str) -> Result<Key, StorageError> {
        Ok(self.table(table).ordinal(self.ordinal(Kind::Room, room)?))
    }

    /// Writes `kept`'s frame record of `room`, or drops it where it holds neither a frame nor a
    /// verdict.
    pub(crate) fn room_frame_write(&mut self, room: &str, kept: &Kept) -> Result<(), StorageError> {
        let key = self
            .room_prefix(Table::RoomFrames, room)?
            .ordinal(kept.author)
            .ordinal(u64::from(kept.turn));
        if kept.frame.is_none() && kept.verdict.is_none() {
            self.delete(key);
            return Ok(());
        }
        let frame = kept.frame.as_deref().unwrap_or_default();
        let record = Record::with_capacity(frame.len() + 80)
            .int(if kept.frame.is_some() { FRAMED } else { 0 })
            .bytes(frame)
            .opt_bytes(kept.verdict.as_ref().map(<[u8; 64]>::as_slice));
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// Writes `fact` of `room` in place, or drops it.
    pub(crate) fn room_fact_write(&mut self, room: &str, fact: &Fact) -> Result<(), StorageError> {
        let key = self
            .room_prefix(Table::RoomFacts, room)?
            .tag(fact.kind)
            .bytes(&fact.key);
        match &fact.entry {
            Some(entry) => {
                let record = Record::with_capacity(entry.len() + 9).bytes(entry);
                self.write(key, record.into_bytes());
            }
            None => self.delete(key),
        }
        Ok(())
    }

    /// Writes `landed`, a fold unit's last landing in `room`, in place.
    pub(crate) fn room_unit_write(
        &mut self,
        room: &str,
        landed: &Landed,
    ) -> Result<(), StorageError> {
        let key = self
            .room_prefix(Table::RoomUnits, room)?
            .ordinal(self.ordinal(Kind::Table, &landed.table)?)
            .packed(&landed.row)
            .text(&landed.unit);
        let record = Record::with_capacity(landed.entry.len() + 9).bytes(&landed.entry);
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// The last landing `room` keeps of each fold unit `units` names by its row's table and id
    /// and its name, none where it keeps none: a point read a unit.
    pub(crate) fn room_units_read(
        &self,
        room: &str,
        units: &[(String, String, String)],
    ) -> Result<Vec<Option<Vec<u8>>>, StorageError> {
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(vec![None; units.len()]);
        };
        let mut read = Vec::with_capacity(units.len());
        for (table, row, unit) in units {
            let Some(table) = self.name(Kind::Table, table)? else {
                read.push(None);
                continue;
            };
            let key = self
                .table(Table::RoomUnits)
                .ordinal(ordinal)
                .ordinal(table)
                .packed(row)
                .text(unit);
            read.push(match self.read(key)? {
                Some(bytes) => Some(Values::new(&bytes).bytes()?.to_vec()),
                None => None,
            });
        }
        Ok(read)
    }

    /// Every frame record and fact kept of `room`, and, where `units`, every unit landing: its
    /// frames by author and turn, its facts by kind, its landings by row.
    pub(crate) fn room_read(&self, room: &str, units: bool) -> Result<Stored, StorageError> {
        let mut stored = Stored::default();
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(stored);
        };
        let frames = self.table(Table::RoomFrames).ordinal(ordinal);
        self.range(
            frames,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let author = fields.ordinal()?;
                let turn = u32::try_from(fields.ordinal()?).map_err(|_| corrupt())?;
                let mut values = Values::new(bytes);
                let holds = values.int()? == FRAMED;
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
                });
                Ok(true)
            },
        )?;
        let facts = self.table(Table::RoomFacts).ordinal(ordinal);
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
        let units = self.table(Table::RoomUnits).ordinal(ordinal);
        self.range(units, None, lsm::Order::Asc, usize::MAX, &mut |_, bytes| {
            stored.units.push(Values::new(bytes).bytes()?.to_vec());
            Ok(true)
        })?;
        Ok(stored)
    }

    /// Drops every record kept of `room`.
    pub(crate) fn rooms_clear(&mut self, room: &str) -> Result<(), StorageError> {
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(());
        };
        for table in [Table::RoomFrames, Table::RoomFacts, Table::RoomUnits] {
            let prefix = self.table(table).ordinal(ordinal);
            self.clear(&prefix);
        }
        Ok(())
    }
}
