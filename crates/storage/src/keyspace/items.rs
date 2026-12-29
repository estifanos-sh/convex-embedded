//! docs/spec/storage/outbox.md, Kept; docs/spec/storage/layout.md, Items

use super::Keys;
use super::names::Kind;
use super::table::Table;
use crate::error::StorageError;
use crate::outbox::ItemRecord;

impl Keys<'_> {
    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn item_write(
        &mut self,
        identity: &str,
        (table, row): (&str, &str),
        item: Vec<u8>,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Items, identity, table, row)?;
        self.write(key, item);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/storage/ids.md, Reset
    pub(crate) fn item_paired(
        &mut self,
        identity: &str,
        (table, from, to): (&str, &str, &str),
    ) -> Result<(), StorageError> {
        let mut item = ItemRecord::new(identity);
        item.pair(table, from, to);
        self.item_write(identity, (table, from), item.finish())
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn item_delete(
        &mut self,
        identity: &str,
        (table, row): (&str, &str),
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Items, identity, table, row)?;
        self.delete(key);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn item_partitions(&self) -> Result<Vec<String>, StorageError> {
        let mut partitions = Vec::new();
        for identity in self.names_of(Kind::Identity)? {
            if self.held(self.scoped(Table::Items, &identity)?)? {
                partitions.push(identity);
            }
        }
        Ok(partitions)
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn items_read(
        &self,
        identity: &str,
        after: &mut Vec<u8>,
        items: &mut Vec<Vec<u8>>,
    ) -> Result<bool, StorageError> {
        let prefix = self.scoped(Table::Items, identity)?;
        let head = prefix.as_bytes().to_vec();
        let mut bytes = 0;
        let mut next = Vec::new();
        self.range(
            prefix,
            Some(after.as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |fields, value| {
                next.clear();
                next.extend_from_slice(&head);
                next.extend_from_slice(fields.rest());
                bytes += value.len();
                items.push(value.to_vec());
                Ok(bytes < lsm::STEP)
            },
        )?;
        let more = bytes >= lsm::STEP;
        *after = next;
        Ok(more)
    }
}
