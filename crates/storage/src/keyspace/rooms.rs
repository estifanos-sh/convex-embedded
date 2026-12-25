//! docs/spec/sync/peers.yaml, Room, Checked, Forked, Ranked, Committed, Stored, Kept;
//! docs/spec/storage/durability.md, Marker; docs/spec/sync/auth/partitions.yaml, Clear;
//! docs/spec/sync/peers.yaml, Committed
//! docs/spec/storage/layout.md, `RoomKeys`

use super::Keys;
use super::key::Key;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::room::{Answer, Fact, Keep, Kept, Stored, Unswitched, Verdict};
use value::Reader;

const FRAMED: i64 = 1;
/// docs/spec/storage/layout.md, `RoomKeys`
const BY_ROW: u8 = 0;
/// docs/spec/storage/layout.md, `RoomKeys`
const BY_ROOM: u8 = 1;
/// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/queries/watches.yaml, Rebuilt
const SHOWN: u8 = 2;
/// docs/spec/sync/peers.yaml, Kept
const OWED: i64 = 2;
/// docs/spec/sync/peers.yaml, Unsigned
const UNSIGNED: i64 = 4;

/// docs/spec/sync/peers.yaml, Unsigned
type Owed<'a> = dyn FnMut(&[u8]) -> Result<Vec<u32>, StorageError> + 'a;

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::corrupt(
        "a kept room record",
        "a kept room record does not decode".to_owned(),
    )
}

/// docs/spec/sync/peers.yaml, Kept
fn verdicts(kept: Option<&[u8]>) -> Result<Vec<Verdict>, StorageError> {
    kept.map_or_else(
        || Ok(Vec::new()),
        |kept| Reader::whole(kept, |input| input.list(&mut Verdict::decode)).map_err(|_| corrupt()),
    )
}

/// docs/spec/sync/peers.yaml, Own, Unsigned
fn flagged(answer: &Answer) -> (i64, Option<Vec<u8>>) {
    match answer {
        Answer::Heard => (0, None),
        Answer::Owed => (OWED, None),
        Answer::Unsigned(units) => {
            let mut out = value::Writer::new();
            Verdict::units(&mut out, units);
            (UNSIGNED, Some(out.finish()))
        }
    }
}

/// docs/spec/sync/peers.yaml, Own, Unsigned
fn answer(flags: i64, units: Option<&[u8]>) -> Result<Answer, StorageError> {
    match (flags & !FRAMED, units) {
        (0, None) => Ok(Answer::Heard),
        (OWED, None) => Ok(Answer::Owed),
        (UNSIGNED, Some(units)) => Reader::whole(units, |input| input.list(&mut Reader::u32))
            .map(Answer::Unsigned)
            .map_err(|_| corrupt()),
        _ => Err(corrupt()),
    }
}

/// docs/spec/storage/layout.md, `RoomKeys`
pub(crate) fn frame_record(kept: &Kept) -> Option<Vec<u8>> {
    if kept.frame.is_none() && kept.verdicts.is_empty() {
        return None;
    }
    let frame = kept.frame.as_deref().unwrap_or_default();
    let (said, units) = flagged(&kept.answer);
    let flags = if kept.frame.is_some() { FRAMED } else { 0 } | said;
    let verdicts = (!kept.verdicts.is_empty()).then(|| {
        let mut out = value::Writer::new();
        out.list(&kept.verdicts, &mut |out, verdict| verdict.encode(out));
        out.finish()
    });
    Some(
        Record::with_capacity(frame.len() + 80)
            .int(flags)
            .bytes(frame)
            .opt_bytes(verdicts.as_deref())
            .opt_bytes(units.as_deref())
            .into_bytes(),
    )
}

impl Keys<'_> {
    fn room_prefix(&self, table: Table, identity: &str, room: &str) -> Result<Key, StorageError> {
        Ok(self
            .scoped(table, identity)?
            .ordinal(self.ordinal(Kind::Room, room)?))
    }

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
        match frame_record(kept) {
            Some(record) => self.write(key, record),
            None => self.delete(key),
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Own, Unsigned
    pub(crate) fn room_answered(
        &mut self,
        identity: &str,
        room: &str,
        (author, turn): (u64, u32),
        owing: &mut Owed<'_>,
    ) -> Result<(Vec<u32>, Option<Vec<u8>>), StorageError> {
        let Some(prefix) = self.room_held(Table::RoomFrames, identity, room)? else {
            return Ok((Vec::new(), None));
        };
        let key = prefix.ordinal(author).ordinal(u64::from(turn));
        let Some(bytes) = self.read(key.clone())? else {
            return Ok((Vec::new(), None));
        };
        let mut values = Values::new(&bytes);
        let flags = values.int()?;
        let frame = values.bytes()?;
        let signed = values.opt_bytes()?;
        let mut units = if flags & FRAMED == 0 {
            Vec::new()
        } else {
            owing(frame)?
        };
        if !units.is_empty() {
            for verdict in verdicts(signed)? {
                units.retain(|unit| !verdict.units.contains(unit));
            }
        }
        if flags & OWED == 0 && units.is_empty() {
            return Ok((units, None));
        }
        let answer = if units.is_empty() {
            Answer::Heard
        } else {
            Answer::Unsigned(units.clone())
        };
        let (said, owed) = flagged(&answer);
        let record = Record::with_capacity(frame.len() + 80)
            .int(flags & FRAMED | said)
            .bytes(frame)
            .opt_bytes(signed)
            .opt_bytes(owed.as_deref())
            .into_bytes();
        self.write(key, record.clone());
        Ok((units, Some(record)))
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(crate) fn room_verdicts(
        &self,
        identity: &str,
        room: &str,
        (author, turn): (u64, u32),
    ) -> Result<Vec<Verdict>, StorageError> {
        let Some(prefix) = self.room_held(Table::RoomFrames, identity, room)? else {
            return Ok(Vec::new());
        };
        let Some(bytes) = self.read(prefix.ordinal(author).ordinal(u64::from(turn)))? else {
            return Ok(Vec::new());
        };
        let mut values = Values::new(&bytes);
        values.int()?;
        values.bytes()?;
        verdicts(values.opt_bytes()?)
    }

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

    /// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/sync/peers.yaml, Switched
    pub(crate) fn room_switch(
        &mut self,
        identity: &str,
        room: &str,
        (table, row): (&str, &str),
    ) -> Result<(), StorageError> {
        let key = self
            .scoped(Table::RoomSwitched, identity)?
            .ordinal(self.ordinal(Kind::Room, room)?)
            .text(table)
            .text(row);
        if self.read(&key)?.is_none() {
            self.write(key, Vec::new());
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn room_shown_in(
        &mut self,
        identity: &str,
        table: &str,
    ) -> Result<bool, StorageError> {
        let prefix = (self.scoped(Table::RoomRowed, identity)?)
            .tag(SHOWN)
            .text(table);
        self.held(&prefix)
    }

    /// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/sync/peers.yaml, Switched
    pub(crate) fn room_rowed(
        &mut self,
        identity: &str,
        room: &str,
        (table, row): (&str, &str),
        rowed: bool,
    ) -> Result<(), StorageError> {
        let ordinal = if rowed {
            Some(self.ordinal(Kind::Room, room)?)
        } else {
            self.name(Kind::Room, room)?
        };
        let Some(ordinal) = ordinal else {
            return Ok(());
        };
        let head = self.scoped(Table::RoomRowed, identity)?;
        let key = head
            .clone()
            .tag(BY_ROW)
            .text(table)
            .text(row)
            .ordinal(ordinal);
        let filed = head.tag(BY_ROOM).ordinal(ordinal).text(table).text(row);
        match (rowed, self.read(&key)?.is_some()) {
            (true, false) => {
                self.write(key, Vec::new());
                self.write(filed, Vec::new());
            }
            (false, true) => {
                self.delete(key);
                self.delete(filed);
            }
            (true, true) | (false, false) => {}
        }
        Ok(())
    }

    /// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn room_show(
        &mut self,
        identity: &str,
        room: &str,
        (table, row): (&str, &str),
        shown: bool,
    ) -> Result<(), StorageError> {
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(());
        };
        let key = self
            .scoped(Table::RoomRowed, identity)?
            .tag(SHOWN)
            .text(table)
            .text(row)
            .ordinal(ordinal);
        match (shown, self.read(&key)?.is_some()) {
            (true, false) => self.write(key, Vec::new()),
            (false, true) => self.delete(key),
            (true, true) | (false, false) => {}
        }
        Ok(())
    }

    /// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/sync/peers.yaml, Room, Switched
    pub(crate) fn room_unrow(&mut self, identity: &str, room: &str) -> Result<(), StorageError> {
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(());
        };
        let head = self.scoped(Table::RoomRowed, identity)?;
        let prefix = head.clone().tag(BY_ROOM).ordinal(ordinal);
        let mut rows = Vec::new();
        self.range(
            prefix.clone(),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                rows.push((fields.text()?, fields.text()?));
                Ok(true)
            },
        )?;
        for (table, row) in rows {
            for by in [BY_ROW, SHOWN] {
                self.delete(
                    head.clone()
                        .tag(by)
                        .text(&table)
                        .text(&row)
                        .ordinal(ordinal),
                );
            }
        }
        self.clear(&prefix);
        Ok(())
    }

    /// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/sync/peers.yaml, Switched, Scope
    pub(crate) fn room_rowing(
        &self,
        identity: &str,
        (table, row): (&str, &str),
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self
            .scoped(Table::RoomRowed, identity)?
            .tag(BY_ROW)
            .text(table)
            .text(row);
        let mut ordinals = Vec::new();
        self.room_entries(prefix, &mut |fields| {
            ordinals.push(fields.ordinal()?);
            Ok(())
        })?;
        ordinals
            .into_iter()
            .map(|ordinal| self.named(Kind::Room, ordinal))
            .collect()
    }

    /// docs/spec/storage/layout.md, `RoomKeys`
    /// docs/spec/storage/layout.md, `RoomKeys`
    fn room_entries(
        &self,
        prefix: Key,
        visit: &mut dyn FnMut(&mut super::key::Fields<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                #[cfg(feature = "counters")]
                crate::ROWED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                visit(&mut fields)?;
                Ok(true)
            },
        )
    }

    /// docs/spec/storage/layout.md, `RoomKeys`
    pub(crate) fn room_rowed_rows(
        &self,
        identity: &str,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let prefix = self.scoped(Table::RoomRowed, identity)?.tag(BY_ROW);
        let mut rows: Vec<(String, String)> = Vec::new();
        self.room_entries(prefix, &mut |fields| {
            let row = (fields.text()?, fields.text()?);
            if rows.last() != Some(&row) {
                rows.push(row);
            }
            Ok(())
        })?;
        Ok(rows)
    }

    /// docs/spec/storage/layout.md, `RoomKeys`
    #[cfg(feature = "counters")]
    pub(crate) fn room_links(
        &self,
        identity: &str,
        room: &str,
        (table, row): (&str, &str),
    ) -> Result<bool, StorageError> {
        let Some(ordinal) = self.name(Kind::Room, room)? else {
            return Ok(false);
        };
        let key = self
            .scoped(Table::RoomRowed, identity)?
            .tag(BY_ROW)
            .text(table)
            .text(row)
            .ordinal(ordinal);
        Ok(self.read(&key)?.is_some())
    }

    /// docs/spec/storage/layout.md, `RoomKeys`
    pub(crate) fn room_kept(
        &self,
        identity: &str,
        (table, row): (&str, &str),
    ) -> Result<bool, StorageError> {
        let prefix = self
            .scoped(Table::RoomRowed, identity)?
            .tag(BY_ROW)
            .text(table)
            .text(row);
        let mut rowed = false;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            #[cfg(feature = "counters")]
            crate::ROWED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            rowed = true;
            Ok(false)
        })?;
        Ok(rowed)
    }

    /// docs/spec/storage/layout.md, `RoomKeys`; docs/spec/sync/peers.yaml, Replaced
    pub(crate) fn room_unswitch(
        &mut self,
        identity: &str,
        rooms: &[String],
    ) -> Result<Unswitched, StorageError> {
        let mut held = std::collections::BTreeMap::new();
        for room in rooms {
            if let Some(ordinal) = self.name(Kind::Room, room)? {
                held.insert(ordinal, room.as_str());
            }
        }
        let mut unswitched = Unswitched::default();
        let prefix = self.scoped(Table::RoomSwitched, identity)?;
        let mut any = false;
        self.range(
            prefix.clone(),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                any = true;
                let room = held.get(&fields.ordinal()?).copied();
                let row = (fields.text()?, fields.text()?);
                match room {
                    Some(room) => unswitched
                        .rooms
                        .entry(room.to_owned())
                        .or_default()
                        .push(row),
                    None => unswitched.unheld.push(row),
                }
                Ok(true)
            },
        )?;
        if any {
            self.clear(&prefix);
        }
        Ok(unswitched)
    }

    fn room_entry(&mut self, key: Key, entry: Option<&[u8]>) {
        match entry {
            Some(entry) => {
                let record = Record::with_capacity(entry.len() + 9).bytes(entry);
                self.write(key, record.into_bytes());
            }
            None => self.delete(key),
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn room_framed(&self, identity: &str) -> Result<Vec<String>, StorageError> {
        let mut rooms: Vec<u64> = Vec::new();
        self.range(
            self.scoped(Table::RoomFrames, identity)?,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let room = fields.ordinal()?;
                if Values::new(bytes).int()? & FRAMED != 0 && rooms.last() != Some(&room) {
                    rooms.push(room);
                }
                Ok(true)
            },
        )?;
        rooms
            .into_iter()
            .map(|room| self.named(Kind::Room, room))
            .collect()
    }

    pub(crate) fn room_read(&self, identity: &str, room: &str) -> Result<Stored, StorageError> {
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
                stored.frames.push(Kept {
                    author,
                    turn,
                    frame: holds.then(|| frame.to_vec()),
                    verdicts: verdicts(values.opt_bytes()?)?,
                    answer: answer(flags, values.opt_bytes()?)?,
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
        Ok(stored)
    }

    /// docs/spec/sync/peers.yaml, Forked, Committed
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

    /// docs/spec/sync/peers.yaml, Room, Forked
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

    pub(crate) fn rooms_clear(&mut self, identity: &str, room: &str) -> Result<(), StorageError> {
        for table in [Table::RoomFrames, Table::RoomFacts] {
            if let Some(prefix) = self.room_held(table, identity, room)? {
                self.clear(&prefix);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First
    fn sourced_key(
        &self,
        identity: &str,
        digest: &[u8; 32],
        (table, row): (&str, &str),
    ) -> Result<Key, StorageError> {
        let key = self.scoped(Table::Sourced, identity)?.fixed(digest);
        Ok(self.table_named(key, table)?.packed(row))
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First
    pub(crate) fn sourced_write(
        &mut self,
        identity: &str,
        digest: &[u8; 32],
        row: (&str, &str),
        landed: bool,
    ) -> Result<(), StorageError> {
        let key = self.sourced_key(identity, digest, row)?;
        if landed {
            self.write(key, Vec::new());
        } else {
            self.delete(key);
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First
    pub(crate) fn sourced(
        &mut self,
        identity: &str,
        digest: &[u8; 32],
    ) -> Result<Vec<(String, String)>, StorageError> {
        let prefix = self.scoped(Table::Sourced, identity)?.fixed(digest);
        let keys = &*self;
        let mut rows = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                rows.push((keys.table_of(&mut fields)?, fields.packed()?));
                Ok(true)
            },
        )?;
        Ok(rows)
    }
}
