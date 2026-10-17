//! The device's collaborative fields (`crate::fields`), each under `[identity][table][row][field]`:
//!
//! - meta: `[FieldMeta]…` → the field's meta;
//! - pages (architecture v2 §6.1): `[FieldOrder]…[generation][key]` → an order page
//!   of its canonical version, `[FieldView]…[generation][key]` → a view page, each at its key (its
//!   position and the version that wrote it);
//! - reclaim list: `[FieldGone]…[version][n]` → a page row or a generation's range the step at
//!   that version stopped reaching, deleted by the next step;
//! - records: `[FieldPending]…[counter]` → one of this replica's records as the field keeps it;
//! - steps: `[FieldSteps]…[version]` → a canonical step past the field's checkpoint, which an
//!   open replays on its pages;
//!
//! and per identity, the replica's records not yet resolved, `[FieldRecords][counter]`, the
//! replica itself, `[FieldReplica]`, and each field's pin as the deployment took it,
//! `[FieldPins][field name]`.

use super::documents::{id_field, read_id};
use super::key::Key;
use super::names::Kind;
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::fields::{Meta, Pinned, Prefix, Stored, Unsent};

/// Where a field's records sit: its identity, table, row and field.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) identity: &'a str,
    pub(crate) table: &'a str,
    pub(crate) row: &'a str,
    pub(crate) field: &'a str,
}

/// A field's table, row and field, owned.
pub(crate) type FieldPlace = (String, String, String);

#[cold]
#[inline(never)]
fn corrupt(what: &'static str, refusal: &value::Refusal) -> StorageError {
    StorageError::Decode {
        expected: what,
        index: 0,
        got: refusal.to_string(),
    }
}

impl Keys<'_> {
    /// The prefix of `place`'s records in `table`: its identity, table and field by their
    /// ordinals and its row as a document key holds it ([`super::documents::id_field`]).
    pub(crate) fn place(&self, table: Table, place: Place<'_>) -> Result<Key, StorageError> {
        let key = self.table_named(self.scoped(table, place.identity)?, place.table)?;
        self.field_named(id_field(key, place.table, place.row), place.field)
    }

    /// Whether `identity` keeps a meta for each of `fields` of each row `rows` names in `table`,
    /// row by row in their order: every key built in one buffer from the prefix they share.
    pub(crate) fn field_metas_held(
        &self,
        identity: &str,
        table: &str,
        rows: &[String],
        fields: &[String],
    ) -> Result<Vec<bool>, StorageError> {
        let ordinals = fields
            .iter()
            .map(|field| self.ordinal(Kind::Field, field))
            .collect::<Result<Vec<_>, _>>()?;
        let mut key = self.table_named(self.scoped(Table::FieldMeta, identity)?, table)?;
        let width = key.as_bytes().len();
        let mut held = Vec::with_capacity(rows.len() * fields.len());
        for row in rows {
            key = id_field(key, table, row);
            let named = key.as_bytes().len();
            for &ordinal in &ordinals {
                key = key.ordinal(ordinal);
                let mut found = false;
                self.read_with(key.as_bytes(), &mut |_| found = true)?;
                held.push(found);
                key.truncate(named);
            }
            key.truncate(width);
        }
        Ok(held)
    }

    /// A field's prefixes: one place under each of its tables, the names it spells looked up
    /// once.
    pub(crate) fn field_prefix(&self, place: Place<'_>) -> Result<Prefix, StorageError> {
        let meta = self.place(Table::FieldMeta, place)?.into_bytes();
        let head = self.table(Table::FieldMeta).into_bytes().len();
        let tail = meta.get(head..).unwrap_or_default();
        let at = |table| {
            let mut key = self.table(table).into_bytes();
            key.extend_from_slice(tail);
            key
        };
        Ok(Prefix {
            order: at(Table::FieldOrder),
            view: at(Table::FieldView),
            gone: at(Table::FieldGone),
            pending: at(Table::FieldPending),
            steps: at(Table::FieldSteps),
            meta,
        })
    }

    /// Every field `identity` keeps a meta for, with its table, row and field.
    pub(crate) fn field_metas(
        &self,
        identity: &str,
    ) -> Result<Vec<(FieldPlace, Meta)>, StorageError> {
        let prefix = self.scoped(Table::FieldMeta, identity)?;
        let keys = self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let table = keys.table_of(&mut fields)?;
                let row = read_id(&mut fields, &table)?;
                let field = keys.field_of(&mut fields)?;
                let meta =
                    Meta::decode(value).map_err(|refusal| corrupt("a field's meta", &refusal))?;
                out.push(((table, row, field), meta));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn field_record_key(&self, identity: &str, counter: u64) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::FieldRecords, identity)?
            .fixed(&counter.to_be_bytes())
            .into_bytes())
    }

    pub(crate) fn field_record_read(
        &self,
        identity: &str,
        counter: u64,
    ) -> Result<Option<Unsent>, StorageError> {
        let Some(bytes) = self.read(&self.field_record_key(identity, counter)?)? else {
            return Ok(None);
        };
        Unsent::decode(&bytes)
            .map(Some)
            .map_err(|refusal| corrupt("a record", &refusal))
    }

    pub(crate) fn field_record_write(
        &mut self,
        identity: &str,
        unsent: &Unsent,
    ) -> Result<(), StorageError> {
        let key = self.field_record_key(identity, unsent.record.counter)?;
        self.write(key, unsent.encode());
        Ok(())
    }

    /// Deletes record `counter`. The oldest one going moves the replica's `low` past it to the
    /// next it holds, so no listing walks over the records already gone.
    pub(crate) fn field_record_delete(
        &mut self,
        identity: &str,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.field_record_key(identity, counter)?;
        self.delete(key);
        let mut replica = self.field_replica_read(identity)?;
        if replica.low == counter {
            replica.low = self.field_record_first(identity)?.unwrap_or(counter + 1);
            self.field_replica_write(identity, &replica)?;
        }
        Ok(())
    }

    /// The counter of the oldest record the replica holds unresolved.
    pub(crate) fn field_record_first(&self, identity: &str) -> Result<Option<u64>, StorageError> {
        let prefix = self.scoped(Table::FieldRecords, identity)?;
        let low = self.field_record_key(identity, self.field_replica_read(identity)?.low)?;
        let mut first = None;
        self.visit(
            std::ops::Bound::Included(low.as_slice()),
            std::ops::Bound::Excluded(prefix.end().as_slice()),
            lsm::Order::Asc,
            1,
            &mut |key, _| {
                first = key
                    .len()
                    .checked_sub(8)
                    .and_then(|at| <[u8; 8]>::try_from(&key[at..]).ok())
                    .map(u64::from_be_bytes);
            },
        )?;
        Ok(first)
    }

    /// Every record the replica holds unresolved from counter `from` on, oldest first.
    pub(crate) fn field_records(
        &self,
        identity: &str,
        from: u64,
    ) -> Result<Vec<Unsent>, StorageError> {
        self.field_records_through(identity, from, usize::MAX)
    }

    /// At most `limit` of the records the replica holds unresolved from counter `from` on,
    /// oldest first.
    pub(crate) fn field_records_through(
        &self,
        identity: &str,
        from: u64,
        limit: usize,
    ) -> Result<Vec<Unsent>, StorageError> {
        let prefix = self.scoped(Table::FieldRecords, identity)?;
        let from = from.max(self.field_replica_read(identity)?.low);
        let low = self.field_record_key(identity, from)?;
        let mut records = Vec::new();
        let mut failed = None;
        self.visit(
            std::ops::Bound::Included(low.as_slice()),
            std::ops::Bound::Excluded(prefix.end().as_slice()),
            lsm::Order::Asc,
            limit,
            &mut |_, value| match Unsent::decode(value) {
                Ok(unsent) => records.push(unsent),
                Err(refusal) => failed = Some(corrupt("a record", &refusal)),
            },
        )?;
        match failed {
            Some(error) => Err(error),
            None => Ok(records),
        }
    }

    pub(crate) fn field_replica_read(&self, identity: &str) -> Result<Stored, StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        match self.read(key.as_bytes())? {
            Some(bytes) => {
                Stored::decode(&bytes).map_err(|refusal| corrupt("the replica", &refusal))
            }
            None => Ok(Stored::default()),
        }
    }

    pub(crate) fn field_replica_write(
        &mut self,
        identity: &str,
        replica: &Stored,
    ) -> Result<(), StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?.into_bytes();
        self.write(key, replica.encode());
        Ok(())
    }

    /// `identity`'s pins as the deployment took them, by field name.
    pub(crate) fn field_pins(&self, identity: &str) -> Result<Vec<Pinned>, StorageError> {
        let prefix = self.scoped(Table::FieldPins, identity)?;
        let mut pins = Vec::new();
        let mut failed = None;
        self.visit(
            std::ops::Bound::Excluded(prefix.as_bytes()),
            std::ops::Bound::Excluded(prefix.end().as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| match Pinned::decode(value) {
                Ok(pinned) => pins.push(pinned),
                Err(refusal) => failed = Some(corrupt("a pin", &refusal)),
            },
        )?;
        match failed {
            Some(error) => Err(error),
            None => Ok(pins),
        }
    }

    /// Forgets every pin `identity`'s replica holds: a replica it takes on holds none of them.
    pub(crate) fn field_pins_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        let prefix = self.scoped(Table::FieldPins, identity)?;
        let end = prefix.end();
        self.delete_range(prefix.into_bytes(), end);
        Ok(())
    }

    /// Keep `pinned` as the deployment took it, or forget its field's pin when it has no seq.
    pub(crate) fn field_pin_write(
        &mut self,
        identity: &str,
        field: &str,
        seq: Option<u64>,
    ) -> Result<(), StorageError> {
        let key = self
            .keyed(Table::FieldPins, identity, &[field])?
            .into_bytes();
        match seq {
            Some(seq) => self.write(
                key,
                Pinned {
                    field: field.to_owned(),
                    seq,
                }
                .encode(),
            ),
            None => self.delete(key),
        }
        Ok(())
    }
}
