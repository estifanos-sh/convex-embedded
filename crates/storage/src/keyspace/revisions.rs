//! A row's local history, per identity:
//!
//! - revs: `[Revs][identity][table][row][rev]` → the snapshot, frontier, lifecycle and times;
//! - dirty heads: `[DirtyHeads][identity][table][row]` → the pending change, with
//!   `[DirtyHeadsBySeq][identity][updated sequence][table][row]` ordering them by the commit
//!   that last touched them, and `[DirtyHeadsByCommit][identity][committed at][table][row]` a
//!   queue of those a settled write keeps, by the deployment time each waits for.

use super::Keys;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{RevKey, RevLifecycle, RevState, RowChangeOp, RowKey};

/// A row's pending local change.
#[derive(Clone, Debug)]
pub(crate) struct Dirty {
    pub(crate) row: RowKey,
    pub(crate) op: RowChangeOp,
    pub(crate) first_commit_seq: i64,
    pub(crate) updated_commit_seq: i64,
    pub(crate) created_time: i64,
    pub(crate) updated_time: i64,
    pub(crate) server_document_id: Option<String>,
    pub(crate) base_projection_hash: Option<String>,
    /// The deployment time a settled write waits for a page to answer at.
    pub(crate) committed_at: Option<i64>,
}

/// The server base a dirty head records, when a write takes it from the row's projection.
pub(crate) struct Base {
    pub(crate) server_document_id: Option<String>,
    pub(crate) projection_hash: Option<String>,
}

impl Dirty {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .flag(matches!(self.op, RowChangeOp::Delete))
            .int(self.first_commit_seq)
            .int(self.updated_commit_seq)
            .int(self.created_time)
            .int(self.updated_time)
            .opt_packed(self.server_document_id.as_deref())
            .opt_packed(self.base_projection_hash.as_deref())
            .opt_int(self.committed_at)
            .into_bytes()
    }

    fn decode(row: RowKey, bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let op = if values.flag()? {
            RowChangeOp::Delete
        } else {
            RowChangeOp::Write
        };
        Ok(Self {
            row,
            op,
            first_commit_seq: values.int()?,
            updated_commit_seq: values.int()?,
            created_time: values.int()?,
            updated_time: values.int()?,
            server_document_id: values.opt_packed()?,
            base_projection_hash: values.opt_packed()?,
            committed_at: values.opt_int()?,
        })
    }
}

impl Keys<'_> {
    fn rev_key(&self, identity: &str, key: &RevKey) -> Result<Key, StorageError> {
        Ok(self
            .rowed(Table::Revs, identity, &key.row.table, &key.row.document_id)?
            .text(&key.rev_id))
    }

    pub(crate) fn rev_write(
        &mut self,
        identity: &str,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let record = Record::default()
            .bytes(&state.snapshot)
            .opt_text(state.lifecycle.parent())
            .int(now_ms);
        let key = self.rev_key(identity, &state.key)?.into_bytes();
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn rev_read(
        &mut self,
        identity: &str,
        key: &RevKey,
    ) -> Result<Option<RevState>, StorageError> {
        let Some(bytes) = self.read(self.rev_key(identity, key)?)? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        let snapshot = values.bytes()?.to_vec();
        let lifecycle =
            values
                .opt_text()?
                .map_or(RevLifecycle::Current, |parent| RevLifecycle::Archived {
                    parent,
                });
        Ok(Some(RevState {
            key: key.clone(),
            snapshot,
            lifecycle,
            updated_time: values.int()?,
        }))
    }

    /// Deletes the revision `key` when the row holds it.
    pub(crate) fn rev_delete(&mut self, identity: &str, key: &RevKey) -> Result<(), StorageError> {
        let key = self.rev_key(identity, key)?.into_bytes();
        self.delete_held(key)
    }

    fn dirty_key(&self, identity: &str, row: &RowKey) -> Result<Key, StorageError> {
        self.rowed(Table::DirtyHeads, identity, &row.table, &row.document_id)
    }

    fn dirty_seq_key(&self, identity: &str, dirty: &Dirty) -> Result<Vec<u8>, StorageError> {
        let at = self
            .scoped(Table::DirtyHeadsBySeq, identity)?
            .ordinal(dirty.updated_commit_seq.cast_unsigned());
        Ok(self
            .row_named(at, &dirty.row.table, &dirty.row.document_id)?
            .into_bytes())
    }

    fn committed(&self, identity: &str) -> Result<super::fronts::Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::DirtyHeadsByCommit, identity)?))
    }

    fn dirty_commit_key(
        &self,
        identity: &str,
        dirty: &Dirty,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(at) = dirty.committed_at else {
            return Ok(None);
        };
        let key = self.scoped(Table::DirtyHeadsByCommit, identity)?.int(at);
        Ok(Some(
            self.row_named(key, &dirty.row.table, &dirty.row.document_id)?
                .into_bytes(),
        ))
    }

    fn dirty_index(&mut self, identity: &str, dirty: &Dirty) -> Result<(), StorageError> {
        let index = self.dirty_seq_key(identity, dirty)?;
        self.write(index, Vec::new());
        if let Some(key) = self.dirty_commit_key(identity, dirty)? {
            let queue = self.committed(identity)?;
            self.queue_write(&queue, key, Vec::new())?;
        }
        Ok(())
    }

    fn dirty_unindex(&mut self, identity: &str, dirty: &Dirty) -> Result<(), StorageError> {
        let index = self.dirty_seq_key(identity, dirty)?;
        self.delete(index);
        if let Some(key) = self.dirty_commit_key(identity, dirty)? {
            let queue = self.committed(identity)?;
            self.queue_delete(&queue, key)?;
        }
        Ok(())
    }

    pub(crate) fn dirty_read(
        &mut self,
        identity: &str,
        row: &RowKey,
    ) -> Result<Option<Dirty>, StorageError> {
        self.read(self.dirty_key(identity, row)?)?
            .map(|bytes| Dirty::decode(row.clone(), &bytes))
            .transpose()
    }

    pub(crate) fn dirty_has(&mut self, identity: &str, row: &RowKey) -> Result<bool, StorageError> {
        Ok(self.read(self.dirty_key(identity, row)?)?.is_some())
    }

    pub(crate) fn dirty_in(&mut self, identity: &str, table: &str) -> Result<bool, StorageError> {
        let prefix = self.table_named(self.scoped(Table::DirtyHeads, identity)?, table)?;
        let mut held = false;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }

    /// Records a change to `row` at `commit_seq`: a row with no pending change starts one, and one
    /// with a change keeps its first sequence and creation time. A `base` replaces the server
    /// base the head records; without one a new head records none and an old one keeps its own.
    #[expect(clippy::too_many_arguments, reason = "one dirty-head upsert")]
    pub(crate) fn dirty_write(
        &mut self,
        identity: &str,
        row: &RowKey,
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
        committed_at: Option<i64>,
        base: Option<Base>,
    ) -> Result<(), StorageError> {
        let held = self.dirty_read(identity, row)?;
        if let Some(held) = &held {
            self.dirty_unindex(identity, held)?;
        }
        let mut dirty = held.unwrap_or_else(|| Dirty {
            row: row.clone(),
            op,
            first_commit_seq: commit_seq,
            updated_commit_seq: commit_seq,
            created_time: now_ms,
            updated_time: now_ms,
            server_document_id: None,
            base_projection_hash: None,
            committed_at,
        });
        dirty.op = op;
        dirty.updated_commit_seq = commit_seq;
        dirty.updated_time = now_ms;
        dirty.committed_at = committed_at;
        if let Some(base) = base {
            dirty.server_document_id = base.server_document_id;
            dirty.base_projection_hash = base.projection_hash;
        }
        self.dirty_index(identity, &dirty)?;
        let key = self.dirty_key(identity, row)?.into_bytes();
        self.write(key, dirty.encode());
        Ok(())
    }

    /// Writes the first dirty head of a row whose id this commit minted, which no head holds
    /// (docs/spec/storage/ids.md, Minted).
    pub(crate) fn dirty_minted(
        &mut self,
        identity: &str,
        row: &RowKey,
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let dirty = Dirty {
            row: row.clone(),
            op,
            first_commit_seq: commit_seq,
            updated_commit_seq: commit_seq,
            created_time: now_ms,
            updated_time: now_ms,
            server_document_id: None,
            base_projection_hash: None,
            committed_at: None,
        };
        self.dirty_index(identity, &dirty)?;
        let key = self.dirty_key(identity, row)?.into_bytes();
        self.write(key, dirty.encode());
        Ok(())
    }

    pub(crate) fn dirty_delete(
        &mut self,
        identity: &str,
        row: &RowKey,
    ) -> Result<(), StorageError> {
        if let Some(held) = self.dirty_read(identity, row)? {
            self.dirty_unindex(identity, &held)?;
            let key = self.dirty_key(identity, row)?.into_bytes();
            self.delete(key);
        }
        Ok(())
    }

    /// Files `table`'s row `from`'s revisions and pending change under `to`.
    pub(crate) fn revisions_rekey(
        &mut self,
        identity: &str,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        let revs = self.rowed(Table::Revs, identity, table, from)?;
        let moved = self.rowed(Table::Revs, identity, table, to)?;
        self.moved(&revs, &moved, &mut |_, value| Ok(value))?;
        let row = RowKey {
            table: table.to_owned(),
            document_id: from.to_owned(),
        };
        let Some(mut dirty) = self.dirty_read(identity, &row)? else {
            return Ok(());
        };
        self.dirty_delete(identity, &row)?;
        to.clone_into(&mut dirty.row.document_id);
        self.dirty_index(identity, &dirty)?;
        let key = self.dirty_key(identity, &dirty.row)?.into_bytes();
        self.write(key, dirty.encode());
        Ok(())
    }

    /// The rows whose pending change `commit_seq` last touched.
    pub(crate) fn dirty_at(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Vec<RowKey>, StorageError> {
        let prefix = self
            .scoped(Table::DirtyHeadsBySeq, identity)?
            .ordinal(commit_seq.cast_unsigned());
        let keys = &*self;
        let mut rows = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let (table, document_id) = keys.row_of(&mut fields)?;
                rows.push(RowKey { table, document_id });
                Ok(true)
            },
        )?;
        Ok(rows)
    }

    /// The rows a settled write keeps for a deployment time at or before `through`, oldest first,
    /// at most `limit` of them.
    pub(crate) fn dirty_committed_through(
        &mut self,
        identity: &str,
        through: i64,
        limit: usize,
    ) -> Result<Vec<RowKey>, StorageError> {
        let queue = self.committed(identity)?;
        let keys = &*self;
        let mut rows = Vec::new();
        self.queue_range(
            &queue,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                if fields.int()? > through {
                    return Ok(false);
                }
                let (table, document_id) = keys.row_of(&mut fields)?;
                rows.push(RowKey { table, document_id });
                Ok(true)
            },
        )?;
        Ok(rows)
    }

    /// Whether a settled write of `identity` keeps any row for a deployment time.
    pub(crate) fn dirty_committed_any(&mut self, identity: &str) -> Result<bool, StorageError> {
        let queue = self.committed(identity)?;
        self.queue_held(&queue)
    }

    /// The highest commit sequence a pending change of `identity` holds, or 0.
    pub(crate) fn dirty_seq_high(&mut self, identity: &str) -> Result<i64, StorageError> {
        let prefix = self.scoped(Table::DirtyHeadsBySeq, identity)?;
        let mut high = 0;
        self.range(prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            high = fields.ordinal()?.cast_signed();
            Ok(false)
        })?;
        Ok(high)
    }
}
