use super::{scoped, subviews};
use crate::store::codec::push_seq;
use crate::store::origin::Projection;
use crate::store::remote::ResultDisclosure;
use crate::store::{
    AuthoritativeApplyResult, EmbeddedStore, Ident, Queued, RemoteHeldPage, RemoteMember,
    RemotePageAttempt, RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite,
    RemotePageWriteResult, RemoteSettlementOutcome, RemoteSettlementWrite,
    RemoteSettlementWriteResult, RemoteWork, RowHead, RowKey, StorageError, Txn, Written,
};
use crate::types::{
    Attempt, HeldWritten, IdMap, IdMappingContent, Membership, Origin, OriginKind, PageRow,
    RemoteHeldUnits, RemoteHeldWrite, RemoteVerdicts,
};

/// What a write that moves no row answers.
fn unwritten() -> RemotePageWriteResult {
    RemotePageWriteResult {
        projection: AuthoritativeApplyResult::default(),
        projection_deleted: 0,
        result_changed: None,
        stale: false,
        files: Vec::new(),
        downloads: false,
        fed: Vec::new(),
        tailed: Vec::new(),
        flipped: Vec::new(),
        filed: Vec::new(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(in crate::store) fn missing_envelope() -> StorageError {
    StorageError::IncompatibleStore("a queued push names no envelope".to_owned())
}

scoped! { Remote, Session, Subscription, Envelope, Pending, Settlement, RemoteDoc, RemotePage, PageAttempt, HeldPage, Settled }

subviews!(Remote {
    session: Session,
    subscription: Subscription,
    envelope: Envelope,
    pending: Pending,
    settlement: Settlement,
    doc: RemoteDoc,
    page: RemotePage,
    held: HeldPage,
    settled: Settled,
});

subviews!(RemotePage {
    attempt: PageAttempt,
});

subviews!(PageAttempt {});

impl Subscription<'_> {
    pub fn list(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.membership_subscriptions(&identity))
        })
    }

    pub fn delete(&self, subscription: &str) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            let result = txn.atomic(|| {
                let mut projection = AuthoritativeApplyResult::default();
                let membered = txn.membership_snapshot_write(
                    subscription,
                    Some((&Membership::Whole(Vec::new()), &[], &[])),
                    (false, None),
                    &ResultDisclosure::default(),
                    &mut projection,
                )?;
                // The page's part of its query's result stays, disclosing its rows, until the
                // next write of the result replaces or drops it.
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    // Only a part that still stands is marked: one its result's delete already
                    // took leaves no mark behind it.
                    if let Some(held) = keys.held_page_read(&identity, subscription)?
                        && !held.result_key.is_empty()
                        && keys
                            .result_part_digest(&identity, &held.result_key, &held.position)?
                            .is_some()
                    {
                        keys.result_left_write(&identity, &held.result_key, &held.position)?;
                    }
                    Ok(())
                })?;
                let files = txn.remote_files_drop(subscription)?;
                txn.driver
                    .keys(&mut |keys| keys.page_delete(&identity, subscription))?;
                Ok(RemotePageWriteResult {
                    projection,
                    projection_deleted: membered.deleted,
                    result_changed: None,
                    stale: false,
                    files,
                    downloads: false,
                    fed: Vec::new(),
                    tailed: Vec::new(),
                    flipped: Vec::new(),
                    filed: Vec::new(),
                })
            })?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            Ok(result)
        })
    }
}

impl HeldPage<'_> {
    /// docs/spec/sync/pages.yaml, Untaken: the entries a turn takes up, `units`, land in one
    /// commit, each entry's pages whole or not at all, the last page of each carrying every part;
    /// each unit is answered what its write came to.
    pub fn write(&self, units: &mut dyn RemoteHeldUnits) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let mut clock = None;
            let written = txn.whole(|| {
                let mut at = 0;
                while let Some(unit) = units.unit(at) {
                    unit.written = Some(txn.held_unit(&mut unit.pages, &mut clock)?);
                    at += 1;
                }
                Ok(())
            });
            match written {
                Ok(()) => {}
                // A refused commit took nothing of any entry: the first reports why, and every
                // one is untaken.
                Err(error) if error.refuses() => {
                    let mut error = Some(error);
                    let mut at = 0;
                    while let Some(unit) = units.unit(at) {
                        txn.held_untaken(&unit.pages)?;
                        unit.written = Some(match error.take() {
                            Some(error) => HeldWritten::Refused {
                                at: unit.pages.len().saturating_sub(1),
                                error,
                            },
                            None => HeldWritten::Stale,
                        });
                        at += 1;
                    }
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
            let mut at = 0;
            while let Some(unit) = units.unit(at) {
                if let Some(HeldWritten::Landed(written)) = &unit.written {
                    for result in written {
                        txn.store()
                            .observe_commit_results(&result.projection.committed);
                    }
                }
                at += 1;
            }
            txn.store().observe_clock(clock);
            Ok(())
        })
    }

    /// Every page the store holds, without its prints (docs/spec/sync/pages.yaml, `CatchUp`).
    pub fn list(&self) -> Result<Vec<RemoteHeldPage>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.held_pages(&identity))
        })
    }

    pub fn prints(
        &self,
        subscription: &str,
    ) -> Result<std::sync::Arc<[crate::types::RemotePrint]>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.held_prints(&identity, subscription))
        })
    }

    pub fn ordinal(&self, subscription: &str) -> Result<Option<u64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.membership_page(&identity, subscription))
        })
    }

    /// What `subscription`'s page discloses and holds of `members` (docs/spec/fields/feeds.yaml,
    /// Piece).
    pub fn took(
        &self,
        subscription: &str,
        members: &[&RemoteMember],
    ) -> Result<Vec<PageRow>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let mut took = Vec::new();
                for member in members {
                    let files = keys.file_row_holdings(&identity, subscription, member)?;
                    if !files.is_empty() {
                        took.push(PageRow {
                            member: (*member).clone(),
                            grants: Vec::new(),
                            files,
                        });
                    }
                }
                Ok(took)
            })
        })
    }

    /// Marks the record of each page of `subscriptions` the store still holds as one its device
    /// closes (docs/spec/sync/pages.yaml, Held).
    pub fn close(&self, subscriptions: &[String]) -> Result<RemotePageWriteResult, StorageError> {
        self.closing(subscriptions, true)
    }

    /// Unmarks the pages of `subscriptions` the app holds again before they were let go
    /// (docs/spec/sync/pages.yaml, Held).
    pub fn reopen(&self, subscriptions: &[String]) -> Result<RemotePageWriteResult, StorageError> {
        self.closing(subscriptions, false)
    }

    fn closing(
        &self,
        subscriptions: &[String],
        closing: bool,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    for subscription in subscriptions {
                        keys.held_page_close(&identity, subscription, closing)?;
                    }
                    Ok(())
                })?;
                Ok(unwritten())
            })
        })
    }

    /// Forgets the record of a page another takes the place of, keeping its rows until its
    /// subscription is deleted: a reopened store restores only the pages that are live. Its part of
    /// its query's result is marked left here, before the pages replacing it write theirs, so the
    /// next write of the result replaces or drops it and never a part a replacement wrote.
    pub fn supersede(&self, subscription: &str) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                // The part keeps the page's rows from here on: the subscription that holds them
                // now leaves after the pages replacing it land, while the part stays until the
                // next write of its result.
                let members = txn
                    .driver
                    .keys(&mut |keys| keys.memberships(&identity, subscription))?;
                txn.membership_keep(subscription, &members, &[])?;
                txn.driver.keys(&mut |keys| {
                    let Some(held) = keys.held_page_delete(&identity, subscription)? else {
                        return Ok(());
                    };
                    if !held.result_key.is_empty()
                        && keys
                            .result_part_digest(&identity, &held.result_key, &held.position)?
                            .is_some()
                    {
                        keys.result_left_write(&identity, &held.result_key, &held.position)?;
                    }
                    Ok(())
                })?;
                Ok(unwritten())
            })
        })
    }
}

impl Envelope<'_> {
    /// The queued push after the one `previous` names by its commit sequence and mutation id, or
    /// the front when it names none, as the push lane sends it: each image what its write changed
    /// against its row's queued base, never rebuilt whole. None past the barrier: those wait for
    /// the call the deployment answers in its place (docs/spec/mutations/online.yaml, Barrier).
    pub fn after(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let barrier = self.barrier();
        Ok(self
            .store
            .read(|txn| txn.push_envelope_after(previous))?
            .filter(|queued| barrier.is_none_or(|barrier| queued.push.commit_seq <= barrier)))
    }

    /// The queued push after the one `previous` names, or the front, as [`Self::after`] reads it,
    /// but each image rebuilt whole: its row's queued base with what its write changed.
    pub fn whole(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let barrier = self.barrier();
        Ok(self
            .store
            .read(|txn| txn.push_whole_after(previous))?
            .filter(|queued| barrier.is_none_or(|barrier| queued.push.commit_seq <= barrier)))
    }

    /// The queued push `mutation_id`, as [`Self::after`] reads it; none once it left the queue.
    pub fn push(&self, mutation_id: &str) -> Result<Option<crate::push::Push>, StorageError> {
        self.store.read(|txn| txn.queued_push_sent(mutation_id))
    }

    /// Whether a queued push follows the one `previous` names, without reading it.
    pub fn follows(&self, previous: (i64, &str)) -> Result<bool, StorageError> {
        self.store
            .read(|txn| Ok(txn.push_after(Some(previous))?.is_some()))
    }

    pub fn last(&self) -> Result<Option<(i64, String)>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.remote_last(&identity))
        })
    }

    /// The lowest and the highest commit sequence the queued pushes hold: none, and 0, for an
    /// empty queue.
    pub fn span(&self) -> Result<(Option<i64>, i64), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                Ok((
                    keys.remote_seq_low(&identity)?,
                    keys.remote_seq_high(&identity)?,
                ))
            })
        })
    }

    /// The mutation id of the first queued push past commit sequence `commit_seq`.
    pub fn past(&self, commit_seq: i64) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.remote_past(&identity, commit_seq))
        })
    }

    /// The commit sequence of the queued push `mutation_id`, while it is queued.
    pub fn seq(&self, mutation_id: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let Some(bytes) = keys.origin_bytes_read(
                    &identity,
                    OriginKind::PushEnvelope as i64,
                    mutation_id.as_bytes(),
                )?
                else {
                    return Ok(None);
                };
                let commit_seq = push_seq(&bytes)?;
                Ok(keys
                    .remote_read(&identity, commit_seq)?
                    .filter(|header| header.mutation_id == mutation_id)
                    .map(|_| commit_seq))
            })
        })
    }

    /// The worker whose page made the queued push `mutation_id`, when a follower's did.
    pub fn author(&self, mutation_id: &str) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let record = txn.driver.keys(&mut |keys| {
                keys.origin_read(
                    keys.generation,
                    &identity,
                    OriginKind::PushAuthor as i64,
                    mutation_id.as_bytes(),
                )
            })?;
            match record
                .map(|record| Origin::decode(record.kind, &record.payload))
                .transpose()?
            {
                Some(Origin::PushAuthor(worker)) => Ok(Some(worker)),
                _ => Ok(None),
            }
        })
    }

    /// Holds back every queued push past commit sequence `barrier`, or none.
    pub fn hold(&self, barrier: Option<i64>) {
        self.store.barrier.write(barrier);
    }

    /// The commit sequence no queued push past is sent, while one is held.
    #[must_use]
    pub fn barrier(&self) -> Option<i64> {
        self.store.barrier.read()
    }
}

impl Txn<'_> {
    /// docs/spec/sync/pages.yaml, Attempt: the attempt a write of `page_id` under `subscription`
    /// stands for, refused while another stands unresolved, and whether the store already holds
    /// the page under its receipt or the attempt itself, so nothing need record it.
    fn page_attempt(
        &self,
        subscription: &str,
        page_id: &str,
    ) -> Result<(RemotePageAttempt, bool), StorageError> {
        let owner = self.store().owner();
        RemotePageAttempt {
            subscription: subscription.to_owned(),
            page_id: page_id.to_owned(),
            previous_page_id: None,
            state: Attempt::Staged { by: owner },
        }
        .decode()?;
        let (previous, existing) = self.page_state(subscription)?;
        let previous = previous.map(|receipt| receipt.page_id);
        let held = existing.is_none() && previous.as_deref() == Some(page_id);
        if let Some(existing) = existing {
            if existing.page_id == page_id {
                match existing.state {
                    Attempt::Staged { by } if by != owner => {
                        return Err(StorageError::Unsatisfiable(
                            "remote page attempt belongs to a previous store instance".to_owned(),
                        ));
                    }
                    Attempt::Staged { .. } => return Ok((existing, true)),
                    Attempt::Repull => {}
                }
            }
            if previous.as_deref() != Some(existing.page_id.as_str())
                && !(existing.state == Attempt::Repull && previous == existing.previous_page_id)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote page attempt is unresolved".to_owned(),
                ));
            }
        }
        // A page the store already holds under this receipt resolves as applied whether or not
        // the attempt lands, so it names no previous page to fall back to.
        let attempt = RemotePageAttempt {
            subscription: subscription.to_owned(),
            page_id: page_id.to_owned(),
            previous_page_id: previous.filter(|previous| previous != page_id),
            state: Attempt::Staged { by: owner },
        };
        attempt.decode()?;
        Ok((attempt, held))
    }

    /// docs/spec/sync/pages.yaml, Untaken: one entry's pages, landed under a savepoint of the
    /// turn's transaction, or taken back alone and recorded as attempts. A page write whose
    /// receipt names a page other than the one the store holds clears its attempt in the same
    /// commit (docs/spec/sync/pages.yaml, Attempt).
    fn held_unit(
        &self,
        pages: &mut [RemoteHeldWrite],
        clock: &mut Option<i64>,
    ) -> Result<HeldWritten, StorageError> {
        let mut checked = 0;
        let mut at = 0;
        let mut reached = None;
        let landed = self.unit(|| {
            for held in pages.iter() {
                self.page_attempt(&held.page.subscription, &held.receipt.page_id)?;
                checked += 1;
            }
            for (place, held) in pages.iter().enumerate() {
                at = place;
                if held.record.subscription != held.page.subscription {
                    return Err(StorageError::Invariant(
                        "a held page's record names another subscription".to_owned(),
                    ));
                }
                if held.page.subscription.is_empty() {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull subscription must not be empty".to_owned(),
                    ));
                }
                held.receipt.decode()?;
                self.validate_remote_pull(&held.page)?;
            }
            let mut written = Vec::with_capacity(pages.len());
            for (place, held) in pages.iter_mut().enumerate() {
                at = place;
                let results = std::mem::take(&mut held.page.results);
                let projections = std::mem::take(&mut held.page.projections);
                reached = reached.max(EmbeddedStore::authoritative_clock(&projections));
                let result = self.remote_page_write(&held.page, projections, &results, false)?;
                if result.stale {
                    return Ok(None);
                }
                let identity = self.identity_key.read();
                let over = match &held.page.members {
                    Membership::Changed { over, .. } => Some(&**over),
                    Membership::Whole(_) => None,
                };
                self.driver.keys(&mut |keys| {
                    keys.held_page_land(&identity, &held.record, &held.receipt.page_id, over)
                })?;
                written.push(result);
            }
            Ok(Some(written))
        });
        match landed {
            Ok(Some(written)) => {
                *clock = (*clock).max(reached);
                Ok(HeldWritten::Landed(written))
            }
            Ok(None) => {
                self.held_untaken(pages)?;
                Ok(HeldWritten::Stale)
            }
            Err(error) if error.refuses() => {
                if checked < pages.len() {
                    at = checked;
                }
                self.held_untaken(&pages[..checked])?;
                Ok(HeldWritten::Refused { at, error })
            }
            Err(error) => Err(error),
        }
    }

    /// docs/spec/sync/pages.yaml, Attempt
    fn held_untaken(&self, pages: &[RemoteHeldWrite]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                for held in pages {
                    let subscription = &held.page.subscription;
                    let page_id = &held.receipt.page_id;
                    let attempt = match keys.page_state(&identity, subscription)? {
                        (_, Some(attempt)) => attempt,
                        (receipt, None) => RemotePageAttempt {
                            subscription: subscription.clone(),
                            page_id: page_id.clone(),
                            previous_page_id: receipt.filter(|receipt| receipt != page_id),
                            state: Attempt::Repull,
                        },
                    };
                    keys.page_attempt_write(
                        &identity,
                        &RemotePageAttempt {
                            state: Attempt::Repull,
                            ..attempt
                        },
                    )?;
                }
                Ok(())
            })
        })
    }

    fn page_forget(&self, subscription: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.page_forget(&identity, subscription))
    }

    /// The receipt and attempt `subscription`'s record holds, in one read.
    fn page_state(
        &self,
        subscription: &str,
    ) -> Result<(Option<RemotePageReceipt>, Option<RemotePageAttempt>), StorageError> {
        let identity = self.identity_key.read();
        let (receipt, attempt) = self
            .driver
            .keys(&mut |keys| keys.page_state(&identity, subscription))?;
        let receipt = receipt.map(|page_id| RemotePageReceipt { page_id });
        if let Some(receipt) = &receipt {
            receipt.decode().map_err(|_| {
                StorageError::IncompatibleStore("invalid remote page receipt".to_owned())
            })?;
        }
        Ok((receipt, attempt))
    }

    /// The mutation id of the queued push after `previous`, or of the front.
    fn push_after(&self, previous: Option<(i64, &str)>) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.remote_queued(&identity, previous.map(|(commit_seq, _)| commit_seq), 1)
            })?
            .pop()
            .map(|(_, mutation_id)| mutation_id))
    }

    fn push_whole_after(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        self.push_queued_after(previous, Self::queued_push)
    }

    fn push_envelope_after(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        self.push_queued_after(previous, Self::queued_push_sent)
    }

    fn push_queued_after(
        &self,
        previous: Option<(i64, &str)>,
        push: fn(&Self, &str) -> Result<Option<crate::push::Push>, StorageError>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let Some(mutation_id) = self.push_after(previous)? else {
            return Ok(None);
        };
        let reads = self.queued_reads(&mutation_id)?;
        let unfolded = self.held_unfolded(&reads)?;
        let frames = self.queued_frames(&mutation_id)?;
        let swaps = self.queued_swaps(&mutation_id)?;
        push(self, &mutation_id)?
            .map(|push| crate::types::QueuedPush {
                push,
                reads,
                unfolded,
                frames,
                swaps,
            })
            .ok_or_else(missing_envelope)
            .map(Some)
    }
}

impl Pending<'_> {
    /// The pushes queued and not yet settled, which Convex's connection state counts in flight.
    pub fn queued(&self) -> Result<Queued, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let count = keys.remote_pending(&identity)?;
                Ok(Queued {
                    count,
                    since: if count == 0 {
                        None
                    } else {
                        keys.remote_oldest(&identity)?
                    },
                })
            })
        })
    }

    pub fn read(&self) -> Result<RemoteWork, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let mutations = txn
                .driver
                .keys(&mut |keys| keys.remote_pending(&identity))?;
            let uploads = txn.driver.keys(&mut |keys| keys.upload_count(&identity))?;
            Ok(RemoteWork {
                mutations,
                settlements: 0,
                uploads,
            })
        })
    }
}

impl Settlement<'_> {
    pub fn write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        Ok(self.settle(settlement, None)?.0)
    }

    /// [`Self::write`], with `verdicts`, those of the held records the push carried, answered in
    /// its commit (docs/spec/fields/log.yaml, Prepared): what the verdicts wrote beside.
    pub fn answer(
        &self,
        settlement: &RemoteSettlementWrite,
        verdicts: &mut dyn RemoteVerdicts,
    ) -> Result<(RemoteSettlementWriteResult, Written), StorageError> {
        self.settle(settlement, Some(verdicts))
    }

    #[inline(never)]
    fn settle(
        &self,
        settlement: &RemoteSettlementWrite,
        verdicts: Option<&mut dyn RemoteVerdicts>,
    ) -> Result<(RemoteSettlementWriteResult, Written), StorageError> {
        self.store.read(|txn| {
            txn.store().validate_remote_push_settlement(settlement)?;
            let (result, written) = txn
                .atomic(|| {
                    let result = txn.remote_settlement_write(settlement)?;
                    let written = match verdicts {
                        Some(verdicts) => txn.held_verdicts(verdicts)?,
                        None => Written::default(),
                    };
                    Ok((result, written))
                })
                .inspect_err(|_| txn.fields_forget())?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            let projections = match &settlement.outcome {
                RemoteSettlementOutcome::Applied { projections, .. }
                | RemoteSettlementOutcome::Rejected { projections, .. } => projections,
            };
            txn.store().observe_authoritative_clocks(projections);
            Ok((result, written))
        })
    }
}

impl RemoteDoc<'_> {
    pub fn read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.remote_doc_read(table, local_document_id)
        })
    }

    /// Whether the device changed the row since the deployment last answered it, or holds it
    /// though no page projected it (docs/spec/queries/watches.yaml, Unsettled). A row it holds
    /// neither way, one a release took or none ever disclosed, is no write of its own.
    pub fn changed(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            Ok(txn.row_has_pending_edit(table, local_document_id)?
                || (txn.remote_doc_read(table, local_document_id)?.is_none()
                    && txn.doc_has(table, local_document_id)?))
        })
    }

    /// docs/spec/queries/watches.yaml, Unreturned: the rows a write of this device left pending
    /// that a page of the result at `key` withholds.
    pub fn withheld(&self, key: &str) -> Result<Vec<RowKey>, StorageError> {
        self.store.read(|txn| {
            let mut withheld = Vec::new();
            for member in txn.result_withheld_members(key)? {
                let Some(document_id) =
                    txn.local_id_for_server(&member.table, &member.server_document_id)?
                else {
                    continue;
                };
                if txn.row_has_pending_edit(&member.table, &document_id)? {
                    withheld.push(RowKey {
                        table: member.table,
                        document_id,
                    });
                }
            }
            Ok(withheld)
        })
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub fn pages(&self, key: &str) -> Result<Vec<u64>, StorageError> {
        self.store.read(|txn| txn.result_withholding(key))
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub fn withholding(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Vec<u64>, StorageError> {
        self.store
            .read(|txn| txn.row_withholding(table, local_document_id))
    }

    pub fn named(&self, table: &str, hosted_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.withheld_row_held(&identity, table, hosted_id))
        })
    }

    /// docs/spec/queries/watches.yaml, Named: whether the row a mapping names is withheld, no page
    /// returns it and no write of this device stands on it; or a room's departure withholds it
    /// (docs/spec/fields/disclosure.yaml, Withheld).
    pub fn unstored(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            if txn.room_withheld(table, local_document_id)? {
                return Ok(true);
            }
            let Some(IdMap {
                mapping: IdMappingContent::Mapped { convex_id },
                ..
            }) = txn.id_read(table, local_document_id)?
            else {
                return Ok(false);
            };
            let identity = txn.identity_key.read();
            let held = txn.driver.keys(&mut |keys| {
                Ok(keys.withheld_row_held(&identity, table, &convex_id)?
                    && !keys.membership_row_held(&identity, table, &convex_id, None)?)
            })?;
            Ok(held && !txn.row_has_pending_edit(table, local_document_id)?)
        })
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub fn answered(
        &self,
        table: &str,
        ids: &[String],
    ) -> Result<Vec<(String, value::Value)>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            let mut answered = Vec::new();
            for id in ids {
                if let Some(Projection {
                    head: Some(_),
                    row: Some(mut row),
                    ..
                }) = txn.origin_projection(table, id)?
                {
                    txn.refs_named(&mut row)?;
                    answered.push((id.clone(), row));
                }
            }
            Ok(answered)
        })
    }

    /// The row the server last accepted for a projected row, if it was ever projected.
    pub fn base(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            if txn.remote_doc_read(table, local_document_id)?.is_none() {
                return Ok(None);
            }
            txn.origin_accepted_row(table, local_document_id)
        })
    }
}

impl RemotePage<'_> {
    pub fn write(&self, mut pull: RemotePageWrite) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            if pull.subscription.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "remote pull subscription must not be empty".to_owned(),
                ));
            }
            txn.validate_remote_pull(&pull)?;
            let results = std::mem::take(&mut pull.results);
            let projections = std::mem::take(&mut pull.projections);
            let clock = EmbeddedStore::authoritative_clock(&projections);
            let result = txn.atomic(|| {
                let result = txn.remote_page_write(&pull, projections, &results, true)?;
                if !result.stale {
                    txn.page_forget(&pull.subscription)?;
                }
                Ok(result)
            })?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            txn.store().observe_clock(clock);
            Ok(result)
        })
    }
}

impl PageAttempt<'_> {
    pub fn list(
        &self,
        after: &str,
        num_items: usize,
    ) -> Result<Vec<RemotePageAttempt>, StorageError> {
        if !(1..=64).contains(&num_items) {
            return Err(StorageError::Unsatisfiable(
                "remote page attempt list requires 1 to 64 items".to_owned(),
            ));
        }
        let limit = i64::try_from(num_items).map_err(|_| {
            StorageError::Unsatisfiable("remote page attempt list size is out of range".to_owned())
        })?;
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let limit = usize::try_from(limit).unwrap_or(0);
            txn.driver
                .keys(&mut |keys| keys.page_attempts(&identity, Some(after), limit))
        })
    }

    pub fn write(
        &self,
        subscription: &str,
        page_id: &str,
    ) -> Result<RemotePageAttempt, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let (attempt, held) = txn.page_attempt(subscription, page_id)?;
                if !held {
                    let identity = txn.identity_key.read();
                    txn.driver
                        .keys(&mut |keys| keys.page_attempt_write(&identity, &attempt))?;
                }
                Ok(attempt)
            })
        })
    }

    pub fn resolve(
        &self,
        subscription: &str,
    ) -> Result<Option<RemotePageAttemptResolution>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                // An attempt this instance made resolves here too: an instance that lost a
                // commit's outcome ends and is reopened, so a live one's receipt is the truth.
                let (receipt, Some(attempt)) = txn.page_state(subscription)? else {
                    return Ok(None);
                };
                let receipt = receipt.map(|receipt| receipt.page_id);
                let resolution = if receipt.as_deref() == Some(attempt.page_id.as_str()) {
                    RemotePageAttemptResolution::Applied
                } else if receipt == attempt.previous_page_id {
                    RemotePageAttemptResolution::NotApplied
                } else {
                    return Err(StorageError::IncompatibleStore(
                        "remote page attempt receipt differs from both attempted and previous page"
                            .to_owned(),
                    ));
                };
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    if resolution == RemotePageAttemptResolution::Applied {
                        keys.page_attempt_delete(&identity, subscription)
                    } else {
                        keys.page_attempt_write(
                            &identity,
                            &RemotePageAttempt {
                                state: Attempt::Repull,
                                ..attempt.clone()
                            },
                        )
                    }
                })?;
                Ok(Some(resolution))
            })
        })
    }
}

/// The core's Convex session, one for its life as Convex's client keeps one for its own: its id,
/// and the request id the next request is numbered from, held by the store instance the core
/// opens and taken over by the one it reopens (`follow`). The deployment knows a mutation by the
/// two together (convex-backend `crates/model/src/session_requests`) and answers a second request
/// under them with the first's outcome without running it, so a mutation sent again under them,
/// by any driver of the core, runs once, and no request id is numbered twice under the id. The id
/// is minted at the open and never written: a copy of the store's files, restored and opened again,
/// holds none of it, so it never numbers a request its original numbered
/// (docs/spec/sync/hosted.yaml, Unwritten).
impl Session<'_> {
    /// The session's id and the request id it numbers from.
    #[must_use]
    pub fn open(&self) -> ([u8; 16], u32) {
        self.store.session.read()
    }

    /// Records that request ids below `next` are numbered: one later driver numbers after them.
    pub fn advance(&self, next: u32) {
        let mut session = self.store.session.lock();
        session.1 = session.1.max(next);
    }

    /// Takes over `session`, as `open` read it from the instance this one reopens.
    pub fn follow(&self, session: ([u8; 16], u32)) {
        self.store.session.write(session);
    }
}

impl Settled<'_> {
    /// Releases the rows applied settlements wrote at or before `through` that no held query
    /// lists and no pending write of the device holds, reading at most `limit` of them; answers
    /// what it changed, whether any still wait, and whether it read all `limit`, so more may be
    /// due through `through`.
    pub fn release(
        &self,
        through: i64,
        limit: usize,
    ) -> Result<(AuthoritativeApplyResult, bool, bool), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.remote_settled_release(through, limit)))
    }

    /// docs/spec/queries/watches.yaml, `OwnWrites`
    pub fn written(&self, tables: &[&str], after: i64) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            for table in tables {
                Ident::decode(table)?;
            }
            txn.remote_settled_written(tables, after)
        })
    }

    /// The commit of the newest applied write of this device holding the row `hosted`
    /// (docs/spec/sync/pages.yaml, Applied).
    pub fn at(&self, table: &str, hosted: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.remote_settled_at(table, hosted)
        })
    }
}
