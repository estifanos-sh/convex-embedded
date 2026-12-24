//! docs/spec/storage/outbox.md, Restored; docs/spec/storage/layout.md, Restores

use super::Keys;
use super::table::Table;
use crate::error::StorageError;

impl Keys<'_> {
    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_owes(&self, identity: &str) -> Result<bool, StorageError> {
        let head = self.scoped(Table::Restores, identity)?;
        self.holds(head)
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_owe(&mut self, identity: &str) -> Result<(), StorageError> {
        let head = self.scoped(Table::Restores, identity)?;
        self.write(head, Vec::new());
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_skip(
        &mut self,
        identity: &str,
        (table, row): (&str, &str),
        gone: bool,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Restores, identity, table, row)?;
        if gone {
            self.write(key, Vec::new());
        } else {
            self.delete(key);
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_skips(
        &self,
        identity: &str,
        (table, row): (&str, &str),
    ) -> Result<bool, StorageError> {
        let key = self.rowed(Table::Restores, identity, table, row)?;
        self.holds(key)
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_refuses(&self) -> Result<bool, StorageError> {
        self.holds(self.table(Table::Restores))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_refuse(&mut self, refused: bool) {
        let key = self.table(Table::Restores);
        if refused {
            self.write(key, Vec::new());
        } else {
            self.delete(key);
        }
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn restore_settle(&mut self, identity: &str) -> Result<(), StorageError> {
        let head = self.scoped(Table::Restores, identity)?;
        self.clear(&head);
        Ok(())
    }
}
