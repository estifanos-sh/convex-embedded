//! The device's collaborative fields (`crate::fields`), each under `[identity][table][row][field]`:
//!
//! - meta: `[FieldMeta]…` → the field's meta;
//! - pages: `[FieldOrder]…[generation][key]` → an order page
//!   of its canonical version, `[FieldView]…[generation][key]` → a view page, each at its key (its
//!   position and the version that wrote it);
//! - reclaim list: `[FieldGone]…[version][n]` → a page row or a generation's range the step at
//!   that version stopped reaching, deleted by the next step;
//! - run index: `[FieldRuns]…[generation][container][first id]` → the last clock of an order run
//!   and where its leaf was filed, which a partly read order finds an item by;
//! - records: `[FieldPending]…[counter]` → one of this replica's records as the field keeps it;
//! - steps: `[FieldSteps]…[version]` → a canonical step past the field's checkpoint, which an
//!   open replays on its pages;
//!
//! and per identity, the replica's records not yet resolved, `[FieldRecords][counter]`, the
//! replica itself, `[FieldReplica]`, and each field's pin as the deployment took it,
//! `[FieldPins][field name]`. Three key-only indexes answer what a pin may rise to without
//! reading the records or the queue: `[FieldFloors][field name][floor][counter]`, each floor an
//! unresolved record holds a field at; `[FieldBases][field name][floor][mutation]`, each floor a
//! queued mutation's read folds; and `[FieldUnanswered][counter]`, each record its push has not
//! answered.

use std::ops::ControlFlow;

use sequence::Capability;

use super::documents::id_field;
use super::key::Key;
use super::names::Kind;
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::fields::{Meta, Pinned, Prefix, Stored, Unsent};
use crate::types::push::Base;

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

pub(super) fn be(bytes: &[u8]) -> Result<u64, StorageError> {
    <[u8; 8]>::try_from(bytes)
        .map(u64::from_be_bytes)
        .map_err(|_| short())
}

#[cold]
#[inline(never)]
fn short() -> StorageError {
    StorageError::Decode {
        expected: "a field index's counter",
        index: 0,
        got: "fewer than eight bytes".to_owned(),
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
                self.read_with(&key, &mut |_| found = true)?;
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
            runs: at(Table::FieldRuns),
            pending: at(Table::FieldPending),
            steps: at(Table::FieldSteps),
            meta,
        })
    }

    /// Files every field of `table`'s row `from` under `to`: its meta, pages, run index, reclaim
    /// list, records and steps, each key keeping its tail, and each unresolved record naming the
    /// row naming it as `to`. A reclaim list's range names the pages it reaches by their whole
    /// keys, so it moves with them. Answers the names of the fields it moved.
    pub(crate) fn fields_rekey(
        &mut self,
        identity: &str,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<String>, StorageError> {
        let row = |keys: &Self, space: Table, id: &str| -> Result<Key, StorageError> {
            Ok(id_field(
                keys.table_named(keys.scoped(space, identity)?, table)?,
                table,
                id,
            ))
        };
        let reached = [Table::FieldOrder, Table::FieldView, Table::FieldRuns]
            .into_iter()
            .map(|space| Ok((row(self, space, from)?, row(self, space, to)?)))
            .collect::<Result<Vec<_>, StorageError>>()?;
        let mut counters = Vec::new();
        let mut names = Vec::new();
        for space in [
            Table::FieldMeta,
            Table::FieldOrder,
            Table::FieldView,
            Table::FieldGone,
            Table::FieldRuns,
            Table::FieldPending,
            Table::FieldSteps,
        ] {
            let (old, new) = (row(self, space, from)?, row(self, space, to)?);
            self.moved(&old, &new, &mut |rest, value| match space {
                Table::FieldPending => {
                    counters.extend(
                        rest.len()
                            .checked_sub(8)
                            .and_then(|at| <[u8; 8]>::try_from(&rest[at..]).ok())
                            .map(u64::from_be_bytes),
                    );
                    Ok(value)
                }
                Table::FieldGone => Self::gone_rekey(&reached, value),
                Table::FieldMeta => {
                    let meta = Meta::decode(&value)
                        .map_err(|refusal| corrupt("a field's meta", &refusal))?;
                    names.push(String::from_utf8_lossy(&meta.name).into_owned());
                    Ok(value)
                }
                _ => Ok(value),
            })?;
        }
        for name in &names {
            if let Some((_, _, field)) = self.field_name_read(identity, name)? {
                self.field_name_write(identity, name, (table, to, &field))?;
            }
        }
        counters.sort_unstable();
        counters.dedup();
        for counter in counters {
            let Some(mut unsent) = self.field_record_read(identity, counter)? else {
                continue;
            };
            for place in &mut unsent.places {
                if place.0 == table && place.1 == from {
                    to.clone_into(&mut place.1);
                }
            }
            self.field_record_write(identity, &unsent)?;
        }
        Ok(names)
    }

    /// A reclaim list's entry with the range it names, when one of `reached`'s old prefixes
    /// starts it, under the new one.
    fn gone_rekey(reached: &[(Key, Key)], value: Vec<u8>) -> Result<Vec<u8>, StorageError> {
        let mut reader = value::Reader::new(&value);
        let rekeyed = (|| -> Result<Option<Vec<u8>>, value::Refusal> {
            if reader.tag(2)? != 1 {
                return Ok(None);
            }
            let mut out = value::Writer::new();
            out.byte(1);
            for _ in 0..2 {
                let bound = reader.bytes()?;
                let moved = reached.iter().find_map(|(old, new)| {
                    bound.strip_prefix(old.as_bytes()).map(|rest| {
                        let mut moved = new.as_bytes().to_vec();
                        moved.extend_from_slice(rest);
                        moved
                    })
                });
                out.bytes(moved.as_deref().unwrap_or(&bound));
            }
            reader.finish()?;
            Ok(Some(out.finish()))
        })()
        .map_err(|refusal| corrupt("a field's reclaim list", &refusal))?;
        Ok(rekeyed.unwrap_or(value))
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

    /// Keeps record `unsent` as it is authored, unanswered, with each floor it holds its fields
    /// at. A record's fields and floors never change after.
    pub(crate) fn field_record_author(
        &mut self,
        identity: &str,
        unsent: &Unsent,
    ) -> Result<(), StorageError> {
        self.field_record_write(identity, unsent)?;
        let counter = unsent.record.counter;
        for (write, floor) in unsent.record.fields.iter().zip(&unsent.floors) {
            let key = self.field_floor_key(identity, &write.field, *floor, counter)?;
            self.write(key, Vec::new());
        }
        let key = self.field_unanswered_key(identity, counter)?;
        self.write(key, Vec::new());
        Ok(())
    }

    /// Record `counter`'s push answered it.
    pub(crate) fn field_record_answered(
        &mut self,
        identity: &str,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.field_unanswered_key(identity, counter)?;
        self.delete(key);
        Ok(())
    }

    /// Deletes record `unsent`, with its floors. The oldest one going moves the replica's `low`
    /// past it to the next it holds, so no listing walks over the records already gone.
    pub(crate) fn field_record_delete(
        &mut self,
        identity: &str,
        unsent: &Unsent,
    ) -> Result<(), StorageError> {
        let counter = unsent.record.counter;
        let key = self.field_record_key(identity, counter)?;
        self.delete(key);
        for (write, floor) in unsent.record.fields.iter().zip(&unsent.floors) {
            let key = self.field_floor_key(identity, &write.field, *floor, counter)?;
            self.delete(key);
        }
        let key = self.field_unanswered_key(identity, counter)?;
        self.delete(key);
        let mut replica = self.field_replica_read(identity)?;
        if replica.low == counter {
            replica.low = self.field_record_first(identity)?.unwrap_or(counter + 1);
            self.field_replica_write(identity, &replica)?;
        }
        Ok(())
    }

    fn field_floor_key(
        &self,
        identity: &str,
        name: &[u8],
        floor: u64,
        counter: u64,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::FieldFloors, identity)?
            .bytes(name)
            .fixed(&floor.to_be_bytes())
            .fixed(&counter.to_be_bytes())
            .into_bytes())
    }

    fn field_unanswered_key(&self, identity: &str, counter: u64) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::FieldUnanswered, identity)?
            .fixed(&counter.to_be_bytes())
            .into_bytes())
    }

    fn field_base_key(
        &self,
        generation: i64,
        identity: &str,
        base: &Base,
        mutation: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(Self::table_at(Table::FieldBases, generation)
            .ordinal(self.ordinal(Kind::Identity, identity)?)
            .bytes(base.r#ref.as_bytes())
            .fixed(&u64::try_from(base.floor).unwrap_or(0).to_be_bytes())
            .text(mutation)
            .into_bytes())
    }

    /// Keeps the floors queued mutation `mutation`'s reads fold, until it is answered.
    pub(crate) fn field_bases_write(
        &mut self,
        identity: &str,
        mutation: &str,
        bases: &[Base],
        caps: &[Option<Capability>],
    ) -> Result<(), StorageError> {
        for (at, base) in bases.iter().enumerate() {
            let key = self.field_base_key(self.generation, identity, base, mutation)?;
            let mut out = value::Writer::new();
            out.option(caps.get(at).copied().flatten().as_ref(), &mut |out, cap| {
                out.u64(cap.seq);
                out.raw(&cap.seal);
            });
            self.write(key, out.finish());
        }
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Based
    #[expect(
        clippy::option_option,
        reason = "held or not, with the capability it was held with or none"
    )]
    pub(crate) fn field_base_read(
        &self,
        generation: i64,
        identity: &str,
        base: &Base,
        mutation: &str,
    ) -> Result<Option<Option<Capability>>, StorageError> {
        let Some(bytes) = self.read(&self.field_base_key(generation, identity, base, mutation)?)?
        else {
            return Ok(None);
        };
        let mut reader = value::Reader::new(&bytes);
        let cap = reader
            .option(&mut |reader| {
                Ok(Capability {
                    seq: reader.u64()?,
                    seal: reader.array::<16>()?,
                })
            })
            .and_then(|cap| reader.finish().map(|()| cap))
            .map_err(|refusal| corrupt("a held base's capability", &refusal))?;
        Ok(Some(cap))
    }

    /// Queued mutation `mutation` was answered: its reads hold no field any longer.
    pub(crate) fn field_bases_delete(
        &mut self,
        identity: &str,
        mutation: &str,
        bases: &[Base],
    ) -> Result<(), StorageError> {
        for base in bases {
            let key = self.field_base_key(self.generation, identity, base, mutation)?;
            self.delete(key);
        }
        Ok(())
    }

    /// The lowest floor the field named `name` is held at, by an unresolved record or a queued
    /// mutation's read: the first key of each index under the name.
    pub(crate) fn field_floor(
        &self,
        identity: &str,
        name: &[u8],
    ) -> Result<Option<u64>, StorageError> {
        let mut lowest: Option<u64> = None;
        for table in [Table::FieldFloors, Table::FieldBases] {
            let prefix = self.scoped(table, identity)?.bytes(name);
            self.range(prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
                let floor = be(fields.fixed(8)?)?;
                lowest = Some(lowest.map_or(floor, |held| held.min(floor)));
                Ok(false)
            })?;
        }
        Ok(lowest)
    }

    /// Whether record `counter` is held and its push has not answered it.
    pub(crate) fn field_unanswered(
        &self,
        identity: &str,
        counter: u64,
    ) -> Result<bool, StorageError> {
        let mut found = false;
        self.read_with(&self.field_unanswered_key(identity, counter)?, &mut |_| {
            found = true;
        })?;
        Ok(found)
    }

    /// Whether a record through counter `through` is held and its push has not answered it.
    pub(crate) fn field_unanswered_through(
        &self,
        identity: &str,
        through: u64,
    ) -> Result<bool, StorageError> {
        Ok(self
            .field_unanswered_first(identity)?
            .is_some_and(|first| first <= through))
    }

    /// The counter of the oldest record held whose push has not answered it.
    pub(crate) fn field_unanswered_first(
        &self,
        identity: &str,
    ) -> Result<Option<u64>, StorageError> {
        let prefix = self.scoped(Table::FieldUnanswered, identity)?;
        let mut first = None;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            first = Some(be(fields.fixed(8)?)?);
            Ok(false)
        })?;
        Ok(first)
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
                ControlFlow::Break(())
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
                Ok(unsent) => {
                    records.push(unsent);
                    ControlFlow::Continue(())
                }
                Err(refusal) => {
                    failed = Some(corrupt("a record", &refusal));
                    ControlFlow::Break(())
                }
            },
        )?;
        match failed {
            Some(error) => Err(error),
            None => Ok(records),
        }
    }

    pub(crate) fn field_replica_read(&self, identity: &str) -> Result<Stored, StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        match self.read(key)? {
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
                Ok(pinned) => {
                    pins.push(pinned);
                    ControlFlow::Continue(())
                }
                Err(refusal) => {
                    failed = Some(corrupt("a pin", &refusal));
                    ControlFlow::Break(())
                }
            },
        )?;
        match failed {
            Some(error) => Err(error),
            None => Ok(pins),
        }
    }

    pub(crate) fn field_pin_read(
        &self,
        identity: &str,
        field: &str,
    ) -> Result<Option<u64>, StorageError> {
        let key = self.keyed(Table::FieldPins, identity, &[field])?;
        self.read(&key)?
            .map(|bytes| {
                Pinned::decode(&bytes)
                    .map(|pinned| pinned.seq)
                    .map_err(|refusal| corrupt("a pin", &refusal))
            })
            .transpose()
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
