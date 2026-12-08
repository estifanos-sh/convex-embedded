//! Adopting an accepted row and archiving its image.

use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitOptions, CommitResult, CommitSource,
    DeleteIn, DocWrite, FxHashSet, IdMapping, IdMappingContent, StorageError, Txn, WriteBatch,
};
use crate::push::Image;
use crate::types::{RecordOrder, RowKey};
use std::borrow::Cow;
use value::Value;

use super::adopt_batch;

/// Where the rows a write of the remote documents lands came from.
#[derive(Clone, Copy)]
pub(in super::super) enum Delivered {
    /// A page, each row failing `remote_projection_held`.
    Page,
    /// Rows a page holds under a mapping the store lost (docs/spec/sync/pages.yaml, Adopt).
    Adopted,
    /// A record's settlement, its rows as its device holds them.
    Settled,
}

impl Txn<'_> {
    /// The mapping of a row the device deleted that the deployment still holds, live again under
    /// the hosted id its deletion kept: a write of this device the deployment did not apply (a
    /// Head, a refusal) leaves the row as the deployment holds it, its id included, so a page
    /// that discloses the row resolves it (merge model A: the head run decides).
    pub(super) fn id_revived(
        &self,
        table: &str,
        local_id: &str,
        now_ms: i64,
    ) -> Result<Vec<IdMapping>, StorageError> {
        Ok(match self.id_read(table, local_id)? {
            Some(IdMapping {
                mapping:
                    IdMappingContent::Deleted {
                        convex_id: Some(convex_id),
                    },
                created_time,
                ..
            }) => vec![IdMapping {
                table: table.to_owned(),
                local_id: local_id.to_owned(),
                mapping: IdMappingContent::Mapped { convex_id },
                created_time,
                updated_time: now_ms,
            }],
            _ => Vec::new(),
        })
    }

    /// Writes the row as the deployment last answered it over whatever the device wrote: its
    /// accepted value, or its deletion when the deployment holds none. A row the documents
    /// already hold as accepted, its mapping live, commits nothing.
    pub(in super::super) fn adopt_accepted_row(
        &self,
        table: &str,
        local_id: &str,
        accepted_row: Option<Value>,
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let accepted = accepted_row.is_some();
        let batch = match accepted_row {
            Some(row) => {
                let mut row = value::Shared::from(&row);
                self.fields_overlay(table, local_id, &mut row)?;
                let held = self.doc_read(table, local_id)?;
                let same = held.is_some_and(|held| held.encode() == row.bytes());
                let doc_writes = if same {
                    Vec::new()
                } else {
                    vec![DocWrite::encoded(
                        self.store().def(table)?.as_ref(),
                        local_id,
                        row.bytes(),
                        now_ms,
                    )?]
                };
                WriteBatch {
                    doc_writes,
                    id_mappings: self.id_revived(table, local_id, now_ms)?,
                    ..WriteBatch::default()
                }
            }
            None => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: local_id.to_owned(),
                }],
                ..WriteBatch::default()
            },
        };
        let restored = if batch.doc_writes.is_empty()
            && batch.deletes.is_empty()
            && batch.id_mappings.is_empty()
        {
            None
        } else {
            Some(self.commit(
                batch,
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
            self.origin_base_forget(table, local_id)?;
        }
        self.clear_pending_row(table, local_id)?;
        self.fields_kept_apply(table, local_id)?;
        Ok(restored)
    }

    /// Archive the row as the rejected push `mutation_id` left it, read from its queued
    /// after-image, without touching the row's current rev; a row a room's render stands on, its
    /// landed copy under what the push's run wrote (docs/spec/mutations/revisions.yaml, Archive).
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn archive_after_image(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
        now_ms: i64,
        settling: &super::super::revision::Settling<'_>,
    ) -> Result<Option<crate::types::RetainedRevision>, StorageError> {
        if settling.envelope.is_none() {
            return Err(StorageError::Unsatisfiable(
                "rejected push envelope is missing".to_owned(),
            ));
        }
        let roomed = if self.room_rowed(table, local_id)? {
            let accepted = self.origin_accepted_row(table, local_id)?;
            Some(self.room_archive(mutation_id, (table, local_id), accepted.as_ref())?)
        } else {
            None
        };
        let image = match &roomed {
            Some(image) => Some(image),
            None => settling.images(self)?.get(table, local_id),
        };
        self.archive_row_image(mutation_id, image, table, local_id, now_ms)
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
            } => super::super::snapshot::row_snapshot(
                Some(def.as_ref()),
                fields,
                Some(&Value::Float64(*creation_time)),
            ),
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

    /// Writes each of `records`: a record the caller hands over is moved into the store's write,
    /// and one it lends is copied once, where the store must own the row. A page's records each
    /// failed `remote_projection_held`, so a known one is adopted without asking again.
    #[expect(
        clippy::too_many_lines,
        reason = "one transaction's steps, in the order the answer's rows take them"
    )]
    pub(in super::super) fn remote_doc_page_write(
        &self,
        records: Vec<Cow<'_, AuthoritativeRow>>,
        from: Delivered,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        let mut disclosed = FxHashSet::default();
        let mut delivered = FxHashSet::default();
        self.hosted_numbers_note(&records)?;
        for mut record in records {
            if record.table == super::super::revision::REVISIONS {
                self.rev_pulled(&mut record)?;
            }
            let mapping = self.projection_map_remote_id(
                &record.table,
                &record.server_document_id,
                record.local_document_id.as_deref(),
                record.received_time,
                None,
            )?;
            let local_id = mapping.local_id;
            let stale_document_ids = mapping.stale_document_ids;
            self.localize(&mut record)?;
            for stale_id in &stale_document_ids {
                self.detach_stale_projection_document(&record, stale_id, &mut reroots)?;
            }
            let existing = self.remote_doc_read(&record.table, &local_id)?;
            if record.table == super::super::revision::REVISIONS
                && self.rev_beneath(&record, &local_id, existing.as_ref())?
            {
                continue;
            }
            let order = record.order(existing.as_ref());
            // A pending local write stands over the row until its own settlement replaces it,
            // as a Convex optimistic update does: the deployment's row becomes its base.
            if self.row_has_pending_edit(&record.table, &local_id)? {
                if !matches!(order, RecordOrder::Stale) {
                    self.remote_doc_base_write(&record, &local_id)?;
                }
                if let Some(commit) =
                    self.delete_stale_projection_rows(&record.table, &stale_document_ids)?
                {
                    committed.push(commit);
                }
                continue;
            }
            let order = if matches!(order, RecordOrder::Known)
                && record.row.is_some()
                && (matches!(from, Delivered::Page) || !self.doc_has(&record.table, &local_id)?)
            {
                RecordOrder::Adopt
            } else {
                order
            };
            match order {
                RecordOrder::Stale => {}
                RecordOrder::Known => {
                    // The row is as the store holds it: its head moves only where the record
                    // moves it, and it keeps the time it was last received.
                    if let Some(existing) = &existing {
                        let mut head = Self::projection_head(
                            &record,
                            &local_id,
                            Some(existing),
                            existing.current_rev_id.clone(),
                        );
                        head.updated_time = existing.updated_time;
                        if head != *existing {
                            self.remote_doc_write(&head)?;
                        }
                    }
                    self.origin_base_forget(&record.table, &local_id)?;
                    self.clear_current_rev(&record.table, &local_id)?;
                }
                RecordOrder::Adopt => {
                    let table = self.store().def(&record.table)?;
                    // The head is made before the row moves into the commit, and written after
                    // it as before: all of it is one store transaction, the page's, so their
                    // order inside it changes nothing durable. No pending write stands on the
                    // row, so the documents hold what the deployment accepted.
                    let deleted = record.row.is_none();
                    let previous = if deleted { None } else { existing.as_ref() };
                    let mut head =
                        Self::projection_head(&record, &local_id, previous, "main".to_owned());
                    // docs/spec/sync/push.yaml, Answered: a settled row the deployment never
                    // answered a page with holds the creation time its device gave it, so the
                    // first page naming it is adopted.
                    head.held &= !matches!(from, Delivered::Settled)
                        || existing
                            .as_ref()
                            .is_some_and(|head| head.held && head.server_base.is_some());
                    let mut row = record.to_mut().row.take();
                    let overlaid = self.session_landed(&record.table, &local_id, &mut row)?;
                    if let Some(row) = row.as_mut().filter(|_| !overlaid) {
                        self.fields_overlay(&record.table, &local_id, row)?;
                    }
                    let mut batch =
                        adopt_batch(&table, &record, row, &local_id, &stale_document_ids)?;
                    if overlaid {
                        batch.doc_writes.clear();
                    }
                    committed.push(self.commit(
                        batch,
                        &CommitOptions {
                            source: CommitSource::Remote,
                            ..CommitOptions::default()
                        },
                    )?);
                    if deleted {
                        self.rev_delete_current(&record.table, &local_id)?;
                        delivered.insert(RowKey {
                            table: record.table.clone(),
                            document_id: local_id.clone(),
                        });
                    } else if existing.is_none() {
                        disclosed.insert(RowKey {
                            table: record.table.clone(),
                            document_id: local_id.clone(),
                        });
                    }
                    self.remote_doc_write(&head)?;
                    self.origin_base_forget(&record.table, &local_id)?;
                    self.clear_current_rev(&record.table, &local_id)?;
                    continue;
                }
            }
            if let Some(commit) =
                self.delete_stale_projection_rows(&record.table, &stale_document_ids)?
            {
                committed.push(commit);
            }
        }
        Ok(AuthoritativeApplyResult {
            committed,
            reroots,
            disclosed,
            deleted: delivered,
            kept: Vec::new(),
        })
    }
}
