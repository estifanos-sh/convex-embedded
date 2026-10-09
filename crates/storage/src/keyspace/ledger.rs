//! The ledger tables, each keyed by identity first:
//!
//! - meta: `[identity][key]` → the value's text;
//! - mutations: `[identity][mutation id]` → status, call (name and args), result, error, commit
//!   sequence. A row holds its call and result only while it can still commit or settle; a
//!   rejected or failed row keeps only the verdict a same-id retry answers, and an applied
//!   settlement deletes the row;
//! - blobs: `[identity][key]` → the bytes.

use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{MutationRecord, MutationStatus};

/// One mutation row.
pub(crate) struct MutationRow<'a> {
    /// The name and args, held while the mutation is accepted or committed and unsettled.
    pub(crate) call: Option<(&'a str, &'a value::Value)>,
    pub(crate) status: MutationStatus,
    pub(crate) result: Option<&'a value::Value>,
    pub(crate) error: Option<&'a str>,
    pub(crate) commit_seq: Option<i64>,
}

/// What settling a mutation writes over it.
pub(crate) struct Outcome<'a> {
    pub(crate) status: MutationStatus,
    pub(crate) result: Option<&'a value::Value>,
    pub(crate) error: Option<&'a str>,
    pub(crate) commit_seq: Seq,
}

/// Whether a settlement keeps the mutation's commit sequence or writes another.
#[derive(Clone, Copy)]
pub(crate) enum Seq {
    Keep,
    Write(Option<i64>),
}

/// A stored mutation row, decoded.
struct Stored {
    call: Option<(String, value::Value)>,
    status: MutationStatus,
    result: Option<value::Value>,
    error: Option<String>,
    commit_seq: Option<i64>,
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
            .opt_text(self.call.map(|(name, _)| name))
            .opt_value(self.call.map(|(_, args)| args))
            .opt_value(self.result)
            .opt_text(self.error)
            .opt_int(self.commit_seq)
            .into_bytes()
    }
}

impl Stored {
    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let status = values.text_ref()?;
        let status = MutationStatus::decode(status).ok_or_else(|| status_corrupt(status))?;
        let call = values.opt_text()?.zip(values.opt_value()?);
        Ok(Self {
            call,
            status,
            result: values.opt_value()?,
            error: values.opt_text()?,
            commit_seq: values.opt_int()?,
        })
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

    fn mutation_key(&self, identity: &str, mutation_id: &str) -> Vec<u8> {
        self.key(Table::Mutations, &[identity, mutation_id])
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
                commit_seq: stored.commit_seq,
            }))
    }

    /// The name and args a mutation was recorded with, while its row holds them.
    pub(crate) fn mutation_call_read(
        &mut self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<(String, value::Value)>, StorageError> {
        Ok(self
            .mutation_stored(identity, mutation_id)?
            .and_then(|stored| stored.call))
    }

    /// Records a new mutation; one the identity already holds is refused.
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
        Ok(())
    }

    /// Rewrites a mutation's outcome when its status is one `from` admits; answers whether it did.
    pub(crate) fn mutation_settle(
        &mut self,
        identity: &str,
        mutation_id: &str,
        from: &dyn Fn(MutationStatus) -> bool,
        outcome: &Outcome<'_>,
    ) -> Result<bool, StorageError> {
        let Some(stored) = self.mutation_stored(identity, mutation_id)? else {
            return Ok(false);
        };
        if !from(stored.status) {
            return Ok(false);
        }
        let holds_call = matches!(
            outcome.status,
            MutationStatus::Accepted | MutationStatus::Committed
        );
        let row = MutationRow {
            call: stored
                .call
                .as_ref()
                .filter(|_| holds_call)
                .map(|(name, args)| (name.as_str(), args)),
            status: outcome.status,
            result: outcome.result,
            error: outcome.error,
            commit_seq: match outcome.commit_seq {
                Seq::Keep => stored.commit_seq,
                Seq::Write(seq) => seq,
            },
        };
        let key = self.mutation_key(identity, mutation_id);
        self.write(key, row.encode());
        Ok(true)
    }

    /// Deletes a mutation's row, if it holds one.
    pub(crate) fn mutation_delete(
        &mut self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.mutation_key(identity, mutation_id);
        if self.read(&key)?.is_some() {
            self.delete(key);
        }
        Ok(())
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
