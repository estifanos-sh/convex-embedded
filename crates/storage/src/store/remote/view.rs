use crate::store::held::RemoteVerdicts;
use std::ops::Bound;

use crate::keyspace::counts::Count;
use crate::store::codec::push_seq;
use crate::store::origin::Projection;
use crate::store::receivers::{scoped, subviews};
use crate::store::remote::{Located, ResultDisclosure};
use crate::store::{
    AuthoritativeApplyResult, EmbeddedStore, Ident, Queued, RemoteHeldPage, RemotePageAttempt,
    RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite, RemotePageWriteResult,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, RemoteWork,
    RowHead, StorageError, Txn, Written,
};
use crate::types::{Attempt, HeldWritten, Membership, Origin, OriginKind, RemoteHeldWrite};

fn unwritten() -> RemotePageWriteResult {
    RemotePageWriteResult {
        projection: AuthoritativeApplyResult::default(),
        projection_deleted: 0,
        result_changed: None,
        stale: false,
        files: Vec::new(),
        downloads: false,
        filed: Vec::new(),
        paired: Vec::new(),
        unlisted: Vec::new(),
        landed: Vec::new(),
        named: Vec::new(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(in crate::store) fn missing_envelope() -> StorageError {
    StorageError::corrupt(
        "a queued push record",
        "a queued push names no envelope".to_owned(),
    )
}

scoped! { Remote, Session, Barrier, Subscription, Envelope, Pending, Settlement, RemoteDoc, RemotePage, PageAttempt, HeldPage, Settled }

subviews!(Remote {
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
                    Some(&Membership::Whole(std::sync::Arc::from([]))),
                    false,
                    (&ResultDisclosure::default(), &Located::default()),
                    &mut projection,
                )?;
                // docs/spec/storage/layout.md, Parts
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    // docs/spec/storage/layout.md, Parts
                    if let Some(held) = keys.held_page_read(&identity, subscription)?
                        && !held.result_key.is_empty()
                        && keys
                            .result_part_digest(&identity, &held.result_key, &held.position)?
                            .is_some()
                    {
                        keys.result_left_write(&identity, &held.result_key, &held.position, true)?;
                    }
                    Ok(())
                })?;
                txn.driver
                    .keys(&mut |keys| keys.page_delete(&identity, subscription))?;
                Ok(RemotePageWriteResult {
                    projection,
                    projection_deleted: membered.deleted,
                    unlisted: membered.unlisted,
                    ..unwritten()
                })
            })?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            Ok(result)
        })
    }
}

impl HeldPage<'_> {
    /// docs/spec/sync/pages.yaml, Untaken
    #[cfg(feature = "counters")]
    pub fn untake(&self) {
        self.store.driver.untake();
    }

    /// docs/spec/sync/pages.yaml, Untaken
    pub fn write(&self, units: &[&[RemoteHeldWrite]]) -> Result<Vec<HeldWritten>, StorageError> {
        self.store.read(|txn| {
            let mut clock = None;
            let written = txn.whole(|| {
                units
                    .iter()
                    .map(|pages| txn.held_unit(pages, &mut clock))
                    .collect::<Result<Vec<_>, _>>()
            });
            let outcomes = match written {
                Ok(outcomes) => outcomes,
                Err(error) if error.refuses() => {
                    let mut error = Some(error);
                    return units
                        .iter()
                        .map(|pages| {
                            txn.held_untaken(pages)?;
                            Ok(match error.take() {
                                Some(error) => HeldWritten::Refused {
                                    at: pages.len().saturating_sub(1),
                                    error,
                                },
                                None => HeldWritten::Stale,
                            })
                        })
                        .collect();
                }
                Err(error) => return Err(error),
            };
            for unit in &outcomes {
                if let HeldWritten::Landed(written) = unit {
                    for result in written {
                        txn.store()
                            .observe_commit_results(&result.projection.committed);
                    }
                }
            }
            txn.store().observe_clock(clock);
            Ok(outcomes)
        })
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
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

    /// docs/spec/sync/pages.yaml, Swap
    pub fn supersede(&self, subscription: &str) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                // docs/spec/storage/layout.md, Parts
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
                        keys.result_left_write(&identity, &held.result_key, &held.position, true)?;
                    }
                    Ok(())
                })?;
                Ok(unwritten())
            })
        })
    }
}

impl Envelope<'_> {
    /// docs/spec/storage/lsm.yaml, Versioned, Transacted; docs/spec/sync/auth/partitions.yaml, Clear
    pub fn version(&self) -> Result<Option<([u8; 16], u64)>, StorageError> {
        let owner = self
            .store
            .read(|txn| Ok::<_, StorageError>(txn.store().owner()))?;
        Ok(self.store.driver.version()?.map(|commits| (owner, commits)))
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub fn after(
        &self,
        previous: Option<i64>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let barrier = self.store.barrier.read();
        Ok(self
            .store
            .read(|txn| txn.push_whole_after(previous.map_or(Bound::Unbounded, Bound::Excluded)))?
            .filter(|queued| barrier.is_none_or(|barrier| queued.push.commit_seq <= barrier)))
    }

    pub fn whole(
        &self,
        from: Bound<i64>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        self.store.read(|txn| txn.push_whole_after(from))
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub fn borne(&self, from: Bound<i64>) -> Result<Option<crate::types::Borne>, StorageError> {
        self.store.read(|txn| txn.push_borne_after(from))
    }

    pub fn push(&self, mutation_id: &str) -> Result<Option<crate::push::Push>, StorageError> {
        self.store.read(|txn| txn.queued_push(mutation_id))
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub fn resealing(&self, mutation_id: &str) -> Result<Option<crate::push::Push>, StorageError> {
        self.store.read(|txn| txn.queued_push(mutation_id))
    }

    /// docs/spec/sync/keys.yaml, Resealed
    pub fn resealed(
        &self,
        mutation_id: &str,
        swaps: &[(Vec<u8>, Vec<u8>)],
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.queued_resealed(mutation_id, swaps)))
    }

    /// docs/spec/storage/outbox.md, Seals
    pub fn seals(&self, mutation_id: &str) -> Result<Vec<crate::types::SealEntry>, StorageError> {
        self.store
            .read(|txn| Ok(txn.queued_seals(mutation_id)?.entries))
    }

    /// docs/spec/storage/outbox.md, Seals
    #[cfg(feature = "counters")]
    pub fn seals_kept(&self, mutation_id: &str) -> Result<crate::types::Seals, StorageError> {
        self.store.read(|txn| txn.queued_seals(mutation_id))
    }

    pub fn follows(&self, previous: i64) -> Result<bool, StorageError> {
        self.store
            .read(|txn| Ok(txn.push_after(Bound::Excluded(previous))?.is_some()))
    }

    pub fn last(&self) -> Result<Option<(i64, String)>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.remote_last(&identity))
        })
    }

    pub fn front(&self) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.remote_seq_low(&identity))
        })
    }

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

    pub fn past(&self, commit_seq: i64) -> Result<Option<(i64, String)>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.remote_past(&identity, commit_seq))
        })
    }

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
}

impl Barrier<'_> {
    /// docs/spec/mutations/online.yaml, Barrier
    pub fn hold(&self, barrier: Option<i64>) {
        self.store.barrier.write(barrier);
    }

    /// docs/spec/mutations/online.yaml, Barrier
    #[must_use]
    pub fn read(&self) -> Option<i64> {
        self.store.barrier.read()
    }
}

impl Txn<'_> {
    /// docs/spec/sync/pages.yaml, Attempt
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
        // docs/spec/sync/pages.yaml, Attempt
        let attempt = RemotePageAttempt {
            subscription: subscription.to_owned(),
            page_id: page_id.to_owned(),
            previous_page_id: previous.filter(|previous| previous != page_id),
            state: Attempt::Staged { by: owner },
        };
        attempt.decode()?;
        Ok((attempt, held))
    }

    /// docs/spec/sync/pages.yaml, Untaken, Attempt
    fn held_unit(
        &self,
        pages: &[RemoteHeldWrite],
        clock: &mut Option<i64>,
    ) -> Result<HeldWritten, StorageError> {
        let mut checked = 0;
        let mut at = 0;
        let mut reached = None;
        let landed = self.unit(|| {
            for held in pages {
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
            for (place, held) in pages.iter().enumerate() {
                at = place;
                reached = reached.max(EmbeddedStore::authoritative_clock(&held.page.projections));
                if !self.membership_lent(&held.page, held.lent.as_deref())? {
                    return Ok(None);
                }
                // docs/spec/storage/layout.md, Assets
                let part = pages
                    .last()
                    .and_then(|last| {
                        (last.page.results.iter())
                            .find(|part| part.position == held.record.position)
                    })
                    .map(|part| (part.key.as_str(), part.position.as_str()));
                let result = self.remote_page_write(&held.page, part, false)?;
                if result.stale {
                    return Ok(None);
                }
                let identity = self.identity_key.read();
                self.driver.keys(&mut |keys| {
                    keys.held_page_land(
                        &identity,
                        &held.record,
                        &held.receipt.page_id,
                        held.page.kept,
                    )
                })?;
                written.push(result);
            }
            #[cfg(feature = "counters")]
            if self.driver.untaken() {
                return Ok(None);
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
                StorageError::corrupt(
                    "a queued push record",
                    "invalid remote page receipt".to_owned(),
                )
            })?;
        }
        Ok((receipt, attempt))
    }

    pub(in crate::store) fn push_after(
        &self,
        from: Bound<i64>,
    ) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.remote_queued(&identity, from, 1))?
            .pop()
            .map(|(_, mutation_id)| mutation_id))
    }

    /// docs/spec/sync/push.yaml, Latest
    fn push_next_after(&self, from: Bound<i64>) -> Result<Option<Next>, StorageError> {
        Ok(self.push_after(from)?.map(|mutation_id| {
            let latest = self
                .driver
                .latest
                .get(&mutation_id, self.driver.generation());
            latest.map_or(Next::Stored(mutation_id), Next::Latest)
        }))
    }

    fn push_whole_after(
        &self,
        from: Bound<i64>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let mutation_id = match self.push_next_after(from)? {
            None => return Ok(None),
            Some(Next::Stored(mutation_id)) => mutation_id,
            Some(Next::Latest(kept)) => {
                let unfolded = self.held_unfolded(&kept.reads)?;
                return Ok(Some(crate::types::QueuedPush {
                    unfolded,
                    ..crate::types::QueuedPush::clone(&kept)
                }));
            }
        };
        #[cfg(feature = "counters")]
        let _read = crate::Phase::enter("dispatch: queued read");
        #[cfg(feature = "counters")]
        crate::Walked::enter();
        let records = self.queued_records(&mutation_id)?;
        let unfolded = self.held_unfolded(&records.reads)?;
        // docs/spec/storage/migration.md, Policy
        let Some(push) = records.push else {
            return if self.queued_push_stands(&mutation_id)? {
                Ok(None)
            } else {
                Err(missing_envelope())
            };
        };
        let push = self.queued_reread(push)?;
        #[cfg(feature = "counters")]
        crate::Walked::leave();
        Ok(Some(crate::types::QueuedPush {
            push,
            reads: records.reads,
            shown: records.shown,
            unfolded,
            frames: records.frames,
            sealed: records.sealed,
            crossed: records.crossed,
        }))
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn push_borne_after(
        &self,
        from: Bound<i64>,
    ) -> Result<Option<crate::types::Borne>, StorageError> {
        let mutation_id = match self.push_next_after(from)? {
            None => return Ok(None),
            Some(Next::Latest(kept)) => return Ok(Some(borne(&kept.push))),
            Some(Next::Stored(mutation_id)) => mutation_id,
        };
        Ok(self.queued_uncut(&mutation_id)?.as_ref().map(borne))
    }
}

/// docs/spec/sync/push.yaml, Latest
enum Next {
    Latest(std::sync::Arc<crate::types::QueuedPush>),
    Stored(String),
}

/// docs/spec/sync/keys.yaml, Borne
fn borne(push: &crate::push::Push) -> crate::types::Borne {
    let deleted = push.after_images.iter().filter_map(|image| match image {
        crate::push::Image::Deleted { table, row_id } => Some((table.clone(), row_id.clone())),
        crate::push::Image::Value { .. } => None,
    });
    crate::types::Borne {
        seq: push.commit_seq,
        counter: push.counter,
        inserts: push.inserts.clone(),
        deleted: deleted.collect(),
    }
}

impl Pending<'_> {
    /// docs/spec/sync/status.yaml, Inflight
    pub fn queued(&self) -> Result<Queued, StorageError> {
        self.store.read(|txn| {
            txn.driver.keys(&mut |keys| {
                let mut queued = Queued::default();
                for (identity, count) in keys.count_partitions(Count::Envelopes)? {
                    let oldest = keys.remote_oldest(&identity)?;
                    queued.count = queued.count.saturating_add(count);
                    queued.since = queued.since.into_iter().chain(oldest).min();
                }
                Ok(queued)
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

    /// docs/spec/fields/log.yaml, Prepared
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
            let (result, written) = txn.atomic(|| {
                let result = txn.remote_settlement_write(settlement)?;
                let written = match verdicts {
                    Some(verdicts) => txn.held_verdicts(verdicts)?,
                    None => Written::default(),
                };
                Ok((result, written))
            })?;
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

    /// docs/spec/queries/watches.yaml, Unsettled
    pub fn changed(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            Ok(txn.row_has_pending_edit(table, local_document_id)?
                || (txn.remote_doc_read(table, local_document_id)?.is_none()
                    && txn.doc_has(table, local_document_id)?))
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub fn quiet(&self, table: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.quiet(table)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/sync/peers.yaml, Overlaid
    pub fn rendered(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.room_rowed(table, local_document_id)
        })
    }

    /// docs/spec/queries/watches.yaml, Named; docs/spec/fields/disclosure.yaml, Withheld
    pub fn unstored(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.room_withheld(table, local_document_id))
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
                    row: Some(row),
                    ..
                }) = txn.origin_projection(table, id)?
                {
                    answered.push((id.clone(), row));
                }
            }
            Ok(answered)
        })
    }

    /// docs/spec/fields/log.yaml, Collected
    pub fn deleted(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.origin_deleted(table, local_document_id))
    }

    /// docs/spec/mutations/revisions.yaml, Archive
    #[cfg(feature = "counters")]
    pub fn removed_landed(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        self.store.read(|txn| {
            Ok(txn
                .origin_removed(table, local_document_id)?
                .and_then(|(landed, _)| landed))
        })
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub fn sent(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            Ok(txn
                .origin_answered_row(table, local_document_id)?
                .map(|(row, _)| row))
        })
    }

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
    pub fn write(
        &self,
        pull: impl std::borrow::Borrow<RemotePageWrite>,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.write_page(pull.borrow())
    }

    fn write_page(&self, pull: &RemotePageWrite) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            if pull.subscription.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "remote pull subscription must not be empty".to_owned(),
                ));
            }
            txn.validate_remote_pull(pull)?;
            let clock = EmbeddedStore::authoritative_clock(&pull.projections);
            let result = txn.atomic(|| {
                let part = pull
                    .results
                    .first()
                    .map(|part| (part.key.as_str(), part.position.as_str()));
                let result = txn.remote_page_write(pull, part, true)?;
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
                // docs/spec/sync/pages.yaml, Attempt
                let (receipt, Some(attempt)) = txn.page_state(subscription)? else {
                    return Ok(None);
                };
                let receipt = receipt.map(|receipt| receipt.page_id);
                let resolution = if receipt.as_deref() == Some(attempt.page_id.as_str()) {
                    RemotePageAttemptResolution::Applied
                } else if receipt == attempt.previous_page_id {
                    RemotePageAttemptResolution::NotApplied
                } else {
                    return Err(StorageError::corrupt(
                        "a queued push record",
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

/// docs/spec/sync/hosted.yaml, Unwritten
impl Session<'_> {
    #[must_use]
    pub fn open(&self) -> ([u8; 16], u32) {
        self.store.session.read()
    }

    pub fn advance(&self, next: u32) {
        let mut session = self.store.session.lock();
        session.1 = session.1.max(next);
    }

    pub fn follow(&self, session: ([u8; 16], u32)) {
        self.store.session.write(session);
    }
}

impl Settled<'_> {
    /// docs/spec/sync/pages.yaml, Applied
    pub fn release(
        &self,
        through: i64,
        limit: usize,
        dormant: &dyn Fn(&str) -> bool,
    ) -> Result<(AuthoritativeApplyResult, bool, bool), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.remote_settled_release(through, limit, dormant)))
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

    /// docs/spec/queries/watches.yaml, Stood
    pub fn newest(&self, tables: &[&str]) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let mut newest = None;
                for table in tables {
                    newest = newest.max(keys.settled_newest(&identity, table)?);
                    if *table == crate::types::REVISIONS {
                        newest = newest.max(keys.dirty_committed_last(&identity)?);
                    }
                }
                Ok(newest)
            })
        })
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub fn last(&self) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                Ok((keys.settled_last(&identity)?).max(keys.dirty_committed_last(&identity)?))
            })
        })
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub fn holds(&self, at: i64) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                Ok(!keys.settled_through(&identity, at, 1)?.is_empty()
                    || !keys.dirty_committed_through(&identity, at, 1)?.is_empty())
            })
        })
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub fn pending(&self, table: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                if table == crate::types::REVISIONS {
                    return Ok(keys.dirty_newest(&identity, table)?.is_some());
                }
                keys.dirty_in(&identity, table)
            })
        })
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub fn high(&self) -> Result<i64, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.remote_seq_high(&identity))
        })
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub fn queued(&self, table: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.dirty_newest(&identity, table))
        })
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub fn unreleased(&self, tables: &[&str]) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ok(txn.remote_settled_written(tables, i64::MIN)? || txn.room_shown_in(tables)?)
        })
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub fn at(&self, table: &str, hosted: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.remote_settled_at(table, hosted)
        })
    }
}
