use super::super::{
    CommitOptions, CommitResult, CommitSource, DeleteIn, DocWrite, IdMap, IdMappingContent,
    StorageError, Txn, WriteBatch,
};
use crate::push::Image;
use crate::types::{KeptIds, RowKey};
use value::Value;

impl Txn<'_> {
    /// docs/spec/storage/ids.md, Kept
    pub(super) fn id_revived(
        &self,
        table: &str,
        local_id: &str,
        now_ms: i64,
    ) -> Result<Vec<IdMap>, StorageError> {
        Ok(match self.id_created(table, local_id)? {
            Some((
                IdMappingContent::Deleted {
                    convex_id: Some(convex_id),
                },
                created_time,
            )) => vec![IdMap {
                table: table.to_owned(),
                local_id: local_id.to_owned(),
                mapping: IdMappingContent::Mapped { convex_id },
                created_time,
                updated_time: now_ms,
            }],
            _ => Vec::new(),
        })
    }

    /// docs/spec/sync/pages.yaml, Adopt
    pub(in super::super) fn adopt_accepted_row(
        &self,
        table: &str,
        local_id: &str,
        accepted_row: Option<Value>,
        now_ms: i64,
        revive: bool,
    ) -> Result<Option<CommitResult>, StorageError> {
        let accepted = accepted_row.is_some();
        let mut batch = match accepted_row {
            Some(mut row) => {
                // docs/spec/storage/ids.md, Queued
                let kept = match &mut row {
                    Value::Object(fields) => self.local_bind(table, fields)?,
                    _ => KeptIds::default(),
                };
                let mut row = value::Shared::from(&row);
                let held = self.doc_read(table, local_id)?;
                let before = match &held {
                    Some(Value::Object(before)) => Some(before),
                    _ => None,
                };
                let bound = self.fields_overlay(table, local_id, &mut row, (kept, before))?;
                let same = held.is_some_and(|held| held.encode() == row.bytes());
                let doc_writes = if same {
                    Vec::new()
                } else {
                    vec![DocWrite::encoded(
                        self.store().def(table)?.as_ref(),
                        local_id,
                        std::borrow::Cow::Borrowed(row.bytes()),
                        now_ms,
                    )?]
                };
                WriteBatch {
                    doc_writes,
                    id_mappings: self.id_revived(table, local_id, now_ms)?,
                    bound,
                    ..WriteBatch::default()
                }
            }
            None => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: local_id.to_owned(),
                }],
                id_mappings: if revive {
                    self.id_revived(table, local_id, now_ms)?
                } else {
                    Vec::new()
                },
                ..WriteBatch::default()
            },
        };
        let restored = if batch.doc_writes.is_empty()
            && batch.deletes.is_empty()
            && batch.id_mappings.is_empty()
        {
            None
        } else {
            Some(self.commit_writes(
                &mut batch,
                &CommitOptions {
                    source: CommitSource::Remote,
                    ..CommitOptions::default()
                },
            )?)
        };
        if accepted {
            self.clear_current_rev(table, local_id)?;
        } else {
            self.rev_delete_current(table, local_id)?;
        }
        self.clear_pending_row(table, local_id)?;
        Ok(restored)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(in super::super) fn archive_row_image(
        &self,
        mutation_id: &str,
        image: Option<&Image>,
        table: &str,
        local_id: &str,
        now_ms: i64,
    ) -> Result<Option<crate::types::RetainedRevision>, StorageError> {
        let Some(image) = image else {
            return Ok(None);
        };
        let def = self.store().def(table)?;
        let snapshot = match image {
            Image::Value {
                value: Value::Object(fields),
                creation_time,
                ..
            } => {
                let mut fields = fields.clone();
                // docs/spec/storage/ids.md, Reached
                self.local_bind(table, &mut fields)?;
                super::super::snapshot::row_snapshot(
                    Some(def.as_ref()),
                    &fields,
                    Some(&Value::Float64(*creation_time)),
                )
            }
            _ => super::super::snapshot::deleted_snapshot(),
        };
        let state = crate::types::RevState {
            key: crate::types::RevKey {
                rev_id: super::super::snapshot::refused_rev_id(mutation_id, table, local_id),
                row: RowKey {
                    table: table.to_owned(),
                    document_id: local_id.to_owned(),
                },
            },
            snapshot,
            lifecycle: crate::types::RevLifecycle::Archived {
                parent: "main".to_owned(),
            },
            updated_time: now_ms,
        };
        self.rev_checkpoint_write(&state, now_ms)?;
        let crate::types::RevKey { rev_id, row } = state.key;
        Ok(Some(crate::types::RetainedRevision {
            table: row.table,
            local_document_id: row.document_id,
            archived_rev_id: rev_id,
        }))
    }
}
