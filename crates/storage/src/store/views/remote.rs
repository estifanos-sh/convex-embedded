use super::{scoped, subviews};
use crate::store::remote::ResultDisclosure;
use crate::store::{
    AuthoritativeApplyResult, Ident, RemoteHeldPage, RemotePageAttempt,
    RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite, RemotePageWriteResult,
    RemotePending, RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult,
    RowHead, StorageError, Txn, REMOTE_PUSH_ENVELOPE_PREFIX,
};

scoped! { Remote, Subscription, Envelope, Replay, Pending, Settlement, RemoteDoc, RemotePage, PageAttempt, HeldPage, Retired, Settled, Image }

subviews!(Remote {
    subscription: Subscription,
    envelope: Envelope,
    replay: Replay,
    pending: Pending,
    settlement: Settlement,
    doc: RemoteDoc,
    page: RemotePage,
    held: HeldPage,
    retired: Retired,
    settled: Settled,
    image: Image,
});

subviews!(RemotePage {
    attempt: PageAttempt,
});

subviews!(PageAttempt {});

impl Remote<'_> {
    #[doc(hidden)]
    pub fn consumed_seq(&self) -> Result<i64, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            match txn
                .driver
                .keys(&mut |keys| keys.remote_seq_low(&identity))?
            {
                Some(commit_seq) if commit_seq > 0 => Ok(commit_seq - 1),
                Some(_) => Err(StorageError::IncompatibleStore(
                    "queued push envelope has no positive commit sequence".to_owned(),
                )),
                None => txn.commit_seq_high(),
            }
        })
    }
}

impl Subscription<'_> {
    pub fn list(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.membership_subscriptions(&identity))
        })
    }

    /// The subscriptions holding `table`'s row `server_document_id`, in order.
    pub fn holding(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| {
                keys.membership_row_subscriptions(&identity, table, server_document_id, usize::MAX)
            })
        })
    }

    pub fn delete(
        &self,
        subscription: &str,
        now_ms: i64,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            let result = txn.atomic(|| {
                let mut projection = AuthoritativeApplyResult {
                    committed: Vec::new(),
                    reroots: Vec::new(),
                };
                let (projection_deleted, _) = txn.membership_snapshot_write(
                    subscription,
                    &[],
                    &ResultDisclosure::default(),
                    now_ms,
                    &mut projection,
                )?;
                // The page's part of its query's result stays, disclosing its rows, until the
                // next write of the result replaces or drops it.
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    // Only a part that still stands is marked: one its result's delete already
                    // took leaves no mark behind it.
                    if let Some(held) = keys.held_page_read(&identity, subscription)? {
                        if !held.result_key.is_empty()
                            && keys
                                .result_part_digest(&identity, &held.result_key, &held.position)?
                                .is_some()
                        {
                            keys.result_left_write(&identity, &held.result_key, &held.position)?;
                        }
                    }
                    Ok(())
                })?;
                let (files, _) = txn.remote_files_write(subscription, &[], now_ms)?;
                txn.page_forget(subscription)?;
                txn.driver.keys(&mut |keys| {
                    keys.held_page_delete(&identity, subscription)?;
                    Ok(())
                })?;
                Ok(RemotePageWriteResult {
                    projection,
                    projection_deleted,
                    merge: Vec::new(),
                    result_changed: None,
                    stale: false,
                    files,
                    downloads: false,
                })
            })?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            Ok(result)
        })
    }
}

impl HeldPage<'_> {
    /// Writes a held page's rows under its receipt and the record a restarted replica knows it
    /// by, in one transaction; deleting its subscription forgets both.
    pub fn write(
        &self,
        pull: RemotePageWrite,
        receipt: &RemotePageReceipt,
        page: &RemoteHeldPage,
    ) -> Result<RemotePageWriteResult, StorageError> {
        if page.subscription != pull.subscription {
            return Err(StorageError::Unsatisfiable(
                "a held page's record names another subscription".to_owned(),
            ));
        }
        RemotePage { store: self.store }.apply(pull, Some(receipt), Some(page))
    }

    pub fn list(&self) -> Result<Vec<RemoteHeldPage>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.held_pages(&identity))
        })
    }

    /// The page held under `subscription`, if one is.
    pub fn read(&self, subscription: &str) -> Result<Option<RemoteHeldPage>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.held_page_read(&identity, subscription))
        })
    }
}

impl Envelope<'_> {
    pub fn list(&self, num_items: usize) -> Result<Vec<crate::types::QueuedPush>, StorageError> {
        self.store.read(|txn| txn.push_envelopes(num_items))
    }
}

impl Txn<'_> {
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

    /// The oldest `num_items` queued pushes, each with the merge effects it references.
    fn push_envelopes(
        &self,
        num_items: usize,
    ) -> Result<Vec<crate::types::QueuedPush>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_envelopes(&identity, num_items))?
            .into_iter()
            .map(|envelope| self.hydrate_push_envelope(&envelope))
            .collect()
    }
}

impl Replay<'_> {
    pub fn write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.store.read(|txn| {
        if replay_id.is_empty() || replay_id == expected_replay_id {
            return Err(StorageError::Unsatisfiable(
                "remote replay id rotation requires a distinct non-empty id".to_owned(),
            ));
        }
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}");
        let stored = txn.watermark_read(&watermark)?;
        let commit_seq = stored
            .as_ref()
            .map(|row| row.commit_seq)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {mutation_id} must exist before replay rotation"
                ))
            })?;
        if commit_seq != expected_commit_seq {
            return Err(StorageError::Unsatisfiable(format!(
                "push replay commit sequence {expected_commit_seq} does not match queued sequence {commit_seq}"
            )));
        }
        let envelope = stored.and_then(|row| row.envelope).ok_or_else(|| {
            StorageError::Unsatisfiable(format!(
                "push envelope {mutation_id} has no replay payload"
            ))
        })?;
        let mut push = super::super::push_decode(&envelope)?;
        if push.mutation_id != mutation_id {
            return Err(StorageError::Unsatisfiable(
                "rotated replay does not match its logical mutation id".to_owned(),
            ));
        }
        if push.replay_id != expected_replay_id {
            return Err(StorageError::Unsatisfiable(format!(
                "push replay id changed from expected {expected_replay_id}"
            )));
        }
        replay_id.clone_into(&mut push.replay_id);
        let encoded = super::super::push_encode(&push);
        txn.atomic(|| {
            txn.watermark_write(&watermark, commit_seq, Some(&encoded), now_ms)?;
            txn.origin_record_put(
                mutation_id.as_bytes(),
                &crate::types::Origin::PushEnvelope(encoded.clone()),
            )
        })
        })
    }
}

impl Pending<'_> {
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
    pub fn write(&self, pull: RemotePageWrite) -> Result<RemotePageWriteResult, StorageError> {
        self.apply(pull, None, None)
    }

    fn apply(
        &self,
        mut pull: RemotePageWrite,
        receipt: Option<&RemotePageReceipt>,
        held: Option<&RemoteHeldPage>,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            if pull.subscription.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "remote pull subscription must not be empty".to_owned(),
                ));
            }
            if let Some(receipt) = receipt {
                receipt.decode()?;
            }
            txn.validate_remote_pull(&pull)?;
            let results = std::mem::take(&mut pull.results);
            let projections = std::mem::take(&mut pull.projections);
            let dropped = std::mem::take(&mut pull.dropped);
            let result = txn.atomic(|| {
                if let Some(receipt) = receipt {
                    let attempt = txn.page_attempt_read(&pull.subscription)?.ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "remote page receipt has no durable attempt".to_owned(),
                        )
                    })?;
                    if attempt.page_id != receipt.page_id {
                        return Err(StorageError::Unsatisfiable(
                            "remote page receipt does not match durable attempt".to_owned(),
                        ));
                    }
                    if attempt.opened_by != txn.store().owner() {
                        return Err(StorageError::Unsatisfiable(
                            "remote page attempt belongs to a previous store instance".to_owned(),
                        ));
                    }
                    if attempt.ready_to_repull {
                        return Err(StorageError::Unsatisfiable(
                            "remote page attempt requires a newly staged page".to_owned(),
                        ));
                    }
                }
                let result =
                    txn.remote_page_write(&pull, projections, &results, dropped, held.is_none())?;
                if result.stale {
                    // A page the store took nothing of installs no image: what it staged goes.
                    for change in &pull.merge {
                        if let Some(checkpoint) = &change.checkpoint {
                            txn.image_discard(&checkpoint.staged)?;
                        }
                    }
                    if receipt.is_some() {
                        let identity = txn.identity_key.read();
                        txn.driver.keys(&mut |keys| {
                            if let Some(held) =
                                keys.page_attempt_read(&identity, &pull.subscription)?
                            {
                                keys.page_attempt_write(
                                    &identity,
                                    &RemotePageAttempt {
                                        ready_to_repull: true,
                                        ..held
                                    },
                                )?;
                            }
                            Ok(())
                        })?;
                    }
                    return Ok(result);
                }
                if let Some(receipt) = receipt {
                    let identity = txn.identity_key.read();
                    txn.driver.keys(&mut |keys| {
                        keys.page_receipt_write(&identity, &pull.subscription, &receipt.page_id)?;
                        if let Some(held) = held {
                            keys.held_page_write(&identity, held)?;
                        }
                        Ok(())
                    })?;
                } else {
                    txn.page_forget(&pull.subscription)?;
                }
                Ok(result)
            })?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            txn.store().observe_authoritative_clocks(&pull.projections);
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
                if let Some(existing) = txn.page_attempt_read(subscription)? {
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

impl Retired<'_> {
    /// Up to `limit` of the replicas this identity left (a clear, or a reclaimed replay), whose
    /// pages the deployment still holds until it is told to remove them.
    pub fn list(&self, limit: usize) -> Result<Vec<Vec<u8>>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.retired(&identity, limit))
        })
    }

    /// Forgets a retired replica once the deployment has taken its removal.
    pub fn delete(&self, replica_id: &[u8]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    keys.retired_delete(&identity, replica_id)?;
                    Ok(())
                })
            })
        })
    }
}

impl Image<'_> {
    /// Stages the `ordinal`th verified chunk of the image a pull is fetching under `id`, which
    /// the page write installing the image names (`RemoteMergeCheckpoint::staged`). Chunks are
    /// staged in order from the first; staging begun by an earlier store instance is dropped
    /// with this instance's first.
    pub fn stage(&self, id: &[u8; 16], ordinal: usize, bytes: &[u8]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let owner = txn.store().open_id;
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    if ordinal == 0 {
                        keys.staging_mark(&identity, &owner, id)?;
                    }
                    keys.image_chunk_write(&identity, id, ordinal, bytes)?;
                    Ok(())
                })
            })
        })
    }

    /// Drops what was staged under `id`: a fetch that started over or was abandoned.
    pub fn discard(&self, id: &[u8; 16]) -> Result<(), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.image_discard(id)))
    }
}

impl Settled<'_> {
    /// Releases the rows applied settlements wrote before `through` that no held query
    /// lists and no pending write of the device holds, reading at most `limit` of them; answers
    /// what it changed and whether any still wait.
    pub fn release(
        &self,
        through: f64,
        limit: usize,
        now_ms: i64,
    ) -> Result<(AuthoritativeApplyResult, bool), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.remote_settled_release(through, limit, now_ms)))
    }
}
