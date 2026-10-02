//! A row's local history, per identity:
//!
//! - revs: `[Revs][identity][table][row][rev]` → the snapshot, frontier, lifecycle and times;
//! - dirty heads: `[DirtyHeads][identity][table][row]` → the pending change, with
//!   `[DirtyHeadsBySeq][identity][updated sequence][table][row]` ordering them by the commit
//!   that last touched them.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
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
    pub(crate) base_root_id: Option<String>,
    pub(crate) base_node_id: Option<String>,
    pub(crate) logical_clock: f64,
}

/// The server base a dirty head records, when a write takes it from the row's projection.
pub(crate) struct Base {
    pub(crate) server_document_id: Option<String>,
    pub(crate) projection_hash: Option<String>,
    pub(crate) root_id: Option<String>,
    pub(crate) node_id: Option<String>,
}

#[cold]
#[inline(never)]
fn undecodable(expected: &'static str, got: &str) -> StorageError {
    StorageError::Decode {
        expected,
        index: 0,
        got: got.to_owned(),
    }
}

impl Dirty {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(self.op.as_str())
            .int(self.first_commit_seq)
            .int(self.updated_commit_seq)
            .int(self.created_time)
            .int(self.updated_time)
            .opt_text(self.server_document_id.as_deref())
            .opt_text(self.base_projection_hash.as_deref())
            .opt_text(self.base_root_id.as_deref())
            .opt_text(self.base_node_id.as_deref())
            .real(self.logical_clock)
            .into_bytes()
    }

    fn decode(row: RowKey, bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let op = values.text_ref()?;
        let op = RowChangeOp::decode(op).ok_or_else(|| undecodable("dirty head operation", op))?;
        Ok(Self {
            row,
            op,
            first_commit_seq: values.int()?,
            updated_commit_seq: values.int()?,
            created_time: values.int()?,
            updated_time: values.int()?,
            server_document_id: values.opt_text()?,
            base_projection_hash: values.opt_text()?,
            base_root_id: values.opt_text()?,
            base_node_id: values.opt_text()?,
            logical_clock: values.real()?,
        })
    }
}

impl Keys<'_> {
    fn rev_key(&self, identity: &str, key: &RevKey) -> Key {
        self.key(
            Table::Revs,
            &[identity, &key.row.table, &key.row.document_id, &key.rev_id],
        )
    }

    pub(crate) fn rev_write(&mut self, identity: &str, state: &RevState, now_ms: i64) {
        let archived = state.lifecycle.archived();
        let record = Record::default()
            .bytes(&state.snapshot)
            .bytes(&state.frontier)
            .text(state.lifecycle.as_str())
            .opt_text(archived.map(|value| value.parent.as_str()))
            .opt_text(archived.and_then(|value| value.server_rev_id.as_deref()))
            .opt_text(archived.and_then(|value| value.server_root_id.as_deref()))
            .opt_text(archived.and_then(|value| value.server_node_id.as_deref()))
            .opt_text(archived.and_then(|value| value.base_root_id.as_deref()))
            .opt_text(archived.and_then(|value| value.base_node_id.as_deref()))
            .int(now_ms);
        let key = self.rev_key(identity, &state.key).into_bytes();
        self.write(key, record.into_bytes());
    }

    pub(crate) fn rev_read(
        &mut self,
        identity: &str,
        key: &RevKey,
    ) -> Result<Option<RevState>, StorageError> {
        let Some(bytes) = self.read(self.rev_key(identity, key).as_bytes())? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        let snapshot = values.bytes()?.to_vec();
        let frontier = values.bytes()?.to_vec();
        let lifecycle = values.text()?;
        let lifecycle_state = RevLifecycle::decode(
            &lifecycle,
            values.opt_text()?,
            values.opt_text()?,
            values.opt_text()?,
            values.opt_text()?,
            values.opt_text()?,
            values.opt_text()?,
        )
        .ok_or_else(|| undecodable("revision lifecycle", &lifecycle))?;
        Ok(Some(RevState {
            key: key.clone(),
            snapshot,
            frontier,
            lifecycle: lifecycle_state,
            updated_time: values.int()?,
        }))
    }

    pub(crate) fn rev_delete(&mut self, identity: &str, key: &RevKey) {
        let key = self.rev_key(identity, key).into_bytes();
        self.delete(key);
    }

    fn dirty_key(&self, identity: &str, row: &RowKey) -> Key {
        self.key(Table::DirtyHeads, &[identity, &row.table, &row.document_id])
    }

    fn dirty_seq_key(&self, identity: &str, dirty: &Dirty) -> Vec<u8> {
        self.key(Table::DirtyHeadsBySeq, &[identity])
            .int(dirty.updated_commit_seq)
            .text(&dirty.row.table)
            .text(&dirty.row.document_id)
            .into_bytes()
    }

    pub(crate) fn dirty_read(
        &mut self,
        identity: &str,
        row: &RowKey,
    ) -> Result<Option<Dirty>, StorageError> {
        self.read(self.dirty_key(identity, row).as_bytes())?
            .map(|bytes| Dirty::decode(row.clone(), &bytes))
            .transpose()
    }

    pub(crate) fn dirty_has(&mut self, identity: &str, row: &RowKey) -> Result<bool, StorageError> {
        Ok(self
            .read(self.dirty_key(identity, row).as_bytes())?
            .is_some())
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
        logical_clock: f64,
        base: Option<Base>,
    ) -> Result<(), StorageError> {
        let held = self.dirty_read(identity, row)?;
        if let Some(held) = &held {
            let index = self.dirty_seq_key(identity, held);
            self.delete(index);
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
            base_root_id: None,
            base_node_id: None,
            logical_clock,
        });
        dirty.op = op;
        dirty.updated_commit_seq = commit_seq;
        dirty.updated_time = now_ms;
        dirty.logical_clock = logical_clock;
        if let Some(base) = base {
            dirty.server_document_id = base.server_document_id;
            dirty.base_projection_hash = base.projection_hash;
            dirty.base_root_id = base.root_id;
            dirty.base_node_id = base.node_id;
        }
        let index = self.dirty_seq_key(identity, &dirty);
        self.write(index, Vec::new());
        let key = self.dirty_key(identity, row).into_bytes();
        self.write(key, dirty.encode());
        Ok(())
    }

    pub(crate) fn dirty_delete(
        &mut self,
        identity: &str,
        row: &RowKey,
    ) -> Result<(), StorageError> {
        if let Some(held) = self.dirty_read(identity, row)? {
            let index = self.dirty_seq_key(identity, &held);
            self.delete(index);
            let key = self.dirty_key(identity, row).into_bytes();
            self.delete(key);
        }
        Ok(())
    }

    /// Every pending change of `identity`, by the sequence that last touched it, then table and
    /// row.
    pub(crate) fn dirty_list(&mut self, identity: &str) -> Result<Vec<Dirty>, StorageError> {
        let prefix = self.key(Table::DirtyHeadsBySeq, &[identity]);
        let mut rows = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                fields.int()?;
                rows.push(RowKey {
                    table: fields.text()?,
                    document_id: fields.text()?,
                });
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            if let Some(dirty) = self.dirty_read(identity, row)? {
                out.push(dirty);
            }
        }
        Ok(out)
    }

    /// The rows whose pending change `commit_seq` last touched.
    pub(crate) fn dirty_at(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Vec<RowKey>, StorageError> {
        let prefix = self
            .key(Table::DirtyHeadsBySeq, &[identity])
            .int(commit_seq);
        let mut rows = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                rows.push(RowKey {
                    table: fields.text()?,
                    document_id: fields.text()?,
                });
                Ok(true)
            },
        )?;
        Ok(rows)
    }

    /// The highest commit sequence a pending change of `identity` holds, or 0.
    pub(crate) fn dirty_seq_high(&mut self, identity: &str) -> Result<i64, StorageError> {
        let prefix = self.key(Table::DirtyHeadsBySeq, &[identity]);
        let mut high = 0;
        self.range(&prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            high = fields.int()?;
            Ok(false)
        })?;
        Ok(high)
    }
}
