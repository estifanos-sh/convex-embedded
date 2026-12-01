//! The ledger tables, each keyed by identity first:
//!
//! - meta: `[identity][key]` → the value's text;
//! - mutations: `[selector][owner][mutation id]` → status, result, error: the receipt of the answer
//!   a call got, under the store's selector as a client outlives its partition
//!   (docs/spec/runtime/tabs.yaml, Receipt).

use rustc_hash::FxHashSet;

use super::Keys;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{MutationRecord, MutationStatus};

/// One mutation receipt.
pub(crate) struct MutationRow<'a> {
    pub(crate) status: MutationStatus,
    pub(crate) result: Option<&'a value::Value>,
    pub(crate) error: Option<&'a str>,
}

/// A stored receipt, decoded.
struct Stored {
    status: MutationStatus,
    result: Option<value::Value>,
    error: Option<String>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn status_corrupt(got: i64) -> StorageError {
    StorageError::Decode {
        expected: "mutation status",
        index: 1,
        got: got.to_string(),
    }
}

impl MutationRow<'_> {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .int(self.status.ordinal())
            .opt_value(self.result)
            .opt_text(self.error)
            .into_bytes()
    }
}

impl Stored {
    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let status = values.int()?;
        let status = MutationStatus::decode(status).ok_or_else(|| status_corrupt(status))?;
        Ok(Self {
            status,
            result: values.opt_value()?,
            error: values.opt_text()?,
        })
    }
}

impl Keys<'_> {
    fn meta_key(&self, identity: &str, key: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self.keyed(Table::Meta, identity, &[key])?.into_bytes())
    }

    pub(crate) fn meta_read(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(&self.meta_key(identity, key)?)
    }

    /// [`Self::meta_read`] of a key read every commit and rarely written ([`Keys::kept`]).
    pub(crate) fn meta_kept(
        &mut self,
        identity: &str,
        key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.kept(&self.meta_key(identity, key)?)
    }

    pub(crate) fn meta_write(
        &mut self,
        identity: &str,
        key: &str,
        value: &[u8],
    ) -> Result<(), StorageError> {
        let key = self.meta_key(identity, key)?;
        self.write(key, value.to_vec());
        Ok(())
    }

    fn mutation_key(
        &self,
        selector: &str,
        owner: &str,
        mutation_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::Mutations, selector, &[owner, mutation_id])?
            .into_bytes())
    }

    pub(crate) fn mutation_read(
        &mut self,
        selector: &str,
        owner: &str,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        let Some(bytes) = self.read(&self.mutation_key(selector, owner, mutation_id)?)? else {
            return Ok(None);
        };
        let stored = Stored::decode(&bytes)?;
        Ok(Some(MutationRecord {
            mutation_id: mutation_id.to_owned(),
            status: stored.status,
            result: stored.result,
            error: stored.error,
        }))
    }

    pub(crate) fn mutation_write(
        &mut self,
        selector: &str,
        owner: &str,
        mutation_id: &str,
        row: &MutationRow<'_>,
    ) -> Result<(), StorageError> {
        let key = self.mutation_key(selector, owner, mutation_id)?;
        self.write(key, row.encode());
        Ok(())
    }

    pub(crate) fn mutation_delete(
        &mut self,
        selector: &str,
        owner: &str,
        mutation_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.mutation_key(selector, owner, mutation_id)?;
        self.delete(key);
        Ok(())
    }

    pub(crate) fn mutation_owner_keep(
        &mut self,
        selector: &str,
        owner: &str,
        kept: &[String],
    ) -> Result<(), StorageError> {
        let prefix = self.keyed(Table::Mutations, selector, &[owner])?;
        let kept: FxHashSet<&str> = kept.iter().map(String::as_str).collect();
        let mut held = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let mutation_id = fields.text()?;
                if !kept.contains(mutation_id.as_str()) {
                    held.push(mutation_id);
                }
                Ok(true)
            },
        )?;
        for mutation_id in &held {
            self.mutation_delete(selector, owner, mutation_id)?;
        }
        Ok(())
    }

    /// Every owner holding a receipt, one seek each.
    pub(crate) fn mutation_owners_read(
        &mut self,
        selector: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.scoped(Table::Mutations, selector)?;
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
}
