//! docs/spec/storage/layout.md, `FieldKeys`

use super::Keys;
use super::documents::id_field;
use super::key::Key;
use super::table::Table;
use crate::error::StorageError;
use crate::fields::Replica;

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

    pub(crate) fn field_replica_read(&self, identity: &str) -> Result<Replica, StorageError> {
        let key = self.scoped(Table::FieldReplica, identity)?;
        let mut replica = None;
        self.recorded(key, &mut |bytes| {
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
