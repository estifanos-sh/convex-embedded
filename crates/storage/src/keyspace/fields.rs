//! The device's field logs (`crate::fields`), each under `[identity][table][row][field]`:
//!
//! - meta: `[FieldMeta]…` → a followed field's meta;
//! - rows: `[FieldRows]…[ordinal]` → the landing it was filed at and one row, in arrival order;
//! - held: `[FieldPending]…[writer][counter]` → the ordinal of a row the log has not answered;
//! - grant: `[FieldCaps]…` → the capability and bound a page's row carried;
//! - kept: `[FieldKept]…` → a grant a page handed over a pending row, with the base it came with;
//! - owed: `[FieldOwed]…[writer]` → a row the deployment may not show yet (docs/spec/fields/log.yaml, Owed);
//! - window: `[FieldWindow]…[page][index]` → whether the deployment refused it and one row of a page
//!   the field took while its row waits, kept unfiled until the row renders (docs/spec/fields/log.yaml, Unrendered);
//! - asks: `[FieldAsks]…[writer][counter]` → nothing: another writer's row held pending whose
//!   record a verdict took back, asked of the deployment's log until it is answered (docs/spec/fields/log.yaml, Spent);
//!
//! and per identity, the replica, `[FieldReplica]`.

use sequence::Writer;
use sequence::fold::{Base, Row};

use super::Keys;
use super::documents::{id_field, read_id};
use super::key::Key;
use super::names::Kind;
use super::table::Table;
use crate::error::StorageError;
use crate::fields::{Deferred, Grant, Kept, Logged, Meta, Names, Owed, Replica, Typed};

/// Where a field's rows sit: its identity, table, row and field.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) identity: &'a str,
    pub(crate) table: &'a str,
    pub(crate) row: &'a str,
    pub(crate) field: &'a str,
}

/// A field's table, row and field, owned.
pub(crate) type FieldPlace = (String, String, String);

/// docs/spec/mutations/revisions.yaml, Shown
pub(crate) struct Was {
    pub(crate) through: u64,
    pub(crate) writer: Writer,
    pub(crate) counter: u64,
    pub(crate) version: Option<Logged>,
}

fn landed_row(value: &[u8]) -> Result<(u64, Logged), StorageError> {
    let (landed, row) = value.split_first_chunk::<8>().ok_or_else(truncated)?;
    let logged =
        Logged::decode(row).map_err(|refusal| StorageError::unread("a field's row", &refusal))?;
    Ok((u64::from_be_bytes(*landed), logged))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn truncated() -> StorageError {
    StorageError::Decode {
        expected: "a field's row",
        index: 0,
        got: "no landing".to_owned(),
    }
}

impl Keys<'_> {
    /// The prefix of `place`'s entries in `table`: its identity, table and field by their
    /// ordinals and its row as a document key holds it ([`super::documents::id_field`]).
    pub(crate) fn place(&self, table: Table, place: Place<'_>) -> Result<Key, StorageError> {
        let key = self.table_named(self.scoped(table, place.identity)?, place.table)?;
        self.field_named(id_field(key, place.table, place.row), place.field)
    }

    pub(crate) fn field_meta_read(&self, place: Place<'_>) -> Result<Option<Meta>, StorageError> {
        let key = self.place(Table::FieldMeta, place)?;
        self.read(key)?
            .map(|bytes| {
                Meta::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a field's meta", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_meta_write(
        &mut self,
        place: Place<'_>,
        meta: &Meta,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::FieldMeta, place)?;
        self.write(key, meta.encode());
        Ok(())
    }

    pub(crate) fn field_metas_in(&self, identity: &str, table: &str) -> Result<bool, StorageError> {
        let prefix = self.table_named(self.scoped(Table::FieldMeta, identity)?, table)?;
        let mut any = false;
        self.range(prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            any = true;
            Ok(false)
        })?;
        Ok(any)
    }

    /// Every followed field of `identity`, with its meta.
    pub(crate) fn field_metas(
        &self,
        identity: &str,
    ) -> Result<Vec<(FieldPlace, Meta)>, StorageError> {
        let mut out = Vec::new();
        let prefix = self.scoped(Table::FieldMeta, identity)?;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let table = self.named(Kind::Table, fields.ordinal()?)?;
                let id = read_id(&mut fields, &table)?;
                let field = self.named(Kind::Field, fields.ordinal()?)?;
                let meta = Meta::decode(value)
                    .map_err(|refusal| StorageError::unread("a field's meta", &refusal))?;
                out.push(((table, id, field), meta));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// A row rewritten where it stands, at the landing it was filed at, so the landings stay in
    /// the order of the rows (`field_rows_back`).
    pub(crate) fn field_row_write(
        &mut self,
        place: Place<'_>,
        ordinal: u64,
        logged: &Logged,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldRows, place)?
            .fixed(&ordinal.to_be_bytes());
        let landed = self
            .read(key)?
            .and_then(|held| {
                held.first_chunk::<8>()
                    .map(|landed| u64::from_be_bytes(*landed))
            })
            .unwrap_or(0);
        self.field_row_file(place, ordinal, landed, logged)
    }

    /// docs/spec/fields/base.yaml, Landed: a row filed with the landing it was filed at.
    pub(crate) fn field_row_file(
        &mut self,
        place: Place<'_>,
        ordinal: u64,
        landed: u64,
        logged: &Logged,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldRows, place)?
            .fixed(&ordinal.to_be_bytes());
        let mut value = landed.to_be_bytes().to_vec();
        value.extend_from_slice(&logged.encode());
        self.write(key, value);
        Ok(())
    }

    pub(crate) fn field_row_read(
        &self,
        place: Place<'_>,
        ordinal: u64,
    ) -> Result<Option<Logged>, StorageError> {
        let key = self
            .place(Table::FieldRows, place)?
            .fixed(&ordinal.to_be_bytes());
        self.read(key)?
            .map(|bytes| landed_row(&bytes).map(|(_, logged)| logged))
            .transpose()
    }

    pub(crate) fn field_row_delete(
        &mut self,
        place: Place<'_>,
        ordinal: u64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldRows, place)?
            .fixed(&ordinal.to_be_bytes());
        self.delete(key);
        Ok(())
    }

    /// Hands each row of `place` to `visit`, in arrival order.
    pub(crate) fn field_rows(
        &self,
        place: Place<'_>,
        visit: &mut dyn FnMut(Logged) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let prefix = self.place(Table::FieldRows, place)?;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                visit(landed_row(value)?.1)?;
                Ok(true)
            },
        )
    }

    /// Hands each row of `place` to `visit` with the landing it was filed at, newest first, while
    /// `visit` answers `true`.
    pub(crate) fn field_rows_back(
        &self,
        place: Place<'_>,
        visit: &mut dyn FnMut(u64, Logged) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let prefix = self.place(Table::FieldRows, place)?;
        self.range(
            prefix,
            None,
            lsm::Order::Desc,
            usize::MAX,
            &mut |_, value| {
                let (landed, logged) = landed_row(value)?;
                visit(landed, logged)
            },
        )
    }

    pub(crate) fn field_own_write(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
        ordinal: u64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldUnanswered, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        self.write(key, ordinal.to_be_bytes().to_vec());
        Ok(())
    }

    pub(crate) fn field_own_read(
        &self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<Option<u64>, StorageError> {
        let key = self
            .place(Table::FieldUnanswered, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        Ok(self
            .read(key)?
            .and_then(|bytes| bytes.as_array::<8>().copied())
            .map(u64::from_be_bytes))
    }

    pub(crate) fn field_own_delete(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldUnanswered, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        self.delete(key);
        Ok(())
    }

    /// The first `limit` rows of `writer` above `counter` the device holds, ascending:
    /// `(counter, ordinal)`.
    pub(crate) fn field_own_after(
        &self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
        limit: usize,
    ) -> Result<Vec<(u64, u64)>, StorageError> {
        let prefix = self.place(Table::FieldUnanswered, place)?.fixed(&writer.0);
        let from = self
            .place(Table::FieldUnanswered, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        let mut after = Vec::new();
        self.range(
            prefix,
            Some(from.as_bytes()),
            lsm::Order::Asc,
            limit,
            &mut |mut key, value| {
                let held = key.fixed(8)?.as_array::<8>().copied();
                let ordinal = value.as_array::<8>().copied();
                if let (Some(held), Some(ordinal)) = (held, ordinal) {
                    after.push((u64::from_be_bytes(held), u64::from_be_bytes(ordinal)));
                }
                Ok(true)
            },
        )?;
        Ok(after)
    }

    /// The first row the device holds of each writer: `(writer, counter)`.
    pub(crate) fn field_own_firsts(
        &self,
        place: Place<'_>,
    ) -> Result<Vec<(Writer, u64)>, StorageError> {
        let prefix = self.place(Table::FieldUnanswered, place)?;
        let mut firsts = Vec::new();
        let mut past = None;
        loop {
            let mut first = None;
            self.range(
                &prefix,
                past.as_ref().map(Key::as_bytes),
                lsm::Order::Asc,
                1,
                &mut |mut key, _| {
                    let writer = key
                        .fixed(sequence::WRITER)?
                        .as_array::<{ sequence::WRITER }>()
                        .copied();
                    let counter = key.fixed(8)?.as_array::<8>().copied();
                    if let (Some(writer), Some(counter)) = (writer, counter) {
                        first = Some((Writer(writer), u64::from_be_bytes(counter)));
                    }
                    Ok(false)
                },
            )?;
            let Some((writer, counter)) = first else {
                return Ok(firsts);
            };
            past = Some(prefix.clone().fixed(&writer.0).fixed(&[0xFF; 8]));
            firsts.push((writer, counter));
        }
    }

    pub(crate) fn field_held_all(
        &self,
        place: Place<'_>,
    ) -> Result<Vec<(Writer, u64, u64)>, StorageError> {
        let prefix = self.place(Table::FieldUnanswered, place)?;
        let mut held = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut key, value| {
                let writer = key
                    .fixed(sequence::WRITER)?
                    .as_array::<{ sequence::WRITER }>()
                    .copied();
                let counter = key.fixed(8)?.as_array::<8>().copied();
                let ordinal = value.as_array::<8>().copied();
                if let (Some(writer), Some(counter), Some(ordinal)) = (writer, counter, ordinal) {
                    held.push((
                        Writer(writer),
                        u64::from_be_bytes(counter),
                        u64::from_be_bytes(ordinal),
                    ));
                }
                Ok(true)
            },
        )?;
        Ok(held)
    }

    /// Those of `writers` some field of `identity` holds a row of no answer settled, each once:
    /// one seek a field, and one a writer under it, ended once every one of `writers` was seen.
    pub(crate) fn field_pending_writers(
        &self,
        identity: &str,
        writers: &[Writer],
    ) -> Result<Vec<Writer>, StorageError> {
        let mut places: Vec<Vec<u8>> = Vec::new();
        self.places_in(Table::FieldUnanswered, identity, &mut |_, place, _| {
            places.push(place.to_vec());
            Ok(())
        })?;
        let mut holding = Vec::new();
        for place in places {
            for writer in writers {
                if holding.contains(writer) {
                    continue;
                }
                let prefix = self
                    .scoped(Table::FieldUnanswered, identity)?
                    .fixed(&place)
                    .fixed(&writer.0);
                let mut held = false;
                self.range(prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
                    held = true;
                    Ok(false)
                })?;
                if held {
                    holding.push(*writer);
                }
            }
            if holding.len() == writers.len() {
                break;
            }
        }
        Ok(holding)
    }

    pub(crate) fn field_held_other(
        &self,
        place: Place<'_>,
        own: &Writer,
    ) -> Result<bool, StorageError> {
        let prefix = self.place(Table::FieldUnanswered, place)?;
        let below = self.place(Table::FieldUnanswered, place)?.fixed(&own.0);
        let past = self
            .place(Table::FieldUnanswered, place)?
            .fixed(&own.0)
            .fixed(&[0xFF; 8]);
        let mut other = false;
        // Each side of `own`'s rows read away from them, so no entry an answer of `own` deleted
        // is walked (docs/spec/principles.yaml, Cost).
        for (after, order) in [
            (below.as_bytes(), lsm::Order::Desc),
            (past.as_bytes(), lsm::Order::Asc),
        ] {
            self.range(&prefix, Some(after), order, 1, &mut |mut key, _| {
                other |= key.fixed(sequence::WRITER)? != own.0.as_slice();
                Ok(false)
            })?;
        }
        Ok(other)
    }

    pub(crate) fn field_deferred_write(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
        deferred: &Deferred,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        self.write(key, deferred.encode());
        Ok(())
    }

    pub(crate) fn field_deferred_last(
        &self,
        place: Place<'_>,
        writer: &Writer,
    ) -> Result<Option<u64>, StorageError> {
        let prefix = self.place(Table::FieldDeferred, place)?.fixed(&writer.0);
        let mut last = None;
        self.range(prefix, None, lsm::Order::Desc, 1, &mut |mut key, _| {
            last = <[u8; 8]>::try_from(key.fixed(8)?)
                .ok()
                .map(u64::from_be_bytes);
            Ok(true)
        })?;
        Ok(last)
    }

    /// Each field of `identity` holding a deferred record: one seek a field.
    pub(crate) fn field_deferred_places(
        &self,
        identity: &str,
    ) -> Result<Vec<FieldPlace>, StorageError> {
        let mut out = Vec::new();
        self.places_in(Table::FieldDeferred, identity, &mut |at, _, _| {
            out.push(at);
            Ok(())
        })?;
        Ok(out)
    }

    /// docs/spec/fields/merge.yaml, Named: `writer`'s last logged row as the field's cursor stands.
    pub(crate) fn field_base_read(
        &self,
        place: Place<'_>,
        writer: &Writer,
    ) -> Result<Option<Base>, StorageError> {
        let key = self.place(Table::FieldBases, place)?.fixed(&writer.0);
        self.read(key)?
            .map(|bytes| {
                Base::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a field's base", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_base_write(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        base: &Base,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::FieldBases, place)?.fixed(&writer.0);
        self.write(key, base.encode());
        Ok(())
    }

    pub(crate) fn field_deferred_read(
        &self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<Option<Deferred>, StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        self.read(key)?
            .map(|bytes| {
                Deferred::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a field's deferred row", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_deferred_delete(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        self.delete(key);
        Ok(())
    }

    /// Answers whether the key changed.
    pub(crate) fn field_owed_write(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        replica: &str,
        counter: u64,
    ) -> Result<bool, StorageError> {
        let key = self.place(Table::FieldOwed, place)?.fixed(&writer.0);
        let value = Owed {
            replica: replica.to_owned(),
            counter,
        }
        .encode();
        if self.read(key.clone())?.as_deref() == Some(value.as_slice()) {
            return Ok(false);
        }
        self.write(key, value);
        Ok(true)
    }

    /// Ends `place`'s key for `writer` once a row at or past the one it names is shown; answers
    /// whether it ended.
    pub(crate) fn field_owed_delete(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<bool, StorageError> {
        let key = self.place(Table::FieldOwed, place)?.fixed(&writer.0);
        let Some(value) = self.read(key.clone())? else {
            return Ok(false);
        };
        let owed = Owed::decode(&value)
            .map_err(|refusal| StorageError::unread("an owed key", &refusal))?;
        if owed.counter > counter {
            return Ok(false);
        }
        self.delete(key);
        Ok(true)
    }

    pub(crate) fn field_owed_list(
        &self,
        identity: &str,
        limit: usize,
    ) -> Result<Vec<(FieldPlace, Writer, Owed)>, StorageError> {
        let mut out = Vec::new();
        let prefix = self.scoped(Table::FieldOwed, identity)?;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut key, value| {
                let table = self.named(Kind::Table, key.ordinal()?)?;
                let id = read_id(&mut key, &table)?;
                let field = self.named(Kind::Field, key.ordinal()?)?;
                let bytes = key.fixed(sequence::WRITER)?;
                let writer = <[u8; sequence::WRITER]>::try_from(bytes).map_err(|_| {
                    StorageError::unread(
                        "an owed key's writer",
                        &value::Reader::new(bytes).refusal_at(0, "a writer"),
                    )
                })?;
                let owed = Owed::decode(value)
                    .map_err(|refusal| StorageError::unread("an owed key", &refusal))?;
                out.push(((table, id, field), Writer(writer), owed));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// docs/spec/mutations/revisions.yaml, Shown
    pub(crate) fn field_shown_write(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
        shown: &value::Value,
    ) -> Result<(), StorageError> {
        let key = self.shown(place, writer, counter)?;
        self.write(key, shown.encode());
        Ok(())
    }

    pub(crate) fn field_shown_read(
        &self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<Option<value::Value>, StorageError> {
        let key = self.shown(place, writer, counter)?;
        self.read(key)?
            .map(|bytes| {
                value::Value::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a record's shown value", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_shown_delete(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.shown(place, writer, counter)?.into_bytes();
        self.delete_held(key)
    }

    pub(crate) fn field_was_write(
        &mut self,
        place: Place<'_>,
        through: u64,
        (writer, counter): (&Writer, u64),
        was: Option<&Logged>,
    ) -> Result<(), StorageError> {
        let key = self
            .was(place)?
            .fixed(&through.to_be_bytes())
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes());
        if self.read_with(&key, &mut |_| {})? {
            return Ok(());
        }
        let value = match was {
            Some(was) => {
                let mut value = vec![1];
                value.extend_from_slice(&was.encode());
                value
            }
            None => vec![0],
        };
        self.write(key, value);
        Ok(())
    }

    pub(crate) fn field_was_after(
        &self,
        place: Place<'_>,
        from: u64,
        limit: usize,
    ) -> Result<Vec<Was>, StorageError> {
        let prefix = self.was(place)?;
        let floor = self.was(place)?.fixed(&from.to_be_bytes());
        let mut out = Vec::new();
        self.range_from(
            &prefix,
            floor.as_bytes(),
            None,
            lsm::Order::Asc,
            limit,
            lsm::Admit::Cache,
            &mut |mut key, value| {
                let through = key.fixed(8)?.as_array::<8>().copied();
                let writer = key
                    .fixed(sequence::WRITER)?
                    .as_array::<{ sequence::WRITER }>()
                    .copied();
                let counter = key.fixed(8)?.as_array::<8>().copied();
                let (Some(through), Some(writer), Some(counter)) = (through, writer, counter)
                else {
                    return Ok(true);
                };
                let version = match value.split_first() {
                    Some((1, logged)) => Some(Logged::decode(logged).map_err(|refusal| {
                        StorageError::unread("a row's kept version", &refusal)
                    })?),
                    _ => None,
                };
                out.push(Was {
                    through: u64::from_be_bytes(through),
                    writer: Writer(writer),
                    counter: u64::from_be_bytes(counter),
                    version,
                });
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn field_was_drop(
        &mut self,
        place: Place<'_>,
        below: Option<u64>,
    ) -> Result<(), StorageError> {
        let prefix = self.was(place)?;
        let upper = match below {
            Some(below) => self.was(place)?.fixed(&below.to_be_bytes()).into_bytes(),
            None => prefix.end(),
        };
        self.delete_range(prefix.into_bytes(), upper);
        Ok(())
    }

    fn was(&self, place: Place<'_>) -> Result<Key, StorageError> {
        Ok(self.place(Table::FieldDeferred, place)?.fixed(b"was"))
    }

    fn shown(&self, place: Place<'_>, writer: &Writer, counter: u64) -> Result<Key, StorageError> {
        Ok(self
            .place(Table::FieldDeferred, place)?
            .fixed(b"shown")
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes()))
    }

    pub(crate) fn field_typed_write(
        &mut self,
        place: Place<'_>,
        ordinal: u64,
        typed: &Typed,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&ordinal.to_be_bytes());
        self.write(key, typed.encode());
        Ok(())
    }

    pub(crate) fn field_typed_read(
        &self,
        place: Place<'_>,
        ordinal: u64,
    ) -> Result<Option<Typed>, StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&ordinal.to_be_bytes());
        self.read(key)?
            .map(|bytes| {
                Typed::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a field's typed write", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_names_write(
        &mut self,
        place: Place<'_>,
        names: &Names,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::FieldDeferred, place)?.fixed(b"names");
        self.write(key, names.encode());
        Ok(())
    }

    pub(crate) fn field_names_read(&self, place: Place<'_>) -> Result<Names, StorageError> {
        let key = self.place(Table::FieldDeferred, place)?.fixed(b"names");
        self.read(key)?.map_or_else(
            || Ok(Names::default()),
            |bytes| {
                Names::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a field's local names", &refusal))
            },
        )
    }

    /// docs/spec/fields/log.yaml, Unrendered: the `index`th row of the `page`th page the field's
    /// window keeps.
    pub(crate) fn field_window_write(
        &mut self,
        place: Place<'_>,
        (page, index): (u64, u64),
        (row, refused): (&Row, bool),
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldWindow, place)?
            .fixed(&page.to_be_bytes())
            .fixed(&index.to_be_bytes());
        let mut value = vec![u8::from(refused)];
        value.extend_from_slice(&row.encode());
        self.write(key, value);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Unrendered: the rows of the `page`th page the field's window
    /// keeps, in the order they came: one page decoded at a time, as a feed answer files it.
    pub(crate) fn field_window_page(
        &self,
        place: Place<'_>,
        page: u64,
    ) -> Result<Vec<(Row, bool)>, StorageError> {
        let prefix = self
            .place(Table::FieldWindow, place)?
            .fixed(&page.to_be_bytes());
        let mut rows = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                let (refused, row) = value.split_first().ok_or_else(truncated)?;
                let row = Row::decode(row)
                    .map_err(|refusal| StorageError::unread("a window's row", &refusal))?;
                rows.push((row, *refused != 0));
                Ok(true)
            },
        )?;
        Ok(rows)
    }

    /// docs/spec/fields/log.yaml, Unrendered: the field's window, gone with the render.
    pub(crate) fn field_window_drop(&mut self, place: Place<'_>) -> Result<(), StorageError> {
        let prefix = self.place(Table::FieldWindow, place)?;
        let end = prefix.end();
        self.delete_range(prefix.as_bytes(), end);
        Ok(())
    }

    /// The rows the field's window keeps.
    #[cfg(feature = "counters")]
    pub(crate) fn field_window_rows(&self, place: Place<'_>) -> Result<u64, StorageError> {
        let mut rows = 0;
        self.range(
            self.place(Table::FieldWindow, place)?,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, _| {
                rows += 1;
                Ok(true)
            },
        )?;
        Ok(rows)
    }

    /// Everything the store keeps of `place` but its grant.
    pub(crate) fn field_forget(&mut self, place: Place<'_>) -> Result<(), StorageError> {
        for space in [
            Table::FieldMeta,
            Table::FieldRows,
            Table::FieldWindow,
            Table::FieldUnanswered,
            Table::FieldDeferred,
            Table::FieldBases,
        ] {
            let prefix = self.place(space, place)?;
            let end = prefix.end();
            self.delete_range(prefix.as_bytes(), end);
        }
        Ok(())
    }

    pub(crate) fn field_grant_read(&self, place: Place<'_>) -> Result<Option<Grant>, StorageError> {
        let key = self.place(Table::FieldCaps, place)?;
        self.read(key)?
            .map(|bytes| {
                Grant::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a field's grant", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_grant_delete(&mut self, place: Place<'_>) -> Result<(), StorageError> {
        let key = self.place(Table::FieldCaps, place)?;
        self.delete(key);
        Ok(())
    }

    pub(crate) fn field_grant_write(
        &mut self,
        place: Place<'_>,
        grant: &Grant,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::FieldCaps, place)?;
        self.write(key, grant.encode());
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Paired
    pub(crate) fn field_kept_write(
        &mut self,
        place: Place<'_>,
        kept: &Kept,
    ) -> Result<(), StorageError> {
        let key = self.place(Table::FieldKept, place)?;
        self.write(key, kept.encode());
        Ok(())
    }

    pub(crate) fn field_kept_delete(&mut self, place: Place<'_>) -> Result<(), StorageError> {
        let key = self.place(Table::FieldKept, place)?;
        self.delete(key);
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Paired: each field of `table`'s row `row` and the grant kept.
    pub(crate) fn field_kept_list(
        &self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<Vec<(String, Kept)>, StorageError> {
        let prefix = id_field(
            self.table_named(self.scoped(Table::FieldKept, identity)?, table)?,
            table,
            row,
        );
        let mut kept = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut key, value| {
                let field = self.named(Kind::Field, key.ordinal()?)?;
                let grant = Kept::decode(value)
                    .map_err(|refusal| StorageError::unread("a kept grant", &refusal))?;
                kept.push((field, grant));
                Ok(true)
            },
        )?;
        Ok(kept)
    }

    pub(crate) fn field_kept_clear(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let prefix = id_field(
            self.table_named(self.scoped(Table::FieldKept, identity)?, table)?,
            table,
            row,
        );
        if !self.held(&prefix)? {
            return Ok(());
        }
        let end = prefix.end();
        self.delete_range(prefix.as_bytes(), end);
        Ok(())
    }

    /// Everything the store keeps of `table`'s row `row`.
    pub(crate) fn fields_forget_row(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        for space in [
            Table::FieldMeta,
            Table::FieldRows,
            Table::FieldWindow,
            Table::FieldUnanswered,
            Table::FieldCaps,
            Table::FieldDeferred,
            Table::FieldBases,
            Table::FieldKept,
        ] {
            let prefix = id_field(
                self.table_named(self.scoped(space, identity)?, table)?,
                table,
                row,
            );
            let end = prefix.end();
            self.delete_range(prefix.as_bytes(), end);
        }
        Ok(())
    }

    /// Files every field of `table`'s row `from` under `to`, each key keeping its tail. Answers
    /// whether it moved an owed key.
    pub(crate) fn fields_rekey(
        &mut self,
        identity: &str,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<bool, StorageError> {
        let mut owed = false;
        for space in [
            Table::FieldMeta,
            Table::FieldRows,
            Table::FieldWindow,
            Table::FieldUnanswered,
            Table::FieldCaps,
            Table::FieldDeferred,
            Table::FieldBases,
            Table::FieldKept,
            Table::FieldOwed,
            Table::FieldHeld,
            Table::FieldHeldDocs,
            Table::FieldHeldRecords,
        ] {
            let row = |keys: &Self, id: &str| -> Result<Key, StorageError> {
                Ok(id_field(
                    keys.table_named(keys.scoped(space, identity)?, table)?,
                    table,
                    id,
                ))
            };
            let (old, new) = (row(self, from)?, row(self, to)?);
            if space == Table::FieldOwed {
                owed = self.held(&old)?;
            }
            self.moved(&old, &new, &mut |_, value| Ok(value))?;
        }
        Ok(owed)
    }

    pub(crate) fn field_replica_read(&self, identity: &str) -> Result<Replica, StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        Ok(self
            .decoded(key, |bytes| {
                Replica::decode(bytes)
                    .map_err(|refusal| StorageError::unread("a field replica", &refusal))
            })?
            .unwrap_or_default())
    }

    pub(crate) fn field_replica_write(
        &mut self,
        identity: &str,
        replica: &Replica,
    ) -> Result<(), StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        self.write(key, replica.encode());
        Ok(())
    }
}

impl Keys<'_> {
    fn ask_key(
        &self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .place(Table::FieldAsks, place)?
            .fixed(&writer.0)
            .fixed(&counter.to_be_bytes())
            .into_bytes())
    }

    /// docs/spec/fields/log.yaml, Spent
    pub(crate) fn field_ask_write(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.ask_key(place, writer, counter)?;
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn field_ask_delete(
        &mut self,
        place: Place<'_>,
        writer: &Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.ask_key(place, writer, counter)?;
        self.delete(key);
        Ok(())
    }

    /// Every row the partition asks of the deployment's log, by its place and dot.
    pub(crate) fn field_asks(
        &self,
        identity: &str,
    ) -> Result<Vec<(FieldPlace, Writer, u64)>, StorageError> {
        let prefix = self.scoped(Table::FieldAsks, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut key, _| {
                let table = self.named(Kind::Table, key.ordinal()?)?;
                let id = read_id(&mut key, &table)?;
                let field = self.named(Kind::Field, key.ordinal()?)?;
                let writer = <[u8; sequence::WRITER]>::try_from(key.fixed(sequence::WRITER)?)
                    .map_err(|_| truncated())?;
                let counter = key
                    .fixed(8)?
                    .as_array::<8>()
                    .copied()
                    .map(u64::from_be_bytes)
                    .ok_or_else(truncated)?;
                out.push(((table, id, field), Writer(writer), counter));
                Ok(true)
            },
        )?;
        Ok(out)
    }
}
