//! docs/spec/storage/layout.md, `FieldKeys`

use super::Keys;
use super::documents::id_field;
use super::key::Key;
use super::names::Kind;
use super::table::Table;
use crate::error::StorageError;
use crate::fields::{Grant, Kept, Replica};

#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) identity: &'a str,
    pub(crate) table: &'a str,
    pub(crate) row: &'a str,
    pub(crate) field: &'a str,
}

pub(crate) type FieldPlace = (String, String, String);

impl Keys<'_> {
    pub(crate) fn place(&self, table: Table, place: Place<'_>) -> Result<Key, StorageError> {
        let key = self.table_named(self.scoped(table, place.identity)?, place.table)?;
        self.field_named(id_field(key, place.table, place.row), place.field)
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

    /// docs/spec/sync/pages.yaml, Paired
    pub(crate) fn field_kept_read(&self, place: Place<'_>) -> Result<Option<Kept>, StorageError> {
        let key = self.place(Table::FieldKept, place)?;
        self.read(key)?
            .map(|bytes| {
                Kept::decode(&bytes)
                    .map_err(|refusal| StorageError::unread("a kept grant", &refusal))
            })
            .transpose()
    }

    pub(crate) fn field_kept_delete(&mut self, place: Place<'_>) -> Result<(), StorageError> {
        let key = self.place(Table::FieldKept, place)?;
        self.delete(key);
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Paired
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

    pub(crate) fn fields_forget_row(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        for space in [Table::FieldCaps, Table::FieldKept] {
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

    pub(crate) fn field_replica_read(&self, identity: &str) -> Result<Replica, StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        let mut replica = None;
        self.recorded(super::recorded::Slot::Replica, key, &mut |bytes| {
            replica = Some(
                Replica::decode(bytes)
                    .map_err(|refusal| StorageError::unread("a field replica", &refusal))?,
            );
            Ok(())
        })?;
        Ok(replica.unwrap_or_default())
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
