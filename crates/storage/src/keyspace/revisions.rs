//! docs/spec/storage/layout.md, Revisions

use super::Keys;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::store::REVISIONS;
use crate::types::{RevKey, RevLifecycle, RevState, RowChangeOp, RowKey};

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
    pub(crate) committed_at: Option<i64>,
}

pub(crate) struct Base {
    pub(crate) server_document_id: Option<String>,
    pub(crate) projection_hash: Option<String>,
}

impl Dirty {
    fn encode(&self) -> Vec<u8> {
        Record::exact(&|record| {
            record
                .flag(matches!(self.op, RowChangeOp::Delete))
                .int(self.first_commit_seq)
                .int(self.updated_commit_seq)
                .int(self.created_time)
                .int(self.updated_time)
                .opt_packed(self.server_document_id.as_deref())
                .opt_packed(self.base_projection_hash.as_deref())
                .opt_int(self.committed_at)
        })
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

    fn updated(bytes: &[u8]) -> Result<i64, StorageError> {
        let mut values = Values::new(bytes);
        values.flag()?;
        values.int()?;
        values.int()
    }

    fn committed(bytes: &[u8]) -> Result<Option<i64>, StorageError> {
        let mut values = Values::new(bytes);
        values.flag()?;
        for _ in 0..4 {
            values.int()?;
        }
        values.opt_bytes()?;
        values.opt_bytes()?;
        values.opt_int()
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

    pub(crate) fn rev_delete(
        &mut self,
        identity: &str,
        (table, document_id): (&str, &str),
        rev_id: &str,
    ) -> Result<(), StorageError> {
        let key = self
            .rowed(Table::Revs, identity, table, document_id)?
            .text(rev_id)
            .into_bytes();
        self.delete_held(key)
    }

    fn dirty_key(
        &self,
        identity: &str,
        table: &str,
        document_id: &str,
    ) -> Result<Key, StorageError> {
        self.rowed(Table::DirtyHeads, identity, table, document_id)
    }

    fn committed(&self, identity: &str) -> Result<super::fronts::Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::DirtyHeadsByCommit, identity)?))
    }

    fn dirty_commit_key(
        &self,
        identity: &str,
        committed_at: Option<i64>,
        table: &str,
        document_id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(at) = committed_at else {
            return Ok(None);
        };
        let key = self.scoped(Table::DirtyHeadsByCommit, identity)?.int(at);
        Ok(Some(self.row_named(key, table, document_id)?.into_bytes()))
    }

    fn dirty_seq_key(
        &self,
        identity: &str,
        updated_commit_seq: i64,
        table: &str,
        document_id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        if table != REVISIONS {
            return Ok(None);
        }
        let at = self
            .scoped(Table::DirtyRevisionsBySeq, identity)?
            .ordinal(updated_commit_seq.cast_unsigned());
        Ok(Some(self.row_named(at, table, document_id)?.into_bytes()))
    }

    fn dirty_index(&mut self, identity: &str, dirty: &Dirty) -> Result<(), StorageError> {
        self.dirty_indexed(
            identity,
            dirty.committed_at,
            dirty.updated_commit_seq,
            &dirty.row.table,
            &dirty.row.document_id,
        )
    }

    fn dirty_indexed(
        &mut self,
        identity: &str,
        committed_at: Option<i64>,
        updated_commit_seq: i64,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        if let Some(key) = self.dirty_commit_key(identity, committed_at, table, document_id)? {
            let queue = self.committed(identity)?;
            self.queue_write(&queue, key, &|record| record)?;
        }
        if let Some(key) = self.dirty_seq_key(identity, updated_commit_seq, table, document_id)? {
            self.write(key, Vec::new());
        }
        Ok(())
    }

    fn dirty_unindex(
        &mut self,
        identity: &str,
        committed_at: Option<i64>,
        updated_commit_seq: i64,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        if let Some(key) = self.dirty_commit_key(identity, committed_at, table, document_id)? {
            let queue = self.committed(identity)?;
            self.queue_delete(&queue, key)?;
        }
        if let Some(key) = self.dirty_seq_key(identity, updated_commit_seq, table, document_id)? {
            self.delete(key);
        }
        Ok(())
    }

    pub(crate) fn dirty_read(
        &mut self,
        identity: &str,
        table: &str,
        document_id: &str,
    ) -> Result<Option<Dirty>, StorageError> {
        self.decoded(self.dirty_key(identity, table, document_id)?, |bytes| {
            let row = RowKey {
                table: table.to_owned(),
                document_id: document_id.to_owned(),
            };
            Dirty::decode(row, bytes)
        })
    }

    pub(crate) fn dirty_updated(
        &mut self,
        identity: &str,
        table: &str,
        document_id: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.decoded(
            self.dirty_key(identity, table, document_id)?,
            Dirty::updated,
        )
    }

    pub(crate) fn dirty_has(
        &mut self,
        identity: &str,
        table: &str,
        document_id: &str,
    ) -> Result<bool, StorageError> {
        self.holds(self.rowed(Table::DirtyHeads, identity, table, document_id)?)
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

    #[expect(clippy::too_many_arguments, reason = "one dirty-head upsert")]
    pub(crate) fn dirty_write(
        &mut self,
        identity: &str,
        (table, document_id): (&str, &str),
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
        committed_at: Option<i64>,
        base: Option<&Base>,
    ) -> Result<(), StorageError> {
        let key = self.dirty_key(identity, table, document_id)?;
        let restamped = self.decoded(key, |bytes| {
            let mut values = Values::new(bytes);
            values.flag()?;
            let first_commit_seq = values.int()?;
            let updated_commit_seq = values.int()?;
            let created_time = values.int()?;
            values.int()?;
            let server_document_id = values.opt_bytes()?;
            let base_projection_hash = values.opt_bytes()?;
            let held_at = values.opt_int()?;
            let kept = base.is_none().then(|| {
                Record::exact(&|record| {
                    record
                        .flag(matches!(op, RowChangeOp::Delete))
                        .int(first_commit_seq)
                        .int(commit_seq)
                        .int(created_time)
                        .int(now_ms)
                        .opt_bytes(server_document_id)
                        .opt_bytes(base_projection_hash)
                        .opt_int(committed_at)
                })
            });
            Ok((
                (first_commit_seq, created_time),
                kept,
                held_at,
                updated_commit_seq,
            ))
        })?;
        let (stamps, kept, moved) = match restamped {
            Some((stamps, kept, held_at, updated_commit_seq)) => {
                let moved = held_at != committed_at
                    || (table == REVISIONS && updated_commit_seq != commit_seq);
                if moved {
                    self.dirty_unindex(identity, held_at, updated_commit_seq, table, document_id)?;
                }
                (stamps, kept, moved)
            }
            None => ((commit_seq, now_ms), None, true),
        };
        if moved {
            self.dirty_indexed(identity, committed_at, commit_seq, table, document_id)?;
        }
        let key = self.dirty_key(identity, table, document_id)?;
        if let Some(kept) = kept {
            self.write(key, kept);
            return Ok(());
        }
        let (server_document_id, projection_hash) = base.map_or((None, None), |base| {
            (
                base.server_document_id.as_deref(),
                base.projection_hash.as_deref(),
            )
        });
        let (first_commit_seq, created_time) = stamps;
        self.write_record(key, &|record| {
            record
                .flag(matches!(op, RowChangeOp::Delete))
                .int(first_commit_seq)
                .int(commit_seq)
                .int(created_time)
                .int(now_ms)
                .opt_packed(server_document_id)
                .opt_packed(projection_hash)
                .opt_int(committed_at)
        });
        Ok(())
    }

    /// docs/spec/storage/ids.md, Minted
    pub(crate) fn dirty_minted(
        &mut self,
        identity: &str,
        (table, document_id): (&str, &str),
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.dirty_indexed(identity, None, commit_seq, table, document_id)?;
        let key = self.dirty_key(identity, table, document_id)?;
        self.write_record(key, &|record| {
            record
                .flag(matches!(op, RowChangeOp::Delete))
                .int(commit_seq)
                .int(commit_seq)
                .int(now_ms)
                .int(now_ms)
                .opt_packed(None)
                .opt_packed(None)
                .opt_int(None)
        });
        Ok(())
    }

    pub(crate) fn dirty_delete(
        &mut self,
        identity: &str,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.dirty_key(identity, table, document_id)?;
        if let Some((committed_at, updated)) = self.decoded(key, |bytes| {
            Ok((Dirty::committed(bytes)?, Dirty::updated(bytes)?))
        })? {
            self.dirty_unindex(identity, committed_at, updated, table, document_id)?;
            let key = self.dirty_key(identity, table, document_id)?.into_bytes();
            self.delete(key);
        }
        Ok(())
    }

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
        let Some(mut dirty) = self.dirty_read(identity, table, from)? else {
            return Ok(());
        };
        self.dirty_delete(identity, table, from)?;
        to.clone_into(&mut dirty.row.document_id);
        self.dirty_index(identity, &dirty)?;
        let key = self
            .dirty_key(identity, &dirty.row.table, &dirty.row.document_id)?
            .into_bytes();
        self.write(key, dirty.encode());
        Ok(())
    }

    pub(crate) fn dirty_revisions_at(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Vec<RowKey>, StorageError> {
        let prefix = self
            .scoped(Table::DirtyRevisionsBySeq, identity)?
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

    pub(crate) fn dirty_committed_any(&mut self, identity: &str) -> Result<bool, StorageError> {
        let queue = self.committed(identity)?;
        self.queue_held(&queue)
    }
}
