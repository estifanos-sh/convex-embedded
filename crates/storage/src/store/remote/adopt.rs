use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitOptions, CommitResult, CommitSource,
    DeleteIn, DocWrite, FxHashSet, IdMap, IdMappingContent, MapEntry, ProjectionRemoteIdMap,
    RemoteMember, StorageError, Txn, WriteBatch,
};
use crate::push::Image;
use crate::types::{Birth, BoundIds, KeptIds, RecordOrder, RowKey};
use std::borrow::Cow;
use value::Value;

use super::super::fields::Stored;
use super::doc::Lineage;
use super::{Found, Ids, Located, Resolved, Stood, adopt_batch};

/// docs/spec/storage/ids.md, First
pub(super) type Fresh<'a> = (Cow<'a, AuthoritativeRow>, Found);

/// docs/spec/storage/ids.md, First
pub(super) enum Match {
    Found(Found),
    Mapped(ProjectionRemoteIdMap),
}

#[derive(Clone, Copy)]
pub(in super::super) enum Delivered<'a> {
    Page,
    /// docs/spec/sync/pages.yaml, Adopt
    Adopted,
    Settled(&'a FxHashSet<(&'a str, &'a str)>),
}

impl Delivered<'_> {
    /// docs/spec/sync/pages.yaml, Release, Applied
    pub(super) fn birth(self, record: &AuthoritativeRow, local_id: &str, held: Birth) -> Birth {
        match self {
            Self::Settled(born)
                if record.row.is_some() && born.contains(&(&*record.table, local_id)) =>
            {
                match record.logical_clock {
                    Some(_) => Birth::Unreleased,
                    None => Birth::Released,
                }
            }
            Self::Settled(_) | Self::Page | Self::Adopted => held,
        }
    }
}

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
                let bound =
                    self.fields_overlay(table, local_id, &mut row, (kept, Stored::Maybe))?;
                let held = self.doc_read(table, local_id)?;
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
            Some(self.commit(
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
            self.origin_base_forget(table, local_id)?;
        }
        self.clear_pending_row(table, local_id)?;
        self.fields_kept_apply(table, local_id)?;
        Ok(restored)
    }

    /// docs/spec/mutations/revisions.yaml, Archive
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn archive_after_image(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
        now_ms: i64,
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<Option<crate::types::RetainedRevision>, StorageError> {
        if settling.envelope.is_none() {
            return Err(StorageError::Unsatisfiable(
                "rejected push envelope is missing".to_owned(),
            ));
        }
        let roomed = if self.room_rowed(table, local_id)?
            || settling.written(self)?.framed(table, local_id)
        {
            let accepted = self.origin_accepted_row(table, local_id)?;
            Some(self.room_archive(
                settling.written(self)?,
                (table, local_id),
                accepted.as_ref(),
                (settling.images(self)?.get(table, local_id), &settling.left),
            )?)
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

    /// docs/spec/sync/pages.yaml, Adopt
    pub(in super::super) fn remote_doc_page_write(
        &self,
        records: Vec<Cow<'_, AuthoritativeRow>>,
        from: Delivered<'_>,
        ids: &mut Ids,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        self.hosted_numbers_note(records.iter().map(|record| &**record))?;
        self.remote_doc_located(
            &mut records.into_iter().map(|record| {
                let found = self.id_hosted_headed(&record.table, &record.server_document_id)?;
                Ok((record, Match::Found(found)))
            }),
            from,
            None,
            ids,
        )
    }

    fn id_filed(&self, unfiled: Option<IdMap>) -> Result<(), StorageError> {
        unfiled.map_or(Ok(()), |mapping| self.id_write(&mapping))
    }

    /// docs/spec/sync/pages.yaml, Adopt; docs/spec/storage/ids.md, First
    #[expect(
        clippy::too_many_lines,
        reason = "one transaction's steps, in the order the answer's rows take them"
    )]
    pub(super) fn remote_doc_located(
        &self,
        records: &mut dyn Iterator<Item = Result<(Cow<'_, AuthoritativeRow>, Match), StorageError>>,
        from: Delivered<'_>,
        mut located: Option<&mut Located>,
        ids: &mut Ids,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        let mut disclosed = FxHashSet::default();
        let mut delivered = FxHashSet::default();
        for fresh in records {
            let (mut record, matched) = fresh?;
            if record.table == super::super::revision::REVISIONS {
                self.rev_pulled(&mut record)?;
            }
            let unmapped = matches!(&matched, Match::Found(found) if found.mapping.is_none());
            let mapping = match matched {
                Match::Mapped(mapping) => mapping,
                Match::Found(found) => self.projection_map_held(
                    (&record.table, &record.server_document_id),
                    match from {
                        Delivered::Settled(_) => {
                            Lineage::Settled(record.local_document_id.as_deref())
                        }
                        Delivered::Page | Delivered::Adopted => {
                            Lineage::Stated(record.local_document_id.as_deref())
                        }
                    },
                    (record.received_time, None),
                    found,
                )?,
            };
            let lands = (located.is_some() && mapping.hosted && record.row.is_some()).then(|| {
                RemoteMember {
                    table: record.table.clone(),
                    server_document_id: record.server_document_id.clone(),
                }
            });
            let existing = mapping.head;
            let (filed, mut unfiled) = match mapping.filing {
                MapEntry::Owed => (false, None),
                MapEntry::Filed => (true, None),
                MapEntry::Unfiled(mapping) => (true, Some(mapping)),
            };
            let local_id = mapping.local_id;
            let filing = ids.get(&record.table, &record.server_document_id);
            if filing.and_then(Resolved::local) != Some(local_id.as_str()) {
                ids.file(
                    &record.table,
                    &record.server_document_id,
                    Resolved::Local(local_id.clone()),
                );
            }
            let stale_document_ids = mapping.stale_document_ids;
            let kept = self.localize(&mut record, unfiled.as_ref(), ids)?;
            for stale_id in &stale_document_ids {
                self.detach_stale_projection_document(&record, stale_id, &mut reroots)?;
            }
            if record.table == super::super::revision::REVISIONS {
                self.id_filed(unfiled.take())?;
                if self.rev_beneath(&record, &local_id, existing.as_ref())? {
                    continue;
                }
            }
            let order = record.order(existing.as_ref());
            // docs/spec/storage/layout.md, Documents
            let stored = if unmapped && local_id == record.server_document_id {
                Stored::Never
            } else {
                Stored::Maybe
            };
            // docs/spec/sync/pages.yaml, Echo
            if stored == Stored::Maybe && self.row_has_pending_edit(&record.table, &local_id)? {
                self.id_filed(unfiled)?;
                if !matches!(order, RecordOrder::Stale) {
                    let head = self.remote_doc_base_write(
                        &record,
                        &local_id,
                        existing.as_ref(),
                        from,
                        ids,
                    )?;
                    if let (Some(member), Some(located)) = (lands, located.as_deref_mut()) {
                        located.insert(member, Stood::Edited(head));
                    }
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
            if !matches!(order, RecordOrder::Adopt) || record.row.is_none() {
                self.id_filed(unfiled.take())?;
            }
            match order {
                RecordOrder::Stale => {}
                RecordOrder::Known => {
                    if let Some(existing) = &existing {
                        let mut head = Self::projection_head(
                            &record,
                            &local_id,
                            Some(existing),
                            existing.current_rev_id.clone(),
                        );
                        head.birth = from.birth(&record, &local_id, head.birth);
                        head.updated_time = existing.updated_time;
                        if head != *existing {
                            self.remote_doc_write(&head)?;
                        }
                    }
                    self.origin_base_forget(&record.table, &local_id)?;
                }
                RecordOrder::Adopt => {
                    let table = self.store().def(&record.table)?;
                    let deleted = record.row.is_none();
                    let previous = if deleted { None } else { existing.as_ref() };
                    let mut head =
                        Self::projection_head(&record, &local_id, previous, "main".to_owned());
                    // docs/spec/sync/push.yaml, Answered
                    head.held &= !matches!(from, Delivered::Settled(_))
                        || existing
                            .as_ref()
                            .is_some_and(|head| head.held && head.server_base.is_some());
                    // docs/spec/sync/pages.yaml, Release
                    head.birth = from.birth(&record, &local_id, head.birth);
                    let mut row = record.row.clone();
                    let bound = match row.as_mut() {
                        Some(row) => {
                            self.fields_overlay(&record.table, &local_id, row, (kept, stored))?
                        }
                        None => BoundIds::default(),
                    };
                    if let Some(mapping) = &unfiled {
                        self.id_landed(mapping, &head)?;
                    }
                    let mut batch =
                        adopt_batch(&table, &record, row, &local_id, &stale_document_ids, filed)?;
                    batch.bound = bound;
                    for write in &mut batch.doc_writes {
                        write.insert = stored == Stored::Never;
                    }
                    committed.push(self.commit(
                        &mut batch,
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
                    if unfiled.is_none() {
                        self.remote_doc_write(&head)?;
                    }
                    // docs/spec/sync/peers.yaml, Overlaid
                    if existing.is_some() {
                        self.origin_base_forget(&record.table, &local_id)?;
                    }
                    if let (Some(member), Some(located)) = (lands, located.as_deref_mut()) {
                        located.insert(member, Stood::Landed(head));
                    }
                    continue;
                }
            }
            if let Some(commit) =
                self.delete_stale_projection_rows(&record.table, &stale_document_ids)?
            {
                committed.push(commit);
            }
        }
        committed.extend(self.refs_filed()?);
        Ok(AuthoritativeApplyResult {
            committed,
            reroots,
            disclosed,
            deleted: delivered,
            kept: Vec::new(),
            unprinted: Vec::new(),
            released: Vec::new(),
            framed: Vec::new(),
        })
    }
}
