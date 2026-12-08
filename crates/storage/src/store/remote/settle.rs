//! A push's settlement: commit, apply, archive and reject.

use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitResult, FxHashSet, IdMappingContent, Ident,
    OriginKind, RemoteMember, RemoteSettlementOutcome, RemoteSettlementWrite,
    RemoteSettlementWriteResult, RowHead, StorageError, Txn,
};
use crate::push::Image;
use crate::types::RowKey;

use super::{Applied, rejected_data};

impl Txn<'_> {
    pub(in super::super) fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        #[cfg(feature = "counters")]
        let read = crate::Phase::enter("store settle read");
        let commit_seq = self.remote_push_commit_seq(settlement)?;
        if let Some(ts) = settlement.observed {
            self.commit_ts_observe(ts)?;
        }
        let record = self.queued_record(settlement.mutation_id)?;
        let mut envelope = record
            .as_deref()
            .map(super::super::codec::push_view)
            .transpose()?;
        if let Some(envelope) = &mut envelope {
            self.envelope_named(envelope)?;
        }
        let whole = std::cell::OnceCell::new();
        let mut settling = super::super::revision::Subject::new(
            settlement.mutation_id,
            record.as_deref().zip(envelope.as_ref()),
            &whole,
        );
        if let (Some(rows), Some(envelope)) = (&settlement.rows, &envelope)
            && rows.archives()
            && !envelope.fields.is_empty()
            && let Some(push) = settling.push(self)?
        {
            settling.left = self.fields_images(push)?;
        }
        #[cfg(feature = "counters")]
        drop(read);
        #[cfg(feature = "counters")]
        let apply = crate::Phase::enter("store settle apply");
        let mut projection = self.remote_push_outcome(settlement, &settling)?;
        #[cfg(feature = "counters")]
        drop(apply);
        #[cfg(feature = "counters")]
        let _revisions = crate::Phase::enter("store settle after apply");
        projection.committed.extend(self.rev_settle(
            commit_seq,
            &settlement.outcome,
            settlement.now_ms,
        )?);
        let (settled, gone): (Vec<_>, &[crate::types::RemoteRowTarget]) = match &settlement.outcome
        {
            RemoteSettlementOutcome::Applied { ids, dropped, .. } => (
                ids.iter()
                    .filter(|mapping| {
                        mapping.table != super::super::revision::REVISIONS
                            && value::Minted::decode(&mapping.local_document_id)
                                .is_some_and(|minted| minted.table == mapping.table)
                    })
                    .map(|mapping| super::super::refs::Settled {
                        table: &mapping.table,
                        minted: &mapping.local_document_id,
                        hosted: &mapping.server_document_id,
                    })
                    .collect(),
                dropped,
            ),
            RemoteSettlementOutcome::Rejected { targets, .. } => (Vec::new(), targets),
        };
        for target in gone {
            self.refs_drop(target.table, &target.local_document_id)?;
        }
        projection.committed.extend(self.rekey(&settled)?);
        let (respelled, refused) = self.held_respelled(&settled)?;
        projection.committed.extend(respelled.committed);
        for row in &settled {
            projection.committed.extend(self.rev_refile(
                settlement.mutation_id,
                row.table,
                row.minted,
                row.hosted,
                &mut projection.reroots,
            )?);
        }
        let mut flipped = respelled.kept;
        if let (Some(rows), Some(envelope)) = (&settlement.rows, &envelope) {
            projection.committed.extend(self.fields_settle(
                (settlement.mutation_id, envelope),
                rows,
                &mut flipped,
            )?);
        }
        Ok(RemoteSettlementWriteResult {
            projection,
            flipped,
            refused,
        })
    }

    /// Applies or refuses the push as its answer's outcome says.
    fn remote_push_outcome(
        &self,
        settlement: &RemoteSettlementWrite,
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                dropped,
                schedules,
                projections,
                revisions,
                ..
            } => self.remote_push_apply(
                settlement,
                &Applied {
                    ids,
                    dropped,
                    schedules,
                    projections,
                    revisions,
                },
                settling,
            ),
            RemoteSettlementOutcome::Rejected {
                rejection: _,
                schedules,
                targets,
                projections,
            } => self.remote_push_reject(settlement, schedules, targets, projections, settling),
        }
    }

    #[inline(never)]
    pub(in super::super) fn remote_push_commit_seq(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<i64, StorageError> {
        let commit_seq = settlement.expected_commit_seq;
        let identity = self.identity_key.read();
        let queues = self
            .driver
            .keys(&mut |keys| keys.remote_queues(&identity, commit_seq, settlement.mutation_id))?;
        match queues {
            Some(true) => Ok(commit_seq),
            Some(false) => Err(StorageError::Unsatisfiable(format!(
                "push settlement commit sequence {commit_seq} queues another push than {}",
                settlement.mutation_id
            ))),
            None => Err(StorageError::Unsatisfiable(format!(
                "push envelope {} must exist before settlement",
                settlement.mutation_id
            ))),
        }
    }

    pub(in super::super) fn remote_push_apply(
        &self,
        settlement: &RemoteSettlementWrite,
        applied: &Applied<'_>,
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let Applied {
            ids,
            dropped,
            schedules,
            projections,
            revisions,
        } = *applied;
        self.schedule_remote_complete(schedules, settlement.now_ms)?;
        // A row this mutation inserted that the deployment's run did not make leaves the device
        // before the mutation settles, as a rejected write's row does.
        let mut dropped_rows = Vec::new();
        for target in dropped {
            let (_, removed) = self.remote_settle_rejected_dirty(
                settlement.mutation_id,
                (target.table, &target.local_document_id, target.retain),
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            dropped_rows.extend(removed);
        }
        dropped_rows.extend(self.rev_unmade(settlement, revisions, settling)?);
        let committed_at = match &settlement.outcome {
            RemoteSettlementOutcome::Applied { committed_at, .. } => *committed_at,
            RemoteSettlementOutcome::Rejected { .. } => None,
        };
        if !ids.is_empty() {
            self.driver.outbox_stage(crate::outbox::Frame::Bound {
                identity: self.identity_key.read().as_ref().to_owned(),
                pairs: ids
                    .iter()
                    .map(|mapping| {
                        (
                            mapping.local_document_id.clone(),
                            mapping.server_document_id.clone(),
                        )
                    })
                    .collect(),
            })?;
        }
        for mapping in ids {
            self.projection_map_remote_id(
                &mapping.table,
                &mapping.server_document_id,
                Some(&mapping.local_document_id),
                settlement.now_ms,
                committed_at,
            )?;
        }
        self.remote_settled_write(projections)?;
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            self.projection_map_remote_id(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                settlement.now_ms,
                projection.logical_clock,
            )?;
        }
        let mut projection =
            self.remote_settle_applied(projections, settlement.expected_commit_seq)?;
        dropped_rows.append(&mut projection.committed);
        projection.committed = dropped_rows;
        projection.committed.extend(self.remote_settle_uncarried(
            settlement,
            projections,
            settling,
        )?);
        // A Head or `none` applies the mutation as the deployment's run wrote it, not as its
        // device did: each row whose collaborative fields the device wrote keeps the version the
        // device showed as a `rejected` revision, as a refused write's does.
        if settlement
            .rows
            .as_ref()
            .is_some_and(crate::types::SettledRows::archives)
        {
            let retained = self.remote_push_archive(settlement, settling)?;
            projection.committed.extend(self.rev_list_retained(
                settling,
                None,
                &retained,
                settlement.now_ms,
            )?);
            projection.reroots.extend(retained);
        }
        self.remote_push_complete(settlement.mutation_id, settlement.expected_commit_seq)?;
        Ok(projection)
    }

    /// docs/spec/mutations/settlement.yaml, Written
    pub(super) fn remote_settle_uncarried(
        &self,
        settlement: &RemoteSettlementWrite,
        projections: &[AuthoritativeRow],
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let Some(envelope) = settling.envelope else {
            return Ok(Vec::new());
        };
        let committed_at = match &settlement.outcome {
            RemoteSettlementOutcome::Applied { committed_at, .. } => *committed_at,
            RemoteSettlementOutcome::Rejected { .. } => None,
        };
        let carried: FxHashSet<(&str, &str)> = projections
            .iter()
            .filter_map(|projection| {
                Some((
                    projection.table.as_str(),
                    projection.local_document_id.as_deref()?,
                ))
            })
            .collect();
        let written = self.queued_written(settlement.mutation_id)?;
        let wrote = written.as_ref().map(crate::types::Writes::rows);
        let unwritten = value::Object::new();
        let mut committed = Vec::new();
        for (at, viewed) in envelope.after_images.iter().enumerate() {
            let (table, row_id) = viewed.row();
            if table == super::super::revision::REVISIONS || carried.contains(&(table, row_id)) {
                continue;
            }
            let image = match (viewed, committed_at) {
                (crate::push::ImageView::Value { .. }, Some(_)) => settling
                    .push(self)?
                    .and_then(|push| push.after_images.get(at)),
                _ => None,
            };
            if let (
                Some(Image::Value {
                    value,
                    creation_time,
                    ..
                }),
                Some(at),
            ) = (image, committed_at)
            {
                let advance = match (&wrote, value) {
                    (Some(wrote), _) => {
                        let (set, unset) = wrote
                            .get(&(table, row_id))
                            .copied()
                            .unwrap_or((&unwritten, &[]));
                        Some((set, Some(unset)))
                    }
                    (None, value::Value::Object(image)) => Some((image, None)),
                    (None, _) => None,
                };
                if let Some(advance) = advance {
                    self.origin_base_advance(table, row_id, advance, *creation_time)?;
                }
                if self.remote_settle_unanswered(
                    table,
                    row_id,
                    settlement.expected_commit_seq,
                    at,
                )? {
                    continue;
                }
            }
            let (_, restored) = self.remote_settle_rejected_dirty(
                settlement.mutation_id,
                (table, row_id, false),
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            committed.extend(restored);
        }
        Ok(committed)
    }

    /// The accepted row stays in its origin record for `remote_settled_restore`.
    pub(in super::super) fn remote_settle_unanswered(
        &self,
        table: &str,
        local_id: &str,
        expected_commit_seq: i64,
        at: i64,
    ) -> Result<bool, StorageError> {
        if self
            .dirty_updated(table, local_id)?
            .is_none_or(|updated| updated != expected_commit_seq)
        {
            return Ok(false);
        }
        let Some(head) = self.remote_doc_read(table, local_id)? else {
            return Ok(false);
        };
        self.clear_pending_row(table, local_id)?;
        self.fields_kept_apply(table, local_id)?;
        let identity = self.identity_key.read();
        let head = RowHead {
            held: false,
            logical_clock: head.logical_clock.max(at),
            ..head
        };
        self.driver.keys(&mut |keys| {
            keys.settled_write(&identity, at, table, &head.server_document_id)?;
            keys.projection_write(&identity, &head)
        })?;
        Ok(true)
    }

    pub(super) fn remote_settled_restore(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        let Some(head) = self.remote_projection_read(&member.table, &member.server_document_id)?
        else {
            return Ok(());
        };
        let local_id = head.local_document_id.as_str();
        let kept = RowKey {
            table: member.table.clone(),
            document_id: local_id.to_owned(),
        };
        if self.row_has_pending_edit(&member.table, local_id)? {
            return Ok(());
        }
        if head.held {
            projection.kept.push(kept);
            return Ok(());
        }
        let accepted = self.origin_answered_row(&member.table, local_id)?;
        let live = accepted.is_some();
        let restored =
            self.adopt_accepted_row(&member.table, local_id, accepted, head.updated_time)?;
        if restored
            .as_ref()
            .is_none_or(|restored| restored.rows.is_empty())
        {
            projection.kept.push(kept);
        }
        projection.committed.extend(restored);
        if live {
            self.origin_base_forget(&member.table, local_id)?;
            self.remote_doc_write(&RowHead { held: true, ..head })?;
        }
        Ok(())
    }

    /// Archives the after-image of each row whose collaborative fields the queued push wrote. An
    /// inserted row's collaborative values no row of the record names (an empty value, nothing to
    /// log) are its plain write, which the run applied as written
    /// (docs/spec/mutations/admission.yaml, Empty); a row the push did not insert keeps its
    /// archive though its rows went with a let-go field (docs/spec/fields/log.yaml, Unlisted).
    pub(super) fn remote_push_archive(
        &self,
        settlement: &RemoteSettlementWrite,
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<Vec<crate::types::RetainedRevision>, StorageError> {
        let envelope = settling.envelope.ok_or_else(|| {
            StorageError::Invariant("settled push envelope is missing".to_owned())
        })?;
        let mut retained = Vec::new();
        for (at, image) in envelope.after_images.iter().enumerate() {
            if let crate::push::ImageView::Value {
                table,
                row_id,
                collaborative,
                ..
            } = image
                && !collaborative.is_empty()
            {
                let (table, row_id) = (*table, row_id.as_str());
                let named = envelope
                    .fields
                    .iter()
                    .any(|field| field.table == table && field.row_id == row_id)
                    || envelope
                        .held
                        .iter()
                        .any(|held| held.table == table && held.row_id == row_id)
                    || envelope
                        .unset
                        .iter()
                        .any(|unset| usize::try_from(unset.image).is_ok_and(|image| image == at));
                let inserted = envelope
                    .inserts
                    .iter()
                    .any(|insert| insert.table == table && insert.local_id == row_id);
                if inserted && !named {
                    continue;
                }
                retained.extend(self.archive_after_image(
                    settlement.mutation_id,
                    table,
                    row_id,
                    settlement.now_ms,
                    settling,
                )?);
            }
        }
        Ok(retained)
    }

    #[inline(never)]
    pub(in super::super) fn remote_push_reject(
        &self,
        settlement: &RemoteSettlementWrite,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let (error, refused) = match &settlement.outcome {
            RemoteSettlementOutcome::Rejected { rejection, .. } => (
                rejection.record(),
                Some(super::super::revision::Refused::of(
                    *rejection,
                    rejected_data(settlement.rows.as_ref()),
                )),
            ),
            RemoteSettlementOutcome::Applied { .. } => (String::new(), None),
        };
        for job_id in schedules {
            self.schedule_fail(job_id, settlement.now_ms, &error)?;
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        for target in targets {
            let (reroot, commit) = self.remote_settle_rejected_dirty(
                settlement.mutation_id,
                (target.table, &target.local_document_id, target.retain),
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            reroots.extend(reroot);
            committed.extend(commit);
        }
        self.held_stood(targets)?;
        committed.extend(self.rev_list_retained(settling, refused, &reroots, settlement.now_ms)?);
        let authoritative =
            self.remote_settle_applied(projections, settlement.expected_commit_seq)?;
        committed.extend(authoritative.committed);
        reroots.extend(authoritative.reroots);
        self.remote_push_complete(settlement.mutation_id, settlement.expected_commit_seq)?;
        Ok(AuthoritativeApplyResult {
            committed,
            reroots,
            disclosed: FxHashSet::default(),
            deleted: authoritative.deleted,
            kept: Vec::new(),
        })
    }

    /// Lets the push `op_id`, queued at `commit_seq`, go once its answer is in hand, the outbox's
    /// call with it.
    pub(in super::super) fn remote_push_complete(
        &self,
        op_id: &str,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        self.driver
            .outbox_stage(crate::outbox::Frame::Settled(op_id.to_owned()))?;
        self.header_delete(commit_seq)?;
        self.origin_delete(OriginKind::PushEnvelope, op_id.as_bytes())?;
        self.origin_delete_held(OriginKind::PushAuthor, op_id.as_bytes())?;
        self.origin_delete_held(OriginKind::PushReads, op_id.as_bytes())?;
        self.push_frames_settle(op_id)?;
        self.origin_delete_held(OriginKind::PushWritten, op_id.as_bytes())?;
        self.origin_delete_held(OriginKind::PushSwaps, op_id.as_bytes())?;
        self.queued_drain()
    }

    /// docs/spec/sync/peers.yaml, Released: the room frames the push `op_id` carried go with it,
    /// and each frame's record owes its answer no more, in this commit; one read, as the held
    /// check of a push that carried none reads.
    fn push_frames_settle(&self, op_id: &str) -> Result<(), StorageError> {
        let frames = self.queued_frames(op_id)?;
        if frames.is_empty() {
            return Ok(());
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for pushed in &frames {
                let Ok(header) = sequence::room::Header::decode(&pushed.header, [0; 32]) else {
                    continue;
                };
                let author =
                    (u64::from(header.author.account) << 32) | u64::from(header.author.device);
                keys.room_answered(&identity, &pushed.room, (author, header.turn))?;
            }
            Ok(())
        })?;
        drop(identity);
        self.origin_delete(OriginKind::PushFrames, op_id.as_bytes())
    }

    /// docs/spec/sync/pages.yaml, Rejected
    pub(in super::super) fn remote_settle_rejected_dirty(
        &self,
        mutation_id: &str,
        (table, local_id, retain): (&str, &str, bool),
        expected_commit_seq: i64,
        now_ms: i64,
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<(Option<crate::types::RetainedRevision>, Option<CommitResult>), StorageError> {
        Ident::decode(table)?;
        if self
            .dirty_updated(table, local_id)?
            .is_some_and(|updated| updated != expected_commit_seq)
        {
            // A later local write stands on the row and keeps it pending; the rejected write
            // survives only in its own after-image, which is archived beside that write.
            let reroot = if retain {
                self.archive_after_image(mutation_id, table, local_id, now_ms, settling)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        if !self.row_has_pending_edit(table, local_id)? {
            // No device row carries the write (an outbox replay ran nothing here): its revision
            // is its after-image alone.
            self.fields_kept_apply(table, local_id)?;
            let reroot = if retain {
                self.archive_after_image(mutation_id, table, local_id, now_ms, settling)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        let projection = self.remote_doc_read(table, local_id)?;
        if projection.is_none()
            && matches!(
                self.id_content(table, local_id)?,
                Some(IdMappingContent::Deleted { convex_id: Some(_) })
            )
        {
            return Err(StorageError::Desync {
                table: table.to_owned(),
                row_id: local_id.to_owned(),
                lacks: "projection head",
            });
        }
        let accepted_row = if projection.is_some() {
            self.origin_accepted_row(table, local_id)?
        } else {
            None
        };
        let reroot = if !retain {
            None
        } else if self.room_rowed(table, local_id)? {
            let image = self.room_archive(mutation_id, (table, local_id), accepted_row.as_ref())?;
            self.archive_row_image(mutation_id, Some(&image), table, local_id, now_ms)?
        } else {
            self.materialize_dirty_head_for_row(table, local_id)?;
            self.archive_current_rev(table, local_id, Some(mutation_id), now_ms)?
                .map(|archived_rev_id| crate::types::RetainedRevision {
                    table: table.to_owned(),
                    local_document_id: local_id.to_owned(),
                    archived_rev_id,
                })
        };
        let hosted = projection.filter(|_| accepted_row.is_some());
        let restored = self.adopt_accepted_row(table, local_id, accepted_row, now_ms)?;
        if let Some(head) = hosted.as_ref().filter(|head| !head.held) {
            self.remote_doc_write(&RowHead {
                held: true,
                ..head.clone()
            })?;
        }
        // Nothing committed, so the row waits for no deployment time: it leaves at the next
        // release unless a held query lists it then.
        if let Some(head) = hosted {
            let identity = self.identity_key.read();
            self.driver.keys(&mut |keys| {
                keys.settled_write(&identity, 0, table, &head.server_document_id)?;
                Ok(())
            })?;
        }
        Ok((reroot, restored))
    }

    /// docs/spec/mutations/revisions.yaml, Archive: a rejected record's revision of a row a room's
    /// render stands on, `accepted`, its landed copy, with what the record's run wrote of the row
    /// (its write set) over it: never a value another account's write rendered into the row. The
    /// device's earlier records of the row are settled by then, so the landed copy holds those it
    /// applied (docs/spec/sync/pages.yaml, Applied).
    pub(in super::super) fn room_archive(
        &self,
        mutation_id: &str,
        (table, local_id): (&str, &str),
        accepted: Option<&value::Value>,
    ) -> Result<Image, StorageError> {
        let written = self.queued_written(mutation_id)?.unwrap_or_default();
        let rows = written.rows();
        let deleted = written.images.iter().any(|image| {
            matches!(image, Image::Deleted { table: at, row_id } if at == table && row_id == local_id)
        });
        let wrote = rows.get(&(table, local_id));
        if deleted || (wrote.is_none() && accepted.is_none()) {
            return Ok(Image::Deleted {
                table: table.to_owned(),
                row_id: local_id.to_owned(),
            });
        }
        let mut row = match accepted {
            Some(value::Value::Object(row)) => row.clone(),
            _ => value::Object::new(),
        };
        let creation_time = match row.remove("_creationTime") {
            Some(value::Value::Float64(created)) => created,
            _ => 0.0,
        };
        row.remove("_id");
        if let Some((set, unset)) = wrote {
            for field in *unset {
                row.remove(field);
            }
            for (field, value) in set.iter().filter(|(field, _)| !field.starts_with('_')) {
                row.insert(field, value.clone());
            }
        }
        Ok(Image::Value {
            table: table.to_owned(),
            row_id: local_id.to_owned(),
            value: value::Value::Object(row),
            collaborative: Vec::new(),
            creation_time,
        })
    }
}
