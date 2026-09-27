//! The ledger tables, each keyed by identity first:
//!
//! - meta: `[identity][key]` → the value's text;
//! - commits: `[identity][commit sequence]` → source, mutation id, changed tables, with
//!   `CommitsByMutation` `[identity][mutation id][commit sequence]` keeping a mutation id to one
//!   commit;
//! - mutations: `[identity][mutation id]` → name, args, status, result, error, commit sequence,
//!   with `MutationsBySeq` `[identity][commit sequence][mutation id]` for each that holds one;
//! - blobs: `[identity][key]` → the bytes.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{MutationRecord, MutationStatus};

/// One mutation row.
pub(crate) struct MutationRow<'a> {
    pub(crate) name: &'a str,
    pub(crate) args: &'a str,
    pub(crate) status: MutationStatus,
    pub(crate) result: Option<&'a str>,
    pub(crate) error: Option<&'a str>,
    pub(crate) commit_seq: Option<i64>,
}

/// What settling a mutation writes over it.
pub(crate) struct Outcome<'a> {
    pub(crate) status: MutationStatus,
    pub(crate) result: Option<&'a str>,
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
    name: String,
    args: String,
    status: MutationStatus,
    result: Option<String>,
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
            .text(self.name)
            .text(self.args)
            .text(self.status.as_str())
            .opt_text(self.result)
            .opt_text(self.error)
            .opt_int(self.commit_seq)
            .into_bytes()
    }
}

impl Stored {
    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let name = values.text()?;
        let args = values.text()?;
        let status = values.text_ref()?;
        let status = MutationStatus::decode(status).ok_or_else(|| status_corrupt(status))?;
        Ok(Self {
            name,
            args,
            status,
            result: values.opt_text()?,
            error: values.opt_text()?,
            commit_seq: values.opt_int()?,
        })
    }

    fn row(&self) -> MutationRow<'_> {
        MutationRow {
            name: &self.name,
            args: &self.args,
            status: self.status,
            result: self.result.as_deref(),
            error: self.error.as_deref(),
            commit_seq: self.commit_seq,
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
    ) -> Result<Option<String>, StorageError> {
        self.read(&self.meta_key(identity, key))?
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|_| StorageError::Decode {
                    expected: "meta text",
                    index: 0,
                    got: key.to_owned(),
                })
            })
            .transpose()
    }

    pub(crate) fn meta_write(&mut self, identity: &str, key: &str, value: &str) {
        let key = self.meta_key(identity, key);
        self.write(key, value.as_bytes().to_vec());
    }

    /// Records a commit; a mutation id another commit already holds is refused.
    pub(crate) fn commit_write(
        &mut self,
        identity: &str,
        commit_seq: i64,
        source: &str,
        mutation_id: Option<&str>,
        changed_tables: &str,
    ) -> Result<(), StorageError> {
        let key = self.key(Table::Commits, &[identity]).int(commit_seq);
        if self.read(key.as_bytes())?.is_some() {
            return Err(held("__embedded_commits.commit_seq"));
        }
        if let Some(mutation_id) = mutation_id {
            let index = self
                .table(Table::CommitsByMutation)
                .text(identity)
                .text(mutation_id);
            let mut taken = false;
            self.range(&index, None, lsm::Order::Asc, 1, &mut |_, _| {
                taken = true;
                Ok(false)
            })?;
            if taken {
                return Err(held("__embedded_commits.mutation_id"));
            }
            self.write(index.int(commit_seq).into_bytes(), Vec::new());
        }
        let record = Record::default()
            .text(source)
            .opt_text(mutation_id)
            .text(changed_tables)
            .into_bytes();
        self.write(key.into_bytes(), record);
        Ok(())
    }

    /// The highest commit sequence the commits table holds for `identity`.
    pub(crate) fn commits_seq_high(&mut self, identity: &str) -> Result<i64, StorageError> {
        let prefix = self.key(Table::Commits, &[identity]);
        let mut high = 0;
        self.range(&prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            high = fields.int()?;
            Ok(false)
        })?;
        Ok(high)
    }

    /// Deletes the commits at or below `bound`; answers how many.
    pub(crate) fn commits_delete(
        &mut self,
        identity: &str,
        bound: i64,
    ) -> Result<i64, StorageError> {
        let prefix = self.key(Table::Commits, &[identity]);
        let mut doomed = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let seq = fields.int()?;
                if seq > bound {
                    return Ok(false);
                }
                let mut values = Values::new(value);
                values.text_ref()?;
                doomed.push((seq, values.opt_text()?));
                Ok(true)
            },
        )?;
        for (seq, mutation_id) in &doomed {
            if let Some(mutation_id) = mutation_id {
                let index = self
                    .table(Table::CommitsByMutation)
                    .text(identity)
                    .text(mutation_id)
                    .int(*seq);
                self.delete(index.into_bytes());
            }
            let key = prefix.clone().int(*seq);
            self.delete(key.into_bytes());
        }
        Ok(i64::try_from(doomed.len()).unwrap_or(i64::MAX))
    }

    fn mutation_key(&self, identity: &str, mutation_id: &str) -> Key {
        self.key(Table::Mutations, &[identity, mutation_id])
    }

    fn mutation_seq_key(&self, identity: &str, commit_seq: i64, mutation_id: &str) -> Vec<u8> {
        self.key(Table::MutationsBySeq, &[identity])
            .int(commit_seq)
            .text(mutation_id)
            .into_bytes()
    }

    fn mutation_stored(
        &mut self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<Stored>, StorageError> {
        self.read(self.mutation_key(identity, mutation_id).as_bytes())?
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

    /// The name and args a mutation was recorded with.
    pub(crate) fn mutation_call_read(
        &mut self,
        identity: &str,
        mutation_id: &str,
    ) -> Result<Option<(String, String)>, StorageError> {
        Ok(self
            .mutation_stored(identity, mutation_id)?
            .map(|stored| (stored.name, stored.args)))
    }

    /// Records a new mutation; one the identity already holds is refused.
    pub(crate) fn mutation_insert(
        &mut self,
        identity: &str,
        mutation_id: &str,
        row: &MutationRow<'_>,
    ) -> Result<(), StorageError> {
        let key = self.mutation_key(identity, mutation_id);
        if self.read(key.as_bytes())?.is_some() {
            return Err(held("__embedded_mutations.mutation_id"));
        }
        if let Some(seq) = row.commit_seq {
            let index = self.mutation_seq_key(identity, seq, mutation_id);
            self.write(index, Vec::new());
        }
        self.write(key.into_bytes(), row.encode());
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
        let row = MutationRow {
            status: outcome.status,
            result: outcome.result,
            error: outcome.error,
            commit_seq: match outcome.commit_seq {
                Seq::Keep => stored.commit_seq,
                Seq::Write(seq) => seq,
            },
            ..stored.row()
        };
        if row.commit_seq != stored.commit_seq {
            if let Some(seq) = stored.commit_seq {
                let index = self.mutation_seq_key(identity, seq, mutation_id);
                self.delete(index);
            }
            if let Some(seq) = row.commit_seq {
                let index = self.mutation_seq_key(identity, seq, mutation_id);
                self.write(index, Vec::new());
            }
        }
        let key = self.mutation_key(identity, mutation_id);
        self.write(key.into_bytes(), row.encode());
        Ok(true)
    }

    /// The highest commit sequence a mutation of `identity` holds.
    pub(crate) fn mutations_seq_high(&mut self, identity: &str) -> Result<i64, StorageError> {
        let prefix = self.key(Table::MutationsBySeq, &[identity]);
        let mut high = 0;
        self.range(&prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            high = fields.int()?;
            Ok(false)
        })?;
        Ok(high)
    }

    /// Deletes the mutations committed at or below `bound`; answers how many.
    pub(crate) fn mutations_delete(
        &mut self,
        identity: &str,
        bound: i64,
    ) -> Result<i64, StorageError> {
        let prefix = self.key(Table::MutationsBySeq, &[identity]);
        let mut doomed = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let seq = fields.int()?;
                if seq > bound {
                    return Ok(false);
                }
                doomed.push((seq, fields.text()?));
                Ok(true)
            },
        )?;
        for (seq, mutation_id) in &doomed {
            let index = self.mutation_seq_key(identity, *seq, mutation_id);
            self.delete(index);
            let key = self.mutation_key(identity, mutation_id);
            self.delete(key.into_bytes());
        }
        Ok(i64::try_from(doomed.len()).unwrap_or(i64::MAX))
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
