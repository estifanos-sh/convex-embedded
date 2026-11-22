//! The device's held fields under hybrid H (`crate::held`), each under
//! `[identity][table][row][field]`:
//!
//! - head: `[FieldHeld]…` → the writer's index and counters;
//! - docs: `[FieldHeldDocs]…[container][doc][number]` → each container's router, index and
//!   directory, and its chunks, maps, id index chunks and keyed chunks, each in the codec as the
//!   deployment sent it;
//! - records: `[FieldHeldRecords]…[place][counter]` → a pending record as its row holds it, by its
//!   dot: place 0 this device's own, `1 + m` session member `m`'s.

use super::Keys;
use super::documents::read_id;
use super::fields::{FieldPlace, Place};
use super::names::Kind;
use super::table::Table;
use crate::error::StorageError;
use crate::held::{Doc, Dot, Flush, Place as Author, Stored};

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
