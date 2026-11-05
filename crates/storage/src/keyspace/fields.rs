//! The device's field logs (`crate::fields`), each under `[identity][table][row][field]`:
//!
//! - meta: `[FieldMeta]…` → a followed field's meta;
//! - rows: `[FieldRows]…[ordinal]` → one row, in arrival order;
//! - own: `[FieldPending]…[counter]` → the ordinal of an own row its push has not answered;
//! - grant: `[FieldCaps]…` → the capability and bound a page's row carried;
//!
//! and per identity, the replica, `[FieldReplica]`.

use sequence::fold::Frontier;

use super::documents::{id_field, read_id};
use super::key::Key;
use super::names::Kind;
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::fields::{Deferred, Grant, Logged, Meta, Replica};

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
                Meta::decode(&bytes).map_err(|refusal| corrupt("a field's meta", &refusal))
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
                let meta =
                    Meta::decode(value).map_err(|refusal| corrupt("a field's meta", &refusal))?;
                out.push(((table, id, field), meta));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn field_row_write(
        &mut self,
        place: Place<'_>,
        ordinal: u64,
        logged: &Logged,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldRows, place)?
            .fixed(&ordinal.to_be_bytes());
        self.write(key, logged.encode());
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
            .map(|bytes| {
                Logged::decode(&bytes).map_err(|refusal| corrupt("a field's row", &refusal))
            })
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
                visit(
                    Logged::decode(value).map_err(|refusal| corrupt("a field's row", &refusal))?,
                )?;
                Ok(true)
            },
        )
    }

    pub(crate) fn field_own_write(
        &mut self,
        place: Place<'_>,
        counter: u64,
        ordinal: u64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldPending, place)?
            .fixed(&counter.to_be_bytes());
        self.write(key, ordinal.to_be_bytes().to_vec());
        Ok(())
    }

    pub(crate) fn field_own_read(
        &self,
        place: Place<'_>,
        counter: u64,
    ) -> Result<Option<u64>, StorageError> {
        let key = self
            .place(Table::FieldPending, place)?
            .fixed(&counter.to_be_bytes());
        Ok(self
            .read(key)?
            .and_then(|bytes| <[u8; 8]>::try_from(bytes.as_slice()).ok())
            .map(u64::from_be_bytes))
    }

    pub(crate) fn field_own_delete(
        &mut self,
        place: Place<'_>,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldPending, place)?
            .fixed(&counter.to_be_bytes());
        self.delete(key);
        Ok(())
    }

    pub(crate) fn field_deferred_write(
        &mut self,
        place: Place<'_>,
        counter: u64,
        deferred: &Deferred,
    ) -> Result<(), StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&counter.to_be_bytes());
        self.write(key, deferred.encode());
        Ok(())
    }

    pub(crate) fn field_deferred_read(
        &self,
        place: Place<'_>,
        counter: u64,
    ) -> Result<Option<Deferred>, StorageError> {
        let key = self
            .place(Table::FieldDeferred, place)?
            .fixed(&counter.to_be_bytes());
        self.read(key)?
            .map(|bytes| {
                Deferred::decode(&bytes)
                    .map_err(|refusal| corrupt("a field's deferred row", &refusal))
            })
            .transpose()
    }

    /// Forgets each deferred row at or below `through`: the deployment showed them.
    pub(crate) fn field_deferred_shown(
        &mut self,
        place: Place<'_>,
        through: u64,
    ) -> Result<(), StorageError> {
        let prefix = self.place(Table::FieldDeferred, place)?;
        let lower = prefix.as_bytes().to_vec();
        let end = prefix.fixed(&through.saturating_add(1).to_be_bytes());
        self.delete_range(lower, end.as_bytes().to_vec());
        Ok(())
    }

    pub(crate) fn field_grant_read(&self, place: Place<'_>) -> Result<Option<Grant>, StorageError> {
        let key = self.place(Table::FieldCaps, place)?;
        self.read(key)?
            .map(|bytes| {
                Grant::decode(&bytes).map_err(|refusal| corrupt("a field's grant", &refusal))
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
            Table::FieldPending,
            Table::FieldCaps,
            Table::FieldDeferred,
        ] {
            let prefix = id_field(
                self.table_named(self.scoped(space, identity)?, table)?,
                table,
                row,
            );
            let end = prefix.end();
            self.delete_range(prefix.as_bytes().to_vec(), end);
        }
        Ok(())
    }

    /// Files every field of `table`'s row `from` under `to`, each key keeping its tail. Answers
    /// the fields it moved.
    pub(crate) fn fields_rekey(
        &mut self,
        identity: &str,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        for space in [
            Table::FieldMeta,
            Table::FieldRows,
            Table::FieldPending,
            Table::FieldCaps,
            Table::FieldDeferred,
        ] {
            let row = |keys: &Self, id: &str| -> Result<Key, StorageError> {
                Ok(id_field(
                    keys.table_named(keys.scoped(space, identity)?, table)?,
                    table,
                    id,
                ))
            };
            let (old, new) = (row(self, from)?, row(self, to)?);
            self.moved(&old, &new, &mut |_, value| Ok(value))?;
        }
        Ok(())
    }

    pub(crate) fn field_replica_read(&self, identity: &str) -> Result<Replica, StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        Ok(self
            .read(key)?
            .map(|bytes| {
                Replica::decode(&bytes).map_err(|refusal| corrupt("a field replica", &refusal))
            })
            .transpose()?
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

/// `shown` as `View.bytes` packs it: a sorted run of a writer and a 48-bit counter
/// (`component/sequenced/view.ts`).
pub(crate) fn decode_shown(bytes: &[u8]) -> Option<Frontier> {
    const ENTRY: usize = sequence::WRITER + 6;
    if bytes.len() % ENTRY != 0 {
        return None;
    }
    let mut known = Vec::with_capacity(bytes.len() / ENTRY);
    for entry in bytes.chunks_exact(ENTRY) {
        let (writer, counter) = entry.split_at(sequence::WRITER);
        let writer = sequence::Writer(<[u8; sequence::WRITER]>::try_from(writer).ok()?);
        let mut wide = [0; 8];
        wide.get_mut(2..)?.copy_from_slice(counter);
        known.push((writer, u64::from_be_bytes(wide)));
    }
    Some(Frontier::new(known))
}
