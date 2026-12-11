//! The device's held fields under hybrid H (`crate::held`), each under
//! `[identity][table][row][field]`:
//!
//! - head: `[FieldHeld]…` → the writer's index and counters;
//! - docs: `[FieldHeldDocs]…[container][doc][number]` → each container's router, index and
//!   directory, and its chunks, maps, id index chunks and keyed chunks, each in the codec as the
//!   deployment sent it;
//! - records: `[FieldHeldRecords]…[place][counter]` → a pending record as its row holds it, by its
//!   dot: place 0 this device's own, `1 + m` session member `m`'s.

use sequence::Writer;

use super::Keys;
use super::documents::read_id;
use super::fields::{FieldPlace, Place};
use super::key::Fields;
use super::names::Kind;
use super::table::Table;
use crate::error::StorageError;
use crate::held::{Doc, Dot, Draft, Flush, Kept, Place as Author, Stored, Tip};

/// What [`Keys::places_in`] hands each field: its place, its place's key bytes, and its first
/// entry's key past the place.
pub(crate) type Placed<'p> =
    dyn FnMut(FieldPlace, &[u8], Fields<'_>) -> Result<(), StorageError> + 'p;

impl Keys<'_> {
    fn held_doc_key(
        &self,
        place: Place<'_>,
        container: u32,
        doc: Doc,
        number: u32,
    ) -> Result<super::key::Key, StorageError> {
        Ok(self
            .place(Table::FieldHeldDocs, place)?
            .ordinal(u64::from(container))
            .tag(doc as u8)
            .fixed(&number.to_be_bytes()))
    }

    /// Writes what a held field changed since its last flush.
    pub(crate) fn held_write(
        &mut self,
        place: Place<'_>,
        flush: &Flush,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::FieldHeld, place)?;
        self.write(key, flush.head.clone());
        for (container, doc, number, bytes) in &flush.docs {
            let key = self.held_doc_key(place, *container, *doc, *number)?;
            match bytes {
                Some(bytes) => self.write(key, bytes.clone()),
                None => self.delete(key),
            }
        }
        for (dot, bytes) in &flush.records {
            let author = match dot.place {
                Author::Own => 0,
                Author::Member(member) => u64::from(member) + 1,
            };
            let key = self
                .place(Table::FieldHeldRecords, place)?
                .ordinal(author)
                .int(dot.counter);
            match bytes {
                Some(bytes) => self.write(key, bytes.clone()),
                None => self.delete(key),
            }
        }
        Ok(())
    }

    /// The held field's stored entries: its head, every doc, every pending record in counter
    /// order.
    pub(crate) fn held_read(&self, place: Place<'_>) -> Result<Option<Stored>, StorageError> {
        let key = self.place(Table::FieldHeld, place)?;
        let Some(head) = self.read(key)? else {
            return Ok(None);
        };
        let mut stored = Stored {
            head,
            docs: Vec::new(),
            records: Vec::new(),
        };
        let prefix = self.place(Table::FieldHeldDocs, place)?;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let container = u32::try_from(fields.ordinal()?)
                    .map_err(|_| unheld("a held doc's container"))?;
                let doc = Doc::decode(fields.tag()?).ok_or_else(|| unheld("a held doc's kind"))?;
                let number = fields
                    .fixed(4)?
                    .try_into()
                    .map(u32::from_be_bytes)
                    .map_err(|_| unheld("a held doc's number"))?;
                stored.docs.push((container, doc, number, value.to_vec()));
                Ok(true)
            },
        )?;
        let prefix = self.place(Table::FieldHeldRecords, place)?;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let author = match fields.ordinal()? {
                    0 => Author::Own,
                    member => Author::Member(
                        u32::try_from(member - 1).map_err(|_| unheld("a held record's place"))?,
                    ),
                };
                let counter = fields.int()?;
                stored.records.push((
                    Dot {
                        place: author,
                        counter,
                    },
                    value.to_vec(),
                ));
                Ok(true)
            },
        )?;
        Ok(Some(stored))
    }

    /// Every held field `identity` keeps, by its place.
    pub(crate) fn held_places(&self, identity: &str) -> Result<Vec<FieldPlace>, StorageError> {
        let mut out = Vec::new();
        let prefix = self.scoped(Table::FieldHeld, identity)?;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let table = self.named(Kind::Table, fields.ordinal()?)?;
                let id = read_id(&mut fields, &table)?;
                let field = self.named(Kind::Field, fields.ordinal()?)?;
                out.push((table, id, field));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    pub(crate) fn held_owned(&self, identity: &str) -> Result<Vec<FieldPlace>, StorageError> {
        let mut own = Vec::new();
        self.held_recorded(identity, &mut |at, owned| {
            if owned {
                own.push(at);
            }
        })?;
        Ok(own)
    }

    /// Each held field of `identity` that holds a pending record, by its place, and whether one
    /// of them is its own.
    pub(crate) fn held_recorded(
        &self,
        identity: &str,
        each: &mut dyn FnMut(FieldPlace, bool),
    ) -> Result<(), StorageError> {
        self.places_in(Table::FieldHeldRecords, identity, &mut |at, _, mut rest| {
            each(at, rest.ordinal()? == 0);
            Ok(())
        })
    }

    /// Each field `table` keeps an entry of under `identity`, keyed by its place first: its place,
    /// that place's key bytes, and its first entry's key past the place. One seek a field, past
    /// the entries of the one before, so a walk costs the fields, never their entries.
    pub(crate) fn places_in(
        &self,
        table: Table,
        identity: &str,
        each: &mut Placed<'_>,
    ) -> Result<(), StorageError> {
        let prefix = self.scoped(table, identity)?;
        let mut floor = prefix.as_bytes().to_vec();
        loop {
            let mut first = None;
            self.range_from(
                &prefix,
                &floor,
                None,
                lsm::Order::Asc,
                1,
                lsm::Admit::Cache,
                &mut |mut fields, _| {
                    let rest = fields.rest();
                    let table = self.named(Kind::Table, fields.ordinal()?)?;
                    let id = read_id(&mut fields, &table)?;
                    let field = self.named(Kind::Field, fields.ordinal()?)?;
                    let place = rest
                        .len()
                        .checked_sub(fields.rest().len())
                        .and_then(|at| rest.get(..at))
                        .unwrap_or_default()
                        .to_vec();
                    each((table, id, field), &place, fields)?;
                    first = Some(place);
                    Ok(false)
                },
            )?;
            let Some(place) = first else {
                return Ok(());
            };
            floor = super::key::Key::past(prefix.clone().fixed(&place).as_bytes());
        }
    }

    /// Those of `writers` some held field of `identity` holds an own pending record of, answered
    /// or not, each once, by the writer the record was minted under (docs/spec/sync/reclaim.yaml,
    /// Owners): of each field holding an own record, only the counters its head's owners give one
    /// of `writers` are read, ended once every one of `writers` was seen.
    pub(crate) fn held_writers(
        &self,
        identity: &str,
        writers: &[Writer],
    ) -> Result<Vec<Writer>, StorageError> {
        let mut places: Vec<Vec<u8>> = Vec::new();
        self.places_in(
            Table::FieldHeldRecords,
            identity,
            &mut |_, place, mut rest| {
                if rest.ordinal()? == 0 {
                    places.push(place.to_vec());
                }
                Ok(())
            },
        )?;
        let mut holding = Vec::new();
        for place in places {
            let head = self.scoped(Table::FieldHeld, identity)?.fixed(&place);
            let Some(head) = self.read(head)? else {
                continue;
            };
            let tip = Tip::decode(&head)?;
            let mut ranges = Vec::new();
            let mut from = i64::MIN;
            for retired in &tip.owners.retired {
                ranges.push((from, retired.through, retired.writer));
                from = retired.through;
            }
            if let Some(writer) = tip.owners.writer {
                ranges.push((from, i64::MAX, writer));
            }
            for (from, through, owner) in ranges {
                if !writers.contains(&owner) || holding.contains(&owner) {
                    continue;
                }
                let own = self
                    .scoped(Table::FieldHeldRecords, identity)?
                    .fixed(&place)
                    .ordinal(0);
                let after = (from != i64::MIN).then(|| own.clone().int(from).into_bytes());
                self.range(
                    own,
                    after.as_deref(),
                    lsm::Order::Asc,
                    usize::MAX,
                    &mut |mut key, bytes| {
                        if key.int()? > through {
                            return Ok(false);
                        }
                        let writer = if tip.containers {
                            Draft::decode(bytes).map(|record| record.writer)
                        } else {
                            Kept::decode(bytes)
                                .map(|record| record.minted.and_then(|minted| minted.writer))
                        }
                        .map_err(|refusal| StorageError::unread("a held record", &refusal))?;
                        if writer == Some(owner) {
                            holding.push(owner);
                            return Ok(false);
                        }
                        Ok(true)
                    },
                )?;
            }
            if holding.len() == writers.len() {
                break;
            }
        }
        Ok(holding)
    }

    /// Takes the held field out of the store.
    pub(crate) fn held_clear(&mut self, place: Place<'_>) -> Result<(), StorageError> {
        let key = self.place(Table::FieldHeld, place)?;
        self.delete(key);
        for table in [Table::FieldHeldDocs, Table::FieldHeldRecords] {
            let prefix = self.place(table, place)?;
            let end = prefix.end();
            self.delete_range(prefix.into_bytes(), end);
        }
        Ok(())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld(what: &'static str) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: "no such entry".to_owned(),
    }
}
