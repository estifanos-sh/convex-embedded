use super::{scoped, subviews};
use crate::store::remote::ResultDisclosure;
use crate::store::{
    AuthoritativeApplyResult, EmbeddedStore, Ident, Queued, REMOTE_PUSH_ENVELOPE_PREFIX,
    RemoteHeldPage, RemoteMember, RemotePageAttempt, RemotePageAttemptResolution,
    RemotePageReceipt, RemotePageWrite, RemotePageWriteResult, RemotePending,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, RowHead, RowKey,
    StorageError, Txn,
};
use crate::types::{
    HeldWritten, Holding, IdMapping, IdMappingContent, Membership, Origin, OriginKind,
    RemoteHeldWrite,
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
                txn.page_forget(subscription)?;
                txn.driver.keys(&mut |keys| {
                    keys.held_page_delete(&identity, subscription)?;
                    Ok(())
                })?;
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
    /// docs/spec/sync/pages.yaml, Untaken: the last page carries every part.
    pub fn write(&self, mut pages: Vec<RemoteHeldWrite>) -> Result<HeldWritten, StorageError> {
        let attempt = PageAttempt { store: self.store };
        for (at, held) in pages.iter().enumerate() {
            match attempt.write(&held.page.subscription, &held.receipt.page_id) {
                Ok(_) => {}
                Err(error) if error.refuses() => {
                    for attempted in pages.iter().take(at) {
                        attempt.resolve(&attempted.page.subscription)?;
                    }
                    return Ok(HeldWritten::Refused { at, error });
                }
                Err(error) => return Err(error),
            }
        }
        self.store.read(|txn| {
            let mut clock = None;
            let mut at = 0;
            let written = txn.whole(|| {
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
                    txn.validate_remote_pull(&held.page)?;
                }
                let mut written = Vec::with_capacity(pages.len());
                for (place, held) in pages.iter_mut().enumerate() {
                    at = place;
                    let attempted = txn.page_attempted(&held.page.subscription, &held.receipt)?;
                    let results = std::mem::take(&mut held.page.results);
                    let projections = std::mem::take(&mut held.page.projections);
                    clock = clock.max(EmbeddedStore::authoritative_clock(&projections));
                    let result = txn.remote_page_write(&held.page, projections, &results, false)?;
                    if result.stale {
                        return Ok(None);
                    }
                    let identity = txn.identity_key.read();
                    txn.driver.keys(&mut |keys| {
                        let subscription = &held.page.subscription;
                        keys.page_receipt_write(&identity, subscription, &held.receipt.page_id)?;
                        if attempted {
                            keys.page_attempt_delete(&identity, subscription)?;
                        }
                        let over = match &held.page.members {
                            Membership::Changed { over, .. } => Some(&**over),
                            Membership::Whole(_) => None,
                        };
                        keys.held_page_write(&identity, &held.record, over)
                    })?;
                    written.push(result);
                }
                Ok(Some(written))
            });
            let written = match written {
                Ok(written) => written,
                Err(error) if error.refuses() => {
                    txn.held_untaken(&pages)?;
                    return Ok(HeldWritten::Refused { at, error });
                }
                Err(error) => return Err(error),
            };
            let Some(written) = written else {
                txn.held_untaken(&pages)?;
                return Ok(HeldWritten::Stale);
            };
            for result in &written {
                txn.store()
                    .observe_commit_results(&result.projection.committed);
            }
            txn.store().observe_clock(clock);
            Ok(HeldWritten::Landed(written))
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
    ) -> Result<Vec<Holding>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                let mut took = Vec::new();
                for member in members {
                    let files = keys.file_row_holdings(&identity, subscription, member)?;
                    if !files.is_empty() {
                        took.push(Holding {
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
                    let Some(held) = keys.held_page_read(&identity, subscription)? else {
                        return Ok(());
                    };
                    if !held.result_key.is_empty()
                        && keys
                            .result_part_digest(&identity, &held.result_key, &held.position)?
                            .is_some()
                    {
                        keys.result_left_write(&identity, &held.result_key, &held.position)?;
                    }
                    keys.held_page_delete(&identity, subscription)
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

    /// Whether a queued push follows the one `previous` names, without reading it.
    pub fn follows(&self, previous: (i64, &str)) -> Result<bool, StorageError> {
        self.store
            .read(|txn| Ok(txn.push_watermark_after(Some(previous))?.is_some()))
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
            let watermark = txn
                .driver
                .keys(&mut |keys| keys.remote_past(&identity, commit_seq))?;
            Ok(watermark.and_then(|watermark| {
                watermark
                    .strip_prefix(REMOTE_PUSH_ENVELOPE_PREFIX)
                    .map(str::to_owned)
            }))
        })
    }

    /// The commit sequence of the queued push `mutation_id`, while it is queued.
    pub fn seq(&self, mutation_id: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}");
            let row = txn
                .driver
                .keys(&mut |keys| keys.remote_read(&identity, &watermark))?;
            Ok(row.filter(|row| row.queued).map(|row| row.commit_seq))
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
    /// docs/spec/sync/pages.yaml, Attempt
    fn held_untaken(&self, pages: &[RemoteHeldWrite]) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                for held in pages {
                    let subscription = &held.page.subscription;
                    let attempt = keys
                        .page_attempt_read(&identity, subscription)?
                        .unwrap_or_else(|| RemotePageAttempt {
                            subscription: subscription.clone(),
                            page_id: held.receipt.page_id.clone(),
                            previous_page_id: None,
                            opened_by: owner,
                            ready_to_repull: true,
                        });
                    keys.page_attempt_write(
                        &identity,
                        &RemotePageAttempt {
                            ready_to_repull: true,
                            ..attempt
                        },
                    )?;
                }
                Ok(())
            })
        })
    }

    /// docs/spec/sync/pages.yaml, Attempt
    fn page_attempted(
        &self,
        subscription: &str,
        receipt: &RemotePageReceipt,
    ) -> Result<bool, StorageError> {
        let Some(attempt) = self.page_attempt_read(subscription)? else {
            if self
                .page_receipt_read(subscription)?
                .is_some_and(|held| held.page_id == receipt.page_id)
            {
                return Ok(false);
            }
            return Err(StorageError::Unsatisfiable(
                "remote page receipt has no durable attempt".to_owned(),
            ));
        };
        if attempt.page_id != receipt.page_id {
            return Err(StorageError::Unsatisfiable(
                "remote page receipt does not match durable attempt".to_owned(),
            ));
        }
        if attempt.opened_by != self.store().owner() {
            return Err(StorageError::Unsatisfiable(
                "remote page attempt belongs to a previous store instance".to_owned(),
            ));
        }
        if attempt.ready_to_repull {
            return Err(StorageError::Unsatisfiable(
                "remote page attempt requires a newly staged page".to_owned(),
            ));
        }
        Ok(true)
    }

    fn page_forget(&self, subscription: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.page_receipt_delete(&identity, subscription)?;
            keys.page_attempt_delete(&identity, subscription)?;
            Ok(())
        })
    }

    fn page_receipt_read(
        &self,
        subscription: &str,
    ) -> Result<Option<RemotePageReceipt>, StorageError> {
        let identity = self.identity_key.read();
        let receipt = self
            .driver
            .keys(&mut |keys| keys.page_receipt_read(&identity, subscription))?
            .map(|page_id| RemotePageReceipt { page_id });
        if let Some(receipt) = &receipt {
            receipt.decode().map_err(|_| {
                StorageError::IncompatibleStore("invalid remote page receipt".to_owned())
            })?;
        }
        Ok(receipt)
    }

    fn page_attempt_read(
        &self,
        subscription: &str,
    ) -> Result<Option<RemotePageAttempt>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.page_attempt_read(&identity, subscription))
    }

    /// The queued push after `previous`, or the front.
    fn push_watermark_after(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        let previous = previous
            .map(|(commit_seq, id)| (commit_seq, format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{id}")));
        Ok(self
            .driver
            .keys(&mut |keys| {
                keys.remote_queued(
                    &identity,
                    previous.as_ref().map(|(seq, mark)| (*seq, mark.as_str())),
                    1,
                )
            })?
            .pop())
    }

    fn push_whole_after(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let Some(watermark) = self.push_watermark_after(previous)? else {
            return Ok(None);
        };
        watermark
            .strip_prefix(REMOTE_PUSH_ENVELOPE_PREFIX)
            .map(|mutation_id| self.queued_push(mutation_id))
            .transpose()?
            .flatten()
            .map(|push| crate::types::QueuedPush { push })
            .ok_or_else(missing_envelope)
            .map(Some)
    }

    fn push_envelope_after(
        &self,
        previous: Option<(i64, &str)>,
    ) -> Result<Option<crate::types::QueuedPush>, StorageError> {
        let Some(watermark) = self.push_watermark_after(previous)? else {
            return Ok(None);
        };
        watermark
            .strip_prefix(REMOTE_PUSH_ENVELOPE_PREFIX)
            .map(|mutation_id| self.queued_push_sent(mutation_id))
            .transpose()?
            .flatten()
            .map(|push| crate::types::QueuedPush { push })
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

    pub fn read(&self) -> Result<RemotePending, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let mutations = txn
                .driver
                .keys(&mut |keys| keys.remote_pending(&identity))?;
            let uploads = txn.driver.keys(&mut |keys| keys.upload_count(&identity))?;
            Ok(RemotePending {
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
        self.store.read(|txn| {
            txn.store().validate_remote_push_settlement(settlement)?;
            let result = txn
                .atomic(|| txn.remote_settlement_write(settlement))
                .inspect_err(|_| txn.fields_forget())?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            let projections = match &settlement.outcome {
                RemoteSettlementOutcome::Applied { projections, .. }
                | RemoteSettlementOutcome::Rejected { projections, .. } => projections,
            };
            txn.store().observe_authoritative_clocks(projections);
            Ok(result)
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
    /// though no page projected it (docs/spec/queries/watches.yaml, Pending). A row it holds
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
    /// returns it and no write of this device stands on it.
    pub fn unstored(&self, table: &str, local_document_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let Some(IdMapping {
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
            RemotePageAttempt {
                subscription: subscription.to_owned(),
                page_id: page_id.to_owned(),
                previous_page_id: None,
                opened_by: txn.store().owner(),
                ready_to_repull: false,
            }
            .decode()?;
            txn.atomic(|| {
                let previous = txn
                    .page_receipt_read(subscription)?
                    .map(|receipt| receipt.page_id);
                let existing = txn.page_attempt_read(subscription)?;
                let held = existing.is_none() && previous.as_deref() == Some(page_id);
                if let Some(existing) = existing {
                    if existing.page_id == page_id {
                        if existing.opened_by == txn.store().owner() {
                            if !existing.ready_to_repull {
                                return Ok(existing);
                            }
                        } else {
                            return Err(StorageError::Unsatisfiable(
                                "remote page attempt belongs to a previous store instance"
                                    .to_owned(),
                            ));
                        }
                    }
                    if previous.as_deref() != Some(existing.page_id.as_str())
                        && !(existing.ready_to_repull
                            && existing.opened_by == txn.store().owner()
                            && previous == existing.previous_page_id)
                    {
                        return Err(StorageError::Unsatisfiable(
                            "remote page attempt is unresolved".to_owned(),
                        ));
                    }
                }
                // A page the store already holds under this receipt resolves as applied whether
                // or not the attempt lands, so it names no previous page to fall back to.
                let attempt = RemotePageAttempt {
                    subscription: subscription.to_owned(),
                    page_id: page_id.to_owned(),
                    previous_page_id: previous.filter(|previous| previous != page_id),
                    opened_by: txn.store().owner(),
                    ready_to_repull: false,
                };
                attempt.decode()?;
                // docs/spec/sync/pages.yaml, Attempt
                if held {
                    return Ok(attempt);
                }
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    keys.page_attempt_write(
                        &identity,
                        &RemotePageAttempt {
                            ready_to_repull: false,
                            ..attempt.clone()
                        },
                    )?;
                    Ok(())
                })?;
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
                let Some(attempt) = txn.page_attempt_read(subscription)? else {
                    return Ok(None);
                };
                let receipt = txn
                    .page_receipt_read(subscription)?
                    .map(|receipt| receipt.page_id);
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
                let open_id = txn.store().owner();
                txn.driver.keys(&mut |keys| {
                    if resolution == RemotePageAttemptResolution::Applied {
                        keys.page_attempt_delete(&identity, subscription)?;
                    } else if let Some(held) = keys.page_attempt_read(&identity, subscription)? {
                        keys.page_attempt_write(
                            &identity,
                            &RemotePageAttempt {
                                opened_by: open_id,
                                ready_to_repull: true,
                                ..held
                            },
                        )?;
                    }
                    Ok(())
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
    /// what it changed and whether any still wait.
    pub fn release(
        &self,
        through: i64,
        limit: usize,
    ) -> Result<(AuthoritativeApplyResult, bool), StorageError> {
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
