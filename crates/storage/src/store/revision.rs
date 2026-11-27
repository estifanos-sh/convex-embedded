use super::{
    AuthoritativeRow, CommitOptions, CommitResult, CommitSource, DocWrite, FxHashMap, FxHashSet,
    RevKey, RevState, RowKey, StorageError, Txn, WriteBatch,
};
use crate::data::Fields;
use crate::push::{Image, Push};
use crate::types::{Bound, ColValue};

/// The component's revisions table as the device store holds it; `revisions(table)` reads it.
pub(super) const REVISIONS: &str = "__e_revisions";

/// The sequence a revision's settled write waits under: below every commit, so no push holds it.
const SETTLED: i64 = 0;

/// A write a revision is archived from: its mutation, when it ran, its collaborative after-images
/// as its rows showed them, read before its answer resolved them (`left`), and, for a write the
/// deployment refused, why (`refused`).
pub(super) struct Archive<'a> {
    pub(super) mutation_id: &'a str,
    pub(super) time: f64,
    pub(super) left: &'a [((String, String, String), value::Value)],
    pub(super) refused: Option<Refused<'a>>,
}

impl<'a> Archive<'a> {
    pub(super) fn of(push: &'a Push, left: &'a [((String, String, String), value::Value)]) -> Self {
        Self {
            mutation_id: &push.mutation_id,
            time: push.mutation_time,
            left,
            refused: None,
        }
    }
}

/// The after-images of a push by the row each names.
pub(super) struct Images<'a>(FxHashMap<(&'a str, &'a str), &'a Image>);

impl<'a> Images<'a> {
    pub(super) fn new(images: &'a [Image]) -> Self {
        let mut index = FxHashMap::default();
        for image in images {
            let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
            index
                .entry((table.as_str(), row_id.as_str()))
                .or_insert(image);
        }
        Self(index)
    }

    pub(super) fn get(&self, table: &str, row: &str) -> Option<&'a Image> {
        self.0.get(&(table, row)).copied()
    }
}

/// The queued push a settlement settles, decoded once, its after-images indexed by row.
pub(super) struct Settling<'a> {
    pub(super) push: Option<&'a Push>,
    pub(super) images: Images<'a>,
    pub(super) left: Vec<((String, String, String), value::Value)>,
}

impl<'a> Settling<'a> {
    pub(super) fn new(
        push: Option<&'a Push>,
        left: Vec<((String, String, String), value::Value)>,
    ) -> Self {
        Self {
            push,
            images: Images::new(push.map_or(&[], |push| push.after_images.as_slice())),
            left,
        }
    }
}

/// Why the deployment refused a write, as its revision names it: the closed code the receipt
/// keeps, and the data the receipt keeps beside it, or for an inadmissible write the refusal.
#[derive(Clone, Copy)]
pub(super) struct Refused<'a> {
    rejection: crate::types::Rejection,
    data: Option<&'a value::Value>,
}

impl<'a> Refused<'a> {
    pub(super) const fn of(
        rejection: crate::types::Rejection,
        data: Option<&'a value::Value>,
    ) -> Self {
        Self { rejection, data }
    }

    fn write(self, row: &mut Fields) {
        row.insert(
            "code".to_owned(),
            value::Value::String(self.rejection.code().to_owned()),
        );
        let data = match self.rejection {
            crate::types::Rejection::Inadmissible(refusal) => Some(value::Value::Object(
                value::Object::from([("refusal", value::Value::String(refusal.code().to_owned()))]),
            )),
            _ => self.data.cloned(),
        };
        if let Some(data) = data {
            row.insert("data".to_owned(), data);
        }
    }
}

impl Txn<'_> {
    /// Lists every revision a push that did not merge retained (refused, or applied as a Head or
    /// `none`) in the component's revisions table, in the settlement's own transaction: the row's
    /// after-image from the push and the field store's record `counter`, under its archive id. A
    /// store without that table (one no runtime set up) keeps the archive alone.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_list_retained(
        &self,
        settling: &Settling<'_>,
        refused: Option<Refused<'_>>,
        retained: &[crate::types::RetainedRevision],
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        if retained.is_empty() {
            return Ok(None);
        }
        let push = settling.push.ok_or_else(|| {
            StorageError::Invariant("rejected push envelope is missing".to_owned())
        })?;
        let archive = Archive {
            refused,
            ..Archive::of(push, &settling.left)
        };
        self.rev_list_indexed(&archive, &settling.images, retained, now_ms)
    }

    /// Lists the revisions `archive`'s write retained, as `rev_list_retained` does.
    pub(super) fn rev_list_archived(
        &self,
        archive: &Archive<'_>,
        images: &Images<'_>,
        retained: &[crate::types::RetainedRevision],
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        if retained.is_empty() {
            return Ok(None);
        }
        self.rev_list_indexed(archive, images, retained, now_ms)
    }

    fn rev_list_indexed(
        &self,
        archive: &Archive<'_>,
        images: &Images<'_>,
        retained: &[crate::types::RetainedRevision],
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let Ok(def) = self.store().def(REVISIONS) else {
            return Ok(None);
        };
        let mut doc_writes = Vec::with_capacity(retained.len());
        for revision in retained {
            let rev_id = revision.archived_rev_id.as_str();
            let row = self.rev_listing(archive, images, revision, rev_id, "rejected")?;
            let id = self.rev_local_id(rev_id)?;
            doc_writes.push(DocWrite::encoded(
                &def,
                &id,
                &value::Value::Object(row).encode(),
                now_ms,
            )?);
        }
        self.commit(
            WriteBatch {
                doc_writes,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// docs/spec/fields/log.yaml, Deep
    pub(super) fn rev_refused_value(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        if self.store().def(REVISIONS).is_err() {
            return Ok(None);
        }
        let rev_id = super::snapshot::refused_rev_id(mutation_id, table, local_id);
        let id = self.rev_local_id(&rev_id)?;
        self.doc_before(REVISIONS, &id)?
            .and_then(|row| match row.get("value") {
                Some(value::Value::Bytes(bytes)) => {
                    Some(value::Value::decode(bytes).map_err(crate::data::refused))
                }
                _ => None,
            })
            .transpose()
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub(super) fn rev_refused_held(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self
            .read_rev(&RevKey {
                rev_id: super::snapshot::refused_rev_id(mutation_id, table, local_id),
                row: RowKey {
                    table: table.to_owned(),
                    document_id: local_id.to_owned(),
                },
            })?
            .is_some())
    }

    /// docs/spec/fields/log.yaml, Deep
    pub(super) fn rev_refused_remove(
        &self,
        mutation_id: &str,
        table: &str,
        local_id: &str,
    ) -> Result<Option<CommitResult>, StorageError> {
        let rev_id = super::snapshot::refused_rev_id(mutation_id, table, local_id);
        let identity = self.identity_key.read();
        let key = RevKey {
            rev_id: rev_id.clone(),
            row: RowKey {
                table: table.to_owned(),
                document_id: local_id.to_owned(),
            },
        };
        self.driver
            .keys(&mut |keys| keys.rev_delete(&identity, &key))?;
        if self.store().def(REVISIONS).is_err() {
            return Ok(None);
        }
        let id = self.rev_local_id(&rev_id)?;
        if self.doc_before(REVISIONS, &id)?.is_none() {
            return Ok(None);
        }
        self.commit(
            WriteBatch {
                deletes: vec![crate::types::DeleteIn {
                    table: REVISIONS.to_owned(),
                    id,
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// docs/spec/mutations/revisions.yaml, Denial: each refused write's revision of the row an
    /// insert's settlement filed under `hosted`, the settling write's and each its fields refuse.
    pub(super) fn rev_refile(
        &self,
        mutation_id: &str,
        table: &str,
        minted: &str,
        hosted: &str,
        reroots: &mut [crate::types::RetainedRevision],
    ) -> Result<Vec<CommitResult>, StorageError> {
        let mut writes = self.fields_refusers(table, hosted)?;
        writes.push(mutation_id.to_owned());
        writes.sort_unstable();
        writes.dedup();
        let mut committed = Vec::new();
        for write in &writes {
            let from = super::snapshot::refused_rev_id(write, table, minted);
            let row = RowKey {
                table: table.to_owned(),
                document_id: hosted.to_owned(),
            };
            let Some(state) = self.read_rev(&RevKey {
                rev_id: from.clone(),
                row: row.clone(),
            })?
            else {
                continue;
            };
            let to = super::snapshot::refused_rev_id(write, table, hosted);
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.rev_delete(&identity, &state.key))?;
            drop(identity);
            let updated = state.updated_time;
            self.rev_checkpoint_write(
                &RevState {
                    key: RevKey {
                        rev_id: to.clone(),
                        row,
                    },
                    ..state
                },
                updated,
            )?;
            for reroot in reroots
                .iter_mut()
                .filter(|reroot| reroot.archived_rev_id == from)
            {
                reroot.archived_rev_id.clone_from(&to);
                hosted.clone_into(&mut reroot.local_document_id);
            }
            committed.extend(self.rev_relisted(&from, &to, hosted)?);
        }
        Ok(committed)
    }

    fn rev_relisted(
        &self,
        from: &str,
        to: &str,
        hosted: &str,
    ) -> Result<Option<CommitResult>, StorageError> {
        let Ok(def) = self.store().def(REVISIONS) else {
            return Ok(None);
        };
        let held = self.rev_local_id(from)?;
        let Some(listed) = self.doc_before(REVISIONS, &held)? else {
            return Ok(None);
        };
        let mut row = Fields::clone(&listed);
        row.insert("revId".to_owned(), value::Value::String(to.to_owned()));
        row.insert("rowId".to_owned(), value::Value::String(hosted.to_owned()));
        let id = self.rev_local_id(to)?;
        let now = self.store().clock.lock().reading.now_ms();
        self.commit(
            WriteBatch {
                doc_writes: vec![DocWrite::encoded(
                    &def,
                    &id,
                    &value::Value::Object(row).encode(),
                    now,
                )?],
                deletes: vec![crate::types::DeleteIn {
                    table: REVISIONS.to_owned(),
                    id: held,
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// The id this replica holds a revision under: its own copy's, whichever way that arrived
    /// first, else the one derived from the revision's id, so one revision is one row here.
    fn rev_local_id(&self, rev_id: &str) -> Result<String, StorageError> {
        let runtime = self.store().runtime(REVISIONS)?;
        let scan = super::documents::doc_scan(
            &runtime,
            Some("by_revid"),
            &[Bound::Eq {
                value: ColValue::Text(rev_id.to_owned()),
            }],
            false,
        )?;
        let hits =
            super::documents::doc_scan_run(self, &runtime, scan, 1, 0, &mut |_, _, _| Ok(true))?;
        Ok(hits.hits.first().map_or_else(
            || {
                let hash = value::Domain::REVISION_ROW.hash(rev_id.as_bytes());
                let mut bits = [0; 16];
                bits.copy_from_slice(&hash[..16]);
                value::Minted {
                    table: REVISIONS,
                    bits,
                }
                .text()
            },
            |hit| hits.id(hit).to_owned(),
        ))
    }

    /// A revision a page disclosed, as this replica holds it: under the id its own copy of the
    /// revision has, naming its row by the id this replica gives that row.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_pulled(
        &self,
        record: &mut std::borrow::Cow<'_, AuthoritativeRow>,
    ) -> Result<(), StorageError> {
        let Some(row) = &record.row else {
            return Ok(());
        };
        let text = |name: &str| {
            let field = value::Entries::new(row.bytes())
                .map_err(crate::data::refused)?
                .find(|(held, _)| *held == name)
                .map(|(_, field)| value::Value::decode(field));
            match field {
                Some(Ok(value::Value::String(text))) => Ok(text),
                _ => Err(super::json_decode(name)),
            }
        };
        let rev_id = text("revId")?;
        let table = text("table")?;
        let hosted = text("rowId")?;
        let row_id = self.local_id_for_server(&table, &hosted)?.unwrap_or(hosted);
        let id = self.rev_local_id(&rev_id)?;
        let named = value::Value::String(row_id).encode();
        let bytes = row
            .patched(&mut [("rowId", Some(&named))])
            .map_err(crate::data::refused)?;
        let owned = record.to_mut();
        owned.row = Some(value::Shared::new(bytes.into_boxed_slice()));
        owned.local_document_id = Some(id);
        Ok(())
    }

    /// Drops each revision this device wrote for a create or retain checkpoint of the settling push
    /// that the deployment's run made no revision for, or another: the run wins, as it does on a
    /// row the device inserted and the run did not make, and the deployment's own copy reaches the
    /// device through the pages that list it.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_unmade(
        &self,
        settlement: &crate::types::RemoteSettlementWrite,
        made: &[crate::types::RemoteRevisionMapping],
        settling: &Settling<'_>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let Some(push) = settling.push else {
            return Ok(Vec::new());
        };
        let made: FxHashMap<usize, &str> = made
            .iter()
            .map(|made| (made.ordinal, made.rev_id.as_str()))
            .collect();
        let mut committed = Vec::new();
        for (ordinal, checkpoint) in push.revision_checkpoints.iter().enumerate() {
            let Some(rev_id) = checkpoint.rev_id.as_deref() else {
                continue;
            };
            if made.get(&ordinal) == Some(&rev_id) {
                continue;
            }
            let target = crate::types::RemoteRowTarget {
                table: REVISIONS.to_owned(),
                local_document_id: self.rev_local_id(rev_id)?,
                retain: false,
            };
            let (_, removed) = self.remote_settle_rejected_dirty(
                &settlement.mutation_id,
                &target,
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            committed.extend(removed);
        }
        Ok(committed)
    }

    /// Settles this device's own writes of revisions that the push at `commit_seq` carried. A
    /// pulled copy waits beneath such a write while the push is queued. Once it settles, a refused
    /// push leaves the deployment's last copy; an applied one is released as any row its write
    /// wrote is (docs/spec/sync/pages.yaml, Applied), so a page read before the commit never takes
    /// it back.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn rev_settle(
        &self,
        commit_seq: i64,
        push: Option<&crate::push::Push>,
        outcome: &crate::types::RemoteSettlementOutcome,
        now_ms: i64,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let mut rows = Vec::new();
        for image in push.map_or(&[][..], |push| &push.after_images) {
            let (crate::push::Image::Value { table, row_id, .. }
            | crate::push::Image::Deleted { table, row_id }) = image;
            if table != REVISIONS {
                continue;
            }
            if let Some(head) = self.read_dirty_head(REVISIONS, row_id)?
                && head.updated_commit_seq == commit_seq
            {
                rows.push(head.row);
            }
        }
        let mut committed = Vec::new();
        for row in &rows {
            let head = self.remote_doc_read(REVISIONS, &row.document_id)?;
            if let crate::types::RemoteSettlementOutcome::Applied { committed_at, .. } = outcome {
                let fresh = head.as_ref().zip(*committed_at);
                match committed_at {
                    Some(at) if fresh.is_none_or(|(head, at)| head.logical_clock < at) => {
                        if !self.remote_settle_unanswered(
                            REVISIONS,
                            &row.document_id,
                            commit_seq,
                            *at,
                        )? {
                            self.rev_await(row, *at, now_ms)?;
                        }
                        continue;
                    }
                    Some(_) => {}
                    None => {
                        self.clear_pending_row(REVISIONS, &row.document_id)?;
                        continue;
                    }
                }
            }
            self.clear_pending_row(REVISIONS, &row.document_id)?;
            let Some(head) = head.filter(|head| head.server_base.is_some()) else {
                continue;
            };
            let row_value = self
                .origin_accepted_row(REVISIONS, &row.document_id)?
                .map(|row| value::Shared::from(&row));
            let mut record = AuthoritativeRow {
                table: REVISIONS.to_owned(),
                local_document_id: Some(row.document_id.clone()),
                server_document_id: head.server_document_id.clone(),
                plain_hash: head.server_base.clone().unwrap_or_default(),
                row: row_value,
                logical_clock: Some(head.logical_clock),
                received_time: now_ms,
            };
            let table = self.store().def(REVISIONS)?;
            let taken = record.row.take();
            committed.push(self.commit(
                super::remote::adopt_batch(
                    &table,
                    &record,
                    taken,
                    &row.document_id,
                    &FxHashSet::default(),
                )?,
                &CommitOptions {
                    source: CommitSource::Remote,
                    ..CommitOptions::default()
                },
            )?);
        }
        Ok(committed)
    }

    /// Keeps a settled write of a revision the device holds no hosted id for pending until it is
    /// released: its head moves off every queued sequence, to `SETTLED`, filed by `committed_at`.
    fn rev_await(&self, row: &RowKey, committed_at: i64, now_ms: i64) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let Some(held) = keys.dirty_read(&identity, row)? else {
                return Ok(());
            };
            keys.dirty_write(
                &identity,
                row,
                held.op,
                SETTLED,
                now_ms,
                Some(committed_at),
                None,
            )
        })
    }

    /// Lands a pulled copy of a revision beneath this device's own write of it, and answers
    /// whether that write still stands: until the push carrying it settles, and once it settled
    /// applied, until a page read at or after its commit lands or it is released.
    pub(super) fn rev_beneath(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&super::RowHead>,
    ) -> Result<bool, StorageError> {
        let Some(dirty) = self.read_dirty_head(REVISIONS, local_id)? else {
            return Ok(false);
        };
        if dirty
            .committed_at
            .zip(record.logical_clock)
            .is_some_and(|(committed, at)| at >= committed)
        {
            self.clear_pending_row(REVISIONS, local_id)?;
            return Ok(false);
        }
        if !matches!(record.order(existing), crate::types::RecordOrder::Stale) {
            let current_rev_id =
                existing.map_or_else(|| "main".to_owned(), |head| head.current_rev_id.clone());
            self.write_projection_head(record, local_id, existing, current_rev_id)?;
        }
        Ok(true)
    }

    /// Releases at most `limit` of the revisions [`Self::rev_await`] keeps for a deployment time
    /// at or before `through`: one a page has since given a hosted id is released as a settled row
    /// is, and one still without leaves the device, as no held query returned it
    /// (docs/spec/mutations/revisions.yaml, Replicas).
    pub(super) fn rev_release(
        &self,
        through: i64,
        limit: usize,
        projection: &mut crate::types::AuthoritativeApplyResult,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let rows = self
            .driver
            .keys(&mut |keys| keys.dirty_committed_through(&identity, through, limit))?;
        let now_ms = self.store().clock.lock().reading.now_ms();
        for row in &rows {
            self.clear_pending_row(&row.table, &row.document_id)?;
            match self.remote_doc_read(&row.table, &row.document_id)? {
                Some(head) => self.remote_settled_member(
                    &crate::types::RemoteMember {
                        table: row.table.clone(),
                        server_document_id: head.server_document_id,
                    },
                    projection,
                )?,
                None => projection.committed.push(self.adopt_accepted_row(
                    &row.table,
                    &row.document_id,
                    None,
                    now_ms,
                )?),
            }
        }
        self.driver
            .keys(&mut |keys| keys.dirty_committed_any(&identity))
    }

    #[inline(never)]
    fn rev_listing(
        &self,
        archive: &Archive<'_>,
        images: &Images<'_>,
        revision: &crate::types::RetainedRevision,
        rev_id: &str,
        origin: &str,
    ) -> Result<Fields, StorageError> {
        let mutation_id = archive.mutation_id;
        let (table, local_id) = (revision.table.as_str(), revision.local_document_id.as_str());
        let text = |text: &str| value::Value::String(text.to_owned());
        let mut row = Fields::new();
        row.insert("revId".to_owned(), text(rev_id));
        row.insert("mutationId".to_owned(), text(mutation_id));
        row.insert("table".to_owned(), text(table));
        row.insert("rowId".to_owned(), text(local_id));
        row.insert("origin".to_owned(), text(origin));
        row.insert("status".to_owned(), text("retained"));
        // The deployment dates its copy by when the device ran the write; so does this one.
        row.insert("createdAt".to_owned(), value::Value::Float64(archive.time));
        if let Some(refused) = archive.refused {
            refused.write(&mut row);
        }
        let image = images.get(table, local_id);
        row.insert(
            "deleted".to_owned(),
            value::Value::Boolean(matches!(image, Some(Image::Deleted { .. }))),
        );
        if let Some(Image::Value {
            value,
            collaborative,
            ..
        }) = image
        {
            // The push names the collaborative fields its write wrote, whose values its rows
            // rendered (docs/spec/mutations/revisions.yaml, Named); every other field the row
            // holds is as the device holds it now.
            let mut value = value.clone();
            if let value::Value::Object(fields) = &mut value {
                for field in collaborative {
                    let left = archive.left.iter().find(|((held, row, named), _)| {
                        held == table && row == local_id && named == field
                    });
                    if let Some((_, image)) = left {
                        fields.insert(field.clone(), image.clone());
                    }
                }
                let held = self.doc_before(table, local_id)?;
                let def = self.store().def(table)?;
                for field in &def.merge_fields {
                    if !fields.contains_key(&field.field)
                        && let Some(value) =
                            held.as_ref().and_then(|doc| doc.get(field.field.as_str()))
                    {
                        fields.insert(field.field.clone(), value.clone());
                    }
                }
            }
            row.insert("value".to_owned(), value::Value::Bytes(value.encode()));
        }
        Ok(row)
    }

    pub(super) fn rev_checkpoint_write(
        &self,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.rev_write(&identity, state, now_ms)?;
            Ok(())
        })
    }

    /// Archives the row's current version: under the refused `write`'s own id when one is named,
    /// else under its content.
    pub(super) fn archive_current_rev(
        &self,
        table: &str,
        local_id: &str,
        write: Option<&str>,
        now_ms: i64,
    ) -> Result<Option<String>, StorageError> {
        let current_key = RevKey {
            rev_id: "main".to_owned(),
            row: RowKey {
                table: table.to_owned(),
                document_id: local_id.to_owned(),
            },
        };
        let Some(current) = self.read_rev(&current_key)? else {
            return Ok(None);
        };
        let archive_id = write.map_or_else(
            || super::snapshot::archive_rev_id(&current.snapshot),
            |write| super::snapshot::refused_rev_id(write, table, local_id),
        );
        if let Some(write) = write {
            self.fields_disown(write, table, local_id)?;
        }
        self.rev_checkpoint_write(
            &RevState {
                key: RevKey {
                    rev_id: archive_id.clone(),
                    row: current.key.row,
                },
                snapshot: current.snapshot,
                lifecycle: crate::types::RevLifecycle::Archived {
                    parent: current.key.rev_id,
                },
                updated_time: now_ms,
            },
            now_ms,
        )?;
        Ok(Some(archive_id))
    }

    pub(super) fn detach_stale_projection_document(
        &self,
        record: &AuthoritativeRow,
        stale_id: &str,
        reroots: &mut Vec<crate::types::RetainedRevision>,
    ) -> Result<(), StorageError> {
        if self.row_has_pending_edit(&record.table, stale_id)? {
            self.materialize_dirty_head_for_row(&record.table, stale_id)?;
            if let Some(archived_rev_id) =
                self.archive_current_rev(&record.table, stale_id, None, record.received_time)?
            {
                reroots.push(crate::types::RetainedRevision {
                    table: record.table.clone(),
                    local_document_id: stale_id.to_owned(),
                    archived_rev_id,
                });
            }
        }
        self.rev_delete_current(&record.table, stale_id)?;
        self.fields_kept_clear(&record.table, stale_id)?;
        self.origin_base_forget(&record.table, stale_id)
    }

    pub(super) fn delete_stale_projection_rows(
        &self,
        table: &str,
        stale_document_ids: &FxHashSet<String>,
    ) -> Result<Option<CommitResult>, StorageError> {
        if stale_document_ids.is_empty() {
            return Ok(None);
        }
        let mut deletes = Vec::new();
        for stale_id in stale_document_ids {
            if self.row_has_pending_edit(table, stale_id)? {
                continue;
            }
            if self.doc_has(table, stale_id)? {
                deletes.push(crate::types::DeleteIn {
                    id: stale_id.clone(),
                    table: table.to_owned(),
                });
            }
        }
        if deletes.is_empty() {
            return Ok(None);
        }
        deletes.sort_by(|a, b| a.id.cmp(&b.id));
        let commit = self.commit(
            WriteBatch {
                deletes,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        Ok(Some(commit))
    }

    pub(super) fn row_has_pending_edit(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let row = RowKey {
            table: table.to_owned(),
            document_id: document_id.to_owned(),
        };
        self.driver
            .keys(&mut |keys| keys.dirty_has(&identity, &row))
    }

    pub(super) fn rev_delete_current(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.clear_current_rev(table, document_id)?;
        self.clear_pending_row(table, document_id)?;
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_delete(&identity, table, document_id))?;
        Ok(())
    }

    pub(super) fn clear_current_rev(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let key = RevKey {
            rev_id: "main".to_owned(),
            row: RowKey {
                table: table.to_owned(),
                document_id: document_id.to_owned(),
            },
        };
        self.driver.keys(&mut |keys| {
            keys.rev_delete(&identity, &key)?;
            Ok(())
        })
    }

    pub(super) fn read_rev(&self, key: &RevKey) -> Result<Option<RevState>, StorageError> {
        let identity = self.identity_key.read();
        let stored = self
            .driver
            .keys(&mut |keys| keys.rev_read(&identity, key))?;
        if let Some(state) = stored {
            return Ok(Some(state));
        }
        if key.rev_id != "main" {
            return Ok(None);
        }
        let Some(projection) = self.remote_doc_read(&key.row.table, &key.row.document_id)? else {
            return Ok(None);
        };
        if projection.current_rev_id != key.rev_id {
            return Ok(None);
        }
        let row = self.materialized_doc_row(&key.row)?;
        let table = self.store().def(&key.row.table)?;
        Ok(Some(super::snapshot::projection_to_state(
            &key.row,
            Some(table.as_ref()),
            row.as_ref(),
            projection.updated_time,
        )?))
    }
}
