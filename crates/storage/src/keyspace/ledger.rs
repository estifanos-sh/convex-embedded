//! The ledger tables, each keyed by identity first:
//!
//! - meta: `[identity][key]` → the value's text;
//! - mutations: `[identity][mutation id]` → status, owner, result, error: the receipt of the answer
//!   a call got, kept for the worker (`owner`) that may replay the call under the same id until it
//!   acknowledges the answer or ends, with `MutationsByOwner` `[identity][owner][mutation id]`
//!   listing each owner's receipts;
//! - blobs: `[identity][key]` → the bytes.

use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{MutationRecord, MutationStatus};

/// One mutation receipt.
pub(crate) struct MutationRow<'a> {
    pub(crate) owner: &'a str,
    pub(crate) status: MutationStatus,
    pub(crate) result: Option<&'a value::Value>,
    pub(crate) error: Option<&'a str>,
    pub(crate) data: Option<&'a value::Value>,
}

/// A stored receipt, decoded.
struct Stored {
    status: MutationStatus,
    owner: String,
    result: Option<value::Value>,
    error: Option<String>,
    data: Option<value::Value>,
}

#[cold]
#[inline(never)]
fn status_corrupt(got: &str) -> StorageError {
    StorageError::Decode {
        expected: "mutation status",
        index: 1,
        got: got.to_owned(),
    }
}

#[cold]
#[inline(never)]
fn held(what: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("UNIQUE constraint failed: {what}"))
}

impl MutationRow<'_> {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(self.status.as_str())
            .text(self.owner)
            .opt_value(self.result)
            .opt_text(self.error)
            .opt_value(self.data)
            .into_bytes()
    }
}

impl Stored {
    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let status = values.text_ref()?;
        let status = MutationStatus::decode(status).ok_or_else(|| status_corrupt(status))?;
        Ok(Self {
            status,
            owner: values.text()?,
            result: values.opt_value()?,
            error: values.opt_text()?,
            data: values.opt_value()?,
        })
    }

    fn row(&self) -> MutationRow<'_> {
        MutationRow {
            owner: &self.owner,
            status: self.status,
            result: self.result.as_ref(),
            error: self.error.as_deref(),
            data: self.data.as_ref(),
        }
    }
}

impl Keys<'_> {
    fn meta_key(&self, identity: &str, key: &str) -> Vec<u8> {
        self.key(Table::Meta, &[identity, key]).into_bytes()
    }

    pub(crate) fn meta_read(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(&self.meta_key(identity, key))
    }

    pub(crate) fn meta_write(&mut self, identity: &str, key: &str, value: &[u8]) {
        let key = self.meta_key(identity, key);
        self.write(key, value.to_vec());
    }

    pub(crate) fn meta_delete(&mut self, identity: &str, key: &str) {
        let key = self.meta_key(identity, key);
        self.delete(key);
    }

    fn mutation_key(&self, identity: &str, mutation_id: &str) -> Vec<u8> {
        self.key(Table::Mutations, &[identity, mutation_id])
            .into_bytes()
    }

    fn mutation_owner_key(&self, identity: &str, owner: &str, mutation_id: &str) -> Vec<u8> {
        self.key(Table::MutationsByOwner, &[identity, owner, mutation_id])
            .into_bytes()
    }

    fn mutation_stored(
        &mut self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<Stored>, StorageError> {
        self.read(&self.mutation_key(identity, mutation_id))?
            .map(|bytes| Stored::decode(&bytes))
            .transpose()
    }

    pub(crate) fn mutation_read(
        &mut self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        Ok(self
            .mutation_stored(identity, mutation_id)?
            .map(|stored| MutationRecord {
                mutation_id: mutation_id.to_owned(),
                status: stored.status,
                result: stored.result,
                error: stored.error,
                data: stored.data,
            }))
    }

    /// Records a new receipt; one the identity already holds is refused.
    pub(crate) fn mutation_insert(
        &mut self,
        identity: &str,
        mutation_id: &str,
        row: &MutationRow<'_>,
    ) -> Result<(), StorageError> {
        let key = self.mutation_key(identity, mutation_id);
        if self.read(&key)?.is_some() {
            return Err(held("__embedded_mutations.mutation_id"));
        }
        self.write(key, row.encode());
        let index = self.mutation_owner_key(identity, row.owner, mutation_id);
        self.write(index, Vec::new());
        Ok(())
    }

    /// Rewrites a committed receipt as the closed code its rejecting settlement records.
    pub(crate) fn mutation_reject(
        &mut self,
        identity: &str,
        mutation_id: &str,
        error: &str,
        data: Option<&value::Value>,
    ) -> Result<(), StorageError> {
        let Some(stored) = self.mutation_stored(identity, mutation_id)? else {
            return Ok(());
        };
        if stored.status != MutationStatus::Committed {
            return Ok(());
        }
        let row = MutationRow {
            status: MutationStatus::Rejected,
            result: None,
            error: Some(error),
            data,
            ..stored.row()
        };
        let key = self.mutation_key(identity, mutation_id);
        self.write(key, row.encode());
        Ok(())
    }

    /// Deletes the receipts `owner` acknowledged; a receipt another owner holds stays.
    pub(crate) fn mutation_delete(
        &mut self,
        identity: &str,
        owner: &str,
        mutation_ids: &[String],
    ) -> Result<(), StorageError> {
        for mutation_id in mutation_ids {
            let held = self
                .mutation_stored(identity, mutation_id)?
                .is_some_and(|stored| stored.owner == owner);
            if held {
                let key = self.mutation_key(identity, mutation_id);
                self.delete(key);
                let index = self.mutation_owner_key(identity, owner, mutation_id);
                self.delete(index);
            }
        }
        Ok(())
    }

    /// Deletes every receipt `owner` holds.
    pub(crate) fn mutation_owner_clear(
        &mut self,
        identity: &str,
        owner: &str,
    ) -> Result<(), StorageError> {
        let prefix = self.key(Table::MutationsByOwner, &[identity, owner]);
        let mut held = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                held.push(fields.text()?);
                Ok(true)
            },
        )?;
        for mutation_id in &held {
            let key = self.mutation_key(identity, mutation_id);
            self.delete(key);
        }
        self.clear(&prefix);
        Ok(())
    }

    /// Every owner holding a receipt, one seek each.
    pub(crate) fn mutation_owners_read(
        &mut self,
        identity: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.key(Table::MutationsByOwner, &[identity]);
        let mut owners = Vec::new();
        let mut after = None;
        loop {
            let mut next = None;
            self.range(
                &prefix,
                after.as_deref(),
                lsm::Order::Asc,
                1,
                &mut |mut fields, _| {
                    next = Some(fields.text()?);
                    Ok(false)
                },
            )?;
            let Some(owner) = next else {
                return Ok(owners);
            };
            after = Some(prefix.clone().text(&owner).end());
            owners.push(owner);
        }
    }

    fn blob_key(&self, identity: &str, key: &str) -> Vec<u8> {
        self.key(Table::Blobs, &[identity, key]).into_bytes()
    }

    pub(crate) fn blob_read(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(&self.blob_key(identity, key))
    }

    pub(crate) fn blob_write(&mut self, identity: &str, key: &str, bytes: Vec<u8>) {
        let key = self.blob_key(identity, key);
        self.write(key, bytes);
    }

    pub(crate) fn blob_delete(&mut self, identity: &str, key: &str) {
        let key = self.blob_key(identity, key);
        self.delete(key);
    }
}
