use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitResult, FxHashSet, Ident, OriginKind,
    RemoteMember, RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult,
    RowHead, StorageError, Txn,
};
use crate::push::Image;
use crate::types::{Birth, RowKey};

use super::{Applied, rejected_data};

type Named<'a> = FxHashSet<(&'a str, &'a str)>;

/// docs/spec/sync/peers.yaml, Unsigned, Unmade
#[derive(Clone, Copy)]
enum Owes<'a> {
    Whole,
    Rows(&'a Named<'a>),
}

/// docs/spec/mutations/settlement.yaml, Written
type Carried<'a> = rustc_hash::FxHashMap<(&'a str, &'a str), &'a str>;

/// docs/spec/storage/layout.md, `RoomKeys`
fn placed(pushed: &crate::room::Pushed) -> Result<(u64, u32), StorageError> {
    let header = sequence::room::Header::decode(&pushed.header, [0; 32])
        .map_err(|refusal| StorageError::unread("a pushed frame's header", &refusal))?;
    let author = (u64::from(header.author.account) << 32) | u64::from(header.author.device);
    Ok((author, header.turn))
}

/// docs/spec/sync/pages.yaml, Release
fn inserted((table, local_id): (&str, &str), hosted: String, (at, now_ms): (i64, i64)) -> RowHead {
    RowHead {
        table: table.to_owned(),
        local_document_id: local_id.to_owned(),
        current_rev_id: "main".to_owned(),
        server_document_id: hosted,
        held: false,
        birth: Birth::Unreleased,
        server_base: None,
        logical_clock: at,
        updated_time: now_ms,
    }
}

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
        let envelope = record
            .as_deref()
            .map(super::super::codec::push_view)
            .transpose()?;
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
            settling.left = super::super::revision::Left::new(self.fields_images(push)?);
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
        // docs/spec/storage/ids.md, Unnamed
        projection.committed.extend(self.refs_filed()?);
        let (respelled, refused, unkeyed) = self.held_respelled(&settled)?;
        projection.committed.extend(respelled.committed);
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
            unkeyed,
        })
    }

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
        self.schedule_settled(schedules.iter().map(|mapping| mapping.local_id.as_str()))?;
        self.schedule_remote_complete(schedules, settlement.now_ms)?;
        let born = ids
            .iter()
            .map(|mapping| (mapping.table.as_str(), mapping.local_document_id.as_str()))
            .collect::<FxHashSet<_>>();
        let (unmade, mut dropped_rows) =
            self.remote_settle_unmade(settlement, dropped, &born, settling)?;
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
        let carried: Carried<'_> = projections
            .iter()
            .filter_map(|projection| {
                Some((
                    (
                        projection.table.as_str(),
                        projection.local_document_id.as_deref()?,
                    ),
                    projection.server_document_id.as_str(),
                ))
            })
            .collect();
        for mapping in ids {
            let row = (mapping.table.as_str(), mapping.local_document_id.as_str());
            if carried.get(&row) == Some(&mapping.server_document_id.as_str()) {
                continue;
            }
            self.projection_map_remote_id(
                &mapping.table,
                &mapping.server_document_id,
                Some(&mapping.local_document_id),
                settlement.now_ms,
                committed_at,
            )?;
        }
        self.remote_settled_write(projections)?;
        let mut projection =
            self.remote_settle_applied(projections, &born, settlement.expected_commit_seq)?;
        self.fields_rows_deleted(projections)?;
        dropped_rows.append(&mut projection.committed);
        projection.committed = dropped_rows;
        projection.committed.extend(self.remote_settle_uncarried(
            settlement,
            &carried,
            (&born, &unmade),
            settling,
        )?);
        // docs/spec/mutations/revisions.yaml, Archive
        if settlement
            .rows
            .as_ref()
            .is_some_and(crate::types::SettledRows::archives)
        {
            let retained = self.remote_push_archive(settlement, settling)?;
            projection.committed.extend(self.rev_list_retained(
                settling,
                None,
                (&retained, None),
                settlement.now_ms,
            )?);
            projection.reroots.extend(retained);
        }
        projection.framed = self.remote_push_complete(
            settlement.mutation_id,
            settlement.expected_commit_seq,
            settling,
            Owes::Rows(&unmade),
        )?;
        Ok(projection)
    }

    /// docs/spec/sync/peers.yaml, Unmade; docs/spec/mutations/settlement.yaml, Atomic
    fn remote_settle_unmade<'s>(
        &self,
        settlement: &RemoteSettlementWrite,
        dropped: &'s [crate::types::RemoteRowTarget<'_>],
        born: &Named<'_>,
        settling: &'s super::super::revision::Subject<'_>,
    ) -> Result<(Named<'s>, Vec<CommitResult>), StorageError> {
        let mut unmade: Named<'_> = dropped
            .iter()
            .map(|target| (target.table, target.local_document_id.as_ref()))
            .collect();
        for viewed in settling.envelope.iter().flat_map(|it| &it.after_images) {
            let (table, row_id) = viewed.row();
            if !born.contains(&(table, row_id)) && self.origin_unmade(table, row_id)? {
                unmade.insert((table, row_id));
            }
        }
        let mut committed = Vec::new();
        for (table, row_id) in &unmade {
            let (_, removed) = self.remote_settle_rejected_dirty(
                settlement.mutation_id,
                (table, row_id, false),
                settlement.expected_commit_seq,
                settlement.now_ms,
                settling,
            )?;
            committed.extend(removed);
            self.origin_unmade_keep(table, row_id)?;
        }
        Ok((unmade, committed))
    }

    /// docs/spec/mutations/settlement.yaml, Written; docs/spec/mutations/replay.yaml, Untouched
    pub(super) fn remote_settle_uncarried(
        &self,
        settlement: &RemoteSettlementWrite,
        carried: &Carried<'_>,
        (born, unmade): (&Named<'_>, &Named<'_>),
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let Some(envelope) = settling.envelope else {
            return Ok(Vec::new());
        };
        let committed_at = match &settlement.outcome {
            RemoteSettlementOutcome::Applied { committed_at, .. } => *committed_at,
            RemoteSettlementOutcome::Rejected { .. } => None,
        };
        let written = std::cell::OnceCell::new();
        let patched = std::cell::OnceCell::new();
        let unwritten = value::Object::new();
        let mut committed = Vec::new();
        for viewed in &envelope.after_images {
            let (table, row_id) = viewed.row();
            if table == super::super::revision::REVISIONS
                || carried.contains_key(&(table, row_id))
                || unmade.contains(&(table, row_id))
            {
                continue;
            }
            if let (
                crate::push::ImageView::Value {
                    value,
                    creation_time,
                    ..
                },
                Some(at),
            ) = (viewed, committed_at)
            {
                let inserts = born.contains(&(table, row_id));
                if inserts {
                    self.remote_settle_headed(
                        table,
                        row_id,
                        settlement.expected_commit_seq,
                        (at, settlement.now_ms),
                    )?;
                }
                let created = (*creation_time, inserts);
                // docs/spec/sync/peers.yaml, Effects
                let accepted = if inserts {
                    self.origin_base_inserted(table, row_id, value, created)?
                } else {
                    let written: &crate::types::Writes = if let Some(written) = written.get() {
                        written
                    } else {
                        let read = self.queued_written(settlement.mutation_id)?;
                        written.get_or_init(|| read.unwrap_or_default())
                    };
                    let wrote = match patched.get_or_init(|| written.rows()).get(&(table, row_id)) {
                        Some(crate::types::Patched {
                            set: value::Value::Object(set),
                            unset,
                            ..
                        }) => (set, unset.as_slice()),
                        _ => (&unwritten, &[][..]),
                    };
                    self.origin_base_advance(table, row_id, wrote, created)?
                };
                if self.remote_settle_unanswered(
                    table,
                    row_id,
                    settlement.expected_commit_seq,
                    (at, settlement.now_ms),
                    inserts,
                )? {
                    // docs/spec/sync/pages.yaml, Rejected
                    if accepted.is_some() {
                        committed.extend(self.adopt_accepted_row(
                            table,
                            row_id,
                            accepted,
                            settlement.now_ms,
                            false,
                        )?);
                    }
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

    /// docs/spec/sync/pages.yaml, Rejected
    fn remote_settle_headed(
        &self,
        table: &str,
        local_id: &str,
        expected_commit_seq: i64,
        (at, now_ms): (i64, i64),
    ) -> Result<(), StorageError> {
        if self.remote_doc_read(table, local_id)?.is_some()
            || self
                .dirty_updated(table, local_id)?
                .is_none_or(|updated| updated == expected_commit_seq)
        {
            return Ok(());
        }
        let Some(hosted) = self
            .id_read(table, local_id)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned))
        else {
            return Ok(());
        };
        self.remote_doc_write(&inserted((table, local_id), hosted, (at, now_ms)))?;
        self.origin_base_dropped(table, local_id)
    }

    /// docs/spec/storage/layout.md, Accepted
    pub(in super::super) fn remote_settle_unanswered(
        &self,
        table: &str,
        local_id: &str,
        expected_commit_seq: i64,
        (at, now_ms): (i64, i64),
        born: bool,
    ) -> Result<bool, StorageError> {
        let Some(updated) = self.dirty_updated(table, local_id)? else {
            return Ok(false);
        };
        if updated != expected_commit_seq {
            // docs/spec/sync/pages.yaml, Applied
            let hosted = match self.remote_doc_read(table, local_id)? {
                Some(head) => Some(head.server_document_id),
                None => self
                    .id_read(table, local_id)?
                    .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
            };
            if let Some(hosted) = hosted {
                let identity = self.identity_key.read();
                self.driver
                    .keys(&mut |keys| keys.settled_write(&identity, at, table, &hosted))?;
            }
            return Ok(false);
        }
        // docs/spec/sync/pages.yaml, Release
        let head = match self.remote_doc_read(table, local_id)? {
            Some(head) => head,
            None if born => {
                let Some(hosted) = self
                    .id_read(table, local_id)?
                    .and_then(|mapping| mapping.convex_id().map(str::to_owned))
                else {
                    return Ok(false);
                };
                inserted((table, local_id), hosted, (at, now_ms))
            }
            // docs/spec/sync/peers.yaml, Overlaid
            None if self.room_rowed(table, local_id)? => {
                self.clear_pending_row(table, local_id)?;
                self.fields_kept_apply(table, local_id)?;
                if let Some(hosted) = self
                    .id_read(table, local_id)?
                    .and_then(|mapping| mapping.convex_id().map(str::to_owned))
                {
                    let identity = self.identity_key.read();
                    self.driver
                        .keys(&mut |keys| keys.settled_write(&identity, at, table, &hosted))?;
                }
                return Ok(true);
            }
            None => return Ok(false),
        };
        self.clear_pending_row(table, local_id)?;
        self.fields_kept_apply(table, local_id)?;
        let identity = self.identity_key.read();
        let head = RowHead {
            held: false,
            birth: if born { Birth::Unreleased } else { head.birth },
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
        let saved_held = accepted.as_ref().is_some_and(|(_, held)| *held);
        let live = accepted.is_some();
        let restored = self.adopt_accepted_row(
            &member.table,
            local_id,
            accepted.map(|(row, _)| row),
            head.updated_time,
            false,
        )?;
        if restored
            .as_ref()
            .is_none_or(|restored| restored.rows.is_empty())
        {
            projection.kept.push(kept);
        }
        projection.committed.extend(restored);
        if live {
            self.origin_base_forget(&member.table, local_id)?;
            if saved_held {
                self.remote_doc_write(&RowHead { held: true, ..head })?;
            }
        }
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Empty; docs/spec/fields/log.yaml, Unlisted; docs/spec/mutations/revisions.yaml, When
    pub(super) fn remote_push_archive(
        &self,
        settlement: &RemoteSettlementWrite,
        settling: &super::super::revision::Subject<'_>,
    ) -> Result<Vec<crate::types::RetainedRevision>, StorageError> {
        let envelope = settling.envelope.ok_or_else(|| {
            StorageError::Invariant("settled push envelope is missing".to_owned())
        })?;
        if !envelope.after_images.iter().any(|image| {
            matches!(image, crate::push::ImageView::Value { collaborative, .. } if !collaborative.is_empty())
        }) {
            return Ok(Vec::new());
        }
        let named: FxHashSet<(&str, &str)> = envelope
            .fields
            .iter()
            .map(|field| (field.table, field.row_id.as_str()))
            .chain(
                envelope
                    .held
                    .iter()
                    .map(|held| (held.table, held.row_id.as_str())),
            )
            .collect();
        let unset: FxHashSet<u32> = envelope.unset.iter().map(|unset| unset.image).collect();
        let inserts: FxHashSet<(&str, &str)> = envelope
            .inserts
            .iter()
            .map(|insert| (insert.table, insert.local_id.as_str()))
            .collect();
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
                let compared = |same: bool| {
                    #[cfg(feature = "counters")]
                    crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    same
                };
                let named = compared(named.contains(&(table, row_id)))
                    || compared(u32::try_from(at).is_ok_and(|at| unset.contains(&at)));
                let inserted = compared(inserts.contains(&(table, row_id)));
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

    /// docs/spec/storage/outbox.md, Rejected; docs/spec/mutations/revisions.yaml, Called
    fn rejected_file(
        &self,
        settling: &super::super::revision::Subject<'_>,
        (refused, cut): (Option<super::super::revision::Refused<'_>>, bool),
        retained: &[crate::types::RetainedRevision],
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let quotes = self.queued_replayed(settling.mutation_id)?;
        let called = match refused {
            Some(refused) if cut || quotes.is_some() || retained.is_empty() => self
                .replay_called(settling.mutation_id)?
                .map(|call| (call, refused, quotes.unwrap_or(crate::Quotes::Coded))),
            _ => None,
        };
        if retained.is_empty() {
            let Some((call, refused, quotes)) = called else {
                return Ok(None);
            };
            return self.called_bound(
                (settling.mutation_id, call),
                (refused.code(), &refused.failure(quotes)),
            );
        }
        let called = called.map(|(call, ..)| (call.path, call.args));
        self.rev_list_retained(settling, refused, (retained, called), now_ms)
    }

    /// docs/spec/storage/migration.md, Policy
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(in super::super) fn cut_file(
        &self,
        settling: &super::super::revision::Subject<'_>,
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        let Some(push) = settling.push(self)? else {
            return Ok(None);
        };
        let rows: std::collections::BTreeSet<_> =
            push.after_images.iter().map(Image::row).collect();
        let mut retained = Vec::new();
        for (table, row_id) in rows {
            if self.store().replicated_def(table).is_ok() {
                retained.extend(self.archive_after_image(
                    settling.mutation_id,
                    table,
                    row_id,
                    now_ms,
                    settling,
                )?);
            }
        }
        let refused = super::super::revision::Refused::of(crate::types::Rejection::Rejected, None);
        self.rejected_file(settling, (Some(refused), true), &retained, now_ms)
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
        self.schedule_settled(schedules.iter().map(String::as_str))?;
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
        // docs/spec/sync/peers.yaml, Unmade
        for insert in settling.envelope.iter().flat_map(|it| &it.inserts) {
            self.origin_unmade_keep(insert.table, &insert.local_id)?;
        }
        self.held_stood(targets)?;
        committed.extend(self.rejected_file(
            settling,
            (refused, false),
            &reroots,
            settlement.now_ms,
        )?);
        for target in targets {
            self.fields_row_settled(target.table, &target.local_document_id)?;
        }
        let authoritative = self.remote_settle_applied(
            projections,
            &FxHashSet::default(),
            settlement.expected_commit_seq,
        )?;
        committed.extend(authoritative.committed);
        reroots.extend(authoritative.reroots);
        let framed = self.remote_push_complete(
            settlement.mutation_id,
            settlement.expected_commit_seq,
            settling,
            Owes::Whole,
        )?;
        Ok(AuthoritativeApplyResult {
            committed,
            reroots,
            disclosed: FxHashSet::default(),
            deleted: authoritative.deleted,
            kept: Vec::new(),
            unprinted: Vec::new(),
            released: Vec::new(),
            framed,
        })
    }

    fn remote_push_complete(
        &self,
        op_id: &str,
        commit_seq: i64,
        settling: &super::super::revision::Subject<'_>,
        owes: Owes<'_>,
    ) -> Result<Vec<(String, Vec<u32>)>, StorageError> {
        if let Some(envelope) = settling.envelope {
            self.origin_removed_release(
                envelope
                    .after_images
                    .iter()
                    .map(crate::push::ImageView::row),
            )?;
        }
        self.driver
            .outbox_stage(crate::outbox::Frame::Settled(op_id.to_owned()))?;
        self.header_delete(commit_seq)?;
        self.origin_delete(OriginKind::PushEnvelope, op_id.as_bytes())?;
        let framed = self.push_frames_settle(op_id, owes)?;
        self.push_records_delete(op_id)?;
        self.queued_drain()?;
        Ok(framed)
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(in super::super) fn push_records_delete(&self, op_id: &str) -> Result<(), StorageError> {
        for kind in [
            OriginKind::PushAuthor,
            OriginKind::PushReads,
            OriginKind::PushShown,
            OriginKind::PushReplayed,
            OriginKind::PushWritten,
            OriginKind::PushSealed,
            OriginKind::PushAllocated,
            OriginKind::PushSeals,
        ] {
            self.origin_delete_held(kind, op_id.as_bytes())?;
        }
        Ok(())
    }

    /// docs/spec/mutations/revisions.yaml, Archive
    pub(in super::super) fn push_framed(
        &self,
        op_id: &str,
    ) -> Result<super::super::revision::Framed, StorageError> {
        let frames = self.queued_frames(op_id)?;
        let mut fields = super::super::revision::Framed::default();
        if frames.is_empty() {
            return Ok(fields);
        }
        let identity = self.identity_key.read();
        for pushed in &frames {
            let (at, mut frame) = (placed(pushed)?, None);
            self.driver.keys(&mut |keys| {
                frame = keys.room_frame(&identity, &pushed.room, at)?;
                Ok(())
            })?;
            let Some(frame) = frame else { continue };
            for (row, field, unset) in crate::room::fielded(&frame, &pushed.room)? {
                fields.entry(row).or_default().insert(field, unset);
            }
        }
        Ok(fields)
    }

    /// docs/spec/storage/migration.md, Policy; docs/spec/sync/peers.yaml, Unsigned
    pub(in super::super) fn cut_frames_settle(
        &self,
        op_id: &str,
    ) -> Result<Option<crate::store::views::outbox::CutFrames>, StorageError> {
        let Some(first) = self.queued_frames(op_id)?.into_iter().next() else {
            return Ok(None);
        };
        Ok(Some(crate::store::views::outbox::CutFrames {
            mutation_id: op_id.to_owned(),
            room: first.room,
            header: first.header,
            rooms: self.push_frames_settle(op_id, Owes::Whole)?,
        }))
    }

    /// docs/spec/sync/peers.yaml, Own, Unsigned, Unmade
    fn push_frames_settle(
        &self,
        op_id: &str,
        owes: Owes<'_>,
    ) -> Result<Vec<(String, Vec<u32>)>, StorageError> {
        let frames = self.queued_frames(op_id)?;
        let mut settled = Vec::with_capacity(frames.len());
        if frames.is_empty() {
            return Ok(settled);
        }
        let identity = self.identity_key.read();
        let mut answered = Vec::with_capacity(frames.len());
        self.driver.keys(&mut |keys| {
            settled.clear();
            answered.clear();
            for pushed in &frames {
                let (author, turn) = placed(pushed)?;
                let (units, record) =
                    keys.room_answered(&identity, &pushed.room, (author, turn), &mut |frame| {
                        match owes {
                            Owes::Rows(rows) if rows.is_empty() => Ok(Vec::new()),
                            Owes::Rows(rows) => {
                                crate::room::listed(frame, &pushed.room, &|table, row| {
                                    rows.contains(&(table, row))
                                })
                            }
                            Owes::Whole => crate::room::listed(frame, &pushed.room, &|_, _| true),
                        }
                    })?;
                settled.push((pushed.room.clone(), units));
                if let Some(record) = record {
                    let turn = u64::from(turn);
                    answered.push(((pushed.room.as_str(), author, turn), record));
                }
            }
            Ok(())
        })?;
        // docs/spec/storage/outbox.md, Kept
        let mut items = crate::outbox::ItemRecord::new(&identity);
        for (key, record) in &answered {
            items.framed(*key, record);
        }
        items.unpushed(op_id);
        drop(identity);
        self.driver.outbox_items(items)?;
        let rooms: std::collections::BTreeSet<&str> =
            frames.iter().map(|pushed| pushed.room.as_str()).collect();
        for room in rooms {
            self.origin_delete(
                OriginKind::PushFrames,
                &crate::keyspace::origin::framed_key(room, op_id.as_bytes()),
            )?;
        }
        self.origin_delete(OriginKind::PushRooms, op_id.as_bytes())?;
        Ok(settled)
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
            // docs/spec/mutations/revisions.yaml, Archive, AfterImage
            let reroot = if retain {
                self.archive_after_image(mutation_id, table, local_id, now_ms, settling)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        if !self.row_has_pending_edit(table, local_id)? {
            // docs/spec/mutations/revisions.yaml, AfterImage
            self.fields_kept_apply(table, local_id)?;
            let reroot = if retain {
                self.archive_after_image(mutation_id, table, local_id, now_ms, settling)?
            } else {
                None
            };
            return Ok((reroot, None));
        }
        let projection = self.remote_doc_read(table, local_id)?;
        let accepted = if projection.is_some() {
            self.origin_kept_base(table, local_id, true)?
        } else {
            None
        };
        let saved_held = accepted.as_ref().is_some_and(|(_, held)| *held);
        let accepted_row = accepted.map(|(row, _)| row);
        let reroot = if !retain {
            None
        } else if self.room_rowed(table, local_id)? {
            let image = self.room_archive(
                settling.written(self)?,
                (table, local_id),
                accepted_row.as_ref(),
                (settling.images(self)?.get(table, local_id), &settling.left),
            )?;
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
        let unheaded = projection.is_none();
        let hosted = projection.filter(|_| accepted_row.is_some());
        // docs/spec/sync/pages.yaml, Rejected
        let restored = self.adopt_accepted_row(table, local_id, accepted_row, now_ms, unheaded)?;
        if let Some(head) = hosted.as_ref().filter(|head| saved_held && !head.held) {
            self.remote_doc_write(&RowHead {
                held: true,
                ..head.clone()
            })?;
        }
        // docs/spec/sync/pages.yaml, Release
        if let Some(head) = hosted {
            let identity = self.identity_key.read();
            self.driver.keys(&mut |keys| {
                keys.settled_write(&identity, 0, table, &head.server_document_id)?;
                Ok(())
            })?;
        }
        Ok((reroot, restored))
    }

    /// docs/spec/mutations/revisions.yaml, Archive; docs/spec/sync/pages.yaml, Applied
    pub(in super::super) fn room_archive(
        &self,
        written: &super::super::revision::Written,
        (table, local_id): (&str, &str),
        accepted: Option<&value::Value>,
        (own, left): (Option<&Image>, &super::super::revision::Left),
    ) -> Result<Image, StorageError> {
        let wrote = written.get(table, local_id);
        let deleted = matches!(wrote, Some(super::super::revision::Wrote::Deleted));
        // docs/spec/mutations/revisions.yaml, Archive
        let removed = match accepted {
            Some(_) => None,
            None => self
                .origin_removed(table, local_id)?
                .and_then(|(landed, _)| landed),
        };
        let accepted = accepted.or(removed.as_ref());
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
        let (own, made) = match own {
            Some(Image::Value {
                value: value::Value::Object(own),
                creation_time,
                ..
            }) => (Some(own), *creation_time),
            _ => (None, 0.0),
        };
        let creation_time = match row.remove("_creationTime") {
            Some(value::Value::Float64(created)) => created,
            _ => made,
        };
        row.remove("_id");
        if let Some(super::super::revision::Wrote::Set { set, unset }) = wrote {
            for field in unset {
                row.remove(field);
            }
            for (field, value) in set.iter().filter(|(field, _)| !field.starts_with('_')) {
                row.insert(field, value.clone());
            }
        }
        // docs/spec/mutations/revisions.yaml, Named;
        // docs/spec/mutations/revisions.yaml, Shown
        let merge: Vec<String> = self
            .store()
            .def(table)?
            .merge_fields
            .iter()
            .map(|def| def.field.clone())
            .collect();
        let left = left.of(table, local_id);
        let collaborative = super::super::revision::archive_collaborative(
            &mut row,
            &merge,
            removed.is_some(),
            own,
            &left,
        );
        Ok(Image::Value {
            table: table.to_owned(),
            row_id: local_id.to_owned(),
            value: value::Value::Object(row),
            collaborative,
            creation_time,
        })
    }
}
