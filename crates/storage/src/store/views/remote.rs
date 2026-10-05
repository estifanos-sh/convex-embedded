use super::{scoped, subviews};
use crate::store::remote::ResultDisclosure;
use crate::store::{
    AuthoritativeApplyResult, Ident, RemoteHeldPage, RemoteMember, RemotePageAttempt,
    RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite, RemotePageWriteResult,
    RemotePending, RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult,
    RowHead, StorageError, Txn, REMOTE_PUSH_ENVELOPE_PREFIX,
};
use crate::types::HeldRow;

scoped! { Remote, Subscription, Member, Envelope, Replay, Pending, Settlement, RemoteDoc, ProjectionHead, RemotePage, PageReceipt, PageAttempt, UnresolvedAttempt, HeldPage, Retired, Settled }

subviews!(Remote {
    subscription: Subscription,
    member: Member,
    envelope: Envelope,
    replay: Replay,
    pending: Pending,
    settlement: Settlement,
    doc: RemoteDoc,
    projection: ProjectionHead,
    page: RemotePage,
    held: HeldPage,
    retired: Retired,
    settled: Settled,
});

subviews!(RemotePage {
    receipt: PageReceipt,
    attempt: PageAttempt,
});

subviews!(PageAttempt {
    unresolved: UnresolvedAttempt,
});

impl Remote<'_> {
    #[doc(hidden)]
    pub fn consumed_seq(&self) -> Result<i64, StorageError> {
        self.store.read(|txn| {
            let first = txn
                .push_envelopes(1, Txn::hydrate_push_envelope)?
                .into_iter()
                .next();
            match first {
                Some(envelope) => {
                    let commit_seq = serde_json::from_str::<serde_json::Value>(&envelope)
                        .ok()
                        .and_then(|value| value.get("commitSeq")?.as_i64())
                        .filter(|commit_seq| *commit_seq > 0)
                        .ok_or_else(|| {
                            StorageError::IncompatibleStore(
                                "queued push envelope has no positive commit sequence".to_owned(),
                            )
                        })?;
                    Ok(commit_seq - 1)
                }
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
                txn.page_forget(subscription)?;
                let identity = txn.identity_key.read();
                txn.driver.keys(&mut |keys| {
                    keys.held_page_delete(&identity, subscription);
                    Ok(())
                })?;
                Ok(RemotePageWriteResult {
                    projection,
                    projection_deleted,
                    merge: Vec::new(),
                    result_changed: None,
                    stale: false,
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
        pull: &RemotePageWrite,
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
}

impl Member<'_> {
    pub fn list(&self, subscription: &str) -> Result<Vec<RemoteMember>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let members = txn
                .driver
                .keys(&mut |keys| keys.memberships(&identity, subscription))?;
            Ok(members)
        })
    }
}

impl Envelope<'_> {
    pub fn list(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        self.store
            .read(|txn| txn.push_envelopes(num_items, Txn::hydrate_push_envelope))
    }
}

impl Txn<'_> {
    fn page_forget(&self, subscription: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.page_receipt_delete(&identity, subscription);
            keys.page_attempt_delete(&identity, subscription);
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

    /// The oldest `num_items` queued push envelopes, each passed through `read` as stored.
    fn push_envelopes(
        &self,
        num_items: usize,
        read: impl Fn(&Self, &str) -> Result<String, StorageError>,
    ) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.remote_envelopes(&identity, num_items))?
            .into_iter()
            .map(|envelope| read(self, &envelope))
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
        let envelope_json = stored
            .and_then(|row| row.envelope)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {mutation_id} has no replay payload"
                ))
            })?;
        let mut envelope: serde_json::Value =
            serde_json::from_str(&envelope_json).map_err(|error| StorageError::Decode {
                expected: "push envelope JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let object = envelope
            .as_object_mut()
            .ok_or_else(|| StorageError::Decode {
                expected: "push envelope object",
                index: 0,
                got: "non-object".to_owned(),
            })?;
        if object.get("mutationId").and_then(serde_json::Value::as_str) != Some(mutation_id) {
            return Err(StorageError::Unsatisfiable(
                "rotated replay does not match its logical mutation id".to_owned(),
            ));
        }
        let current_replay_id = object
            .get("replayId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(mutation_id);
        if current_replay_id != expected_replay_id {
            return Err(StorageError::Unsatisfiable(format!(
                "push replay id changed from expected {expected_replay_id}"
            )));
        }
        object.insert(
            "replayId".to_owned(),
            serde_json::Value::String(replay_id.to_owned()),
        );
        let encoded = serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
            expected: "encoded push envelope",
            index: 0,
            got: error.to_string(),
        })?;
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
            let result = txn.atomic(|| txn.remote_settlement_write(settlement))?;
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
}

impl ProjectionHead<'_> {
    pub fn read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.remote_projection_read(table, server_document_id)
        })
    }

    /// Whether the store already holds each delivered row as delivered, answered from one
    /// snapshot: its adopted hash is the delivered one, no local edit is rooted on it, and a live
    /// row still has its document (a membership exit keeps the projection and drops the document).
    pub fn has(&self, rows: &[HeldRow<'_>]) -> Result<Vec<bool>, StorageError> {
        self.store.read(|txn| {
            rows.iter()
                .map(|row| txn.remote_projection_held(row))
                .collect()
        })
    }
}

impl RemotePage<'_> {
    pub fn write(&self, pull: &RemotePageWrite) -> Result<RemotePageWriteResult, StorageError> {
        self.apply(pull, None, None)
    }

    fn apply(
        &self,
        pull: &RemotePageWrite,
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
            txn.validate_remote_pull(pull)?;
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
                    if attempt.opened_by != txn.store().open_id {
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
                let result = txn.remote_page_write(pull)?;
                if result.stale {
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
                                );
                            }
                            Ok(())
                        })?;
                    }
                    return Ok(result);
                }
                if let Some(receipt) = receipt {
                    let identity = txn.identity_key.read();
                    txn.driver.keys(&mut |keys| {
                        keys.page_receipt_write(&identity, &pull.subscription, &receipt.page_id);
                        if let Some(held) = held {
                            keys.held_page_write(&identity, held);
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

impl PageReceipt<'_> {
    pub fn read(&self, subscription: &str) -> Result<Option<RemotePageReceipt>, StorageError> {
        self.store.read(|txn| txn.page_receipt_read(subscription))
    }

    pub fn write(
        &self,
        pull: &RemotePageWrite,
        receipt: &RemotePageReceipt,
    ) -> Result<RemotePageWriteResult, StorageError> {
        RemotePage { store: self.store }.apply(pull, Some(receipt), None)
    }
}

impl PageAttempt<'_> {
    pub fn read(&self, subscription: &str) -> Result<Option<RemotePageAttempt>, StorageError> {
        self.store.read(|txn| txn.page_attempt_read(subscription))
    }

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
                opened_by: txn.store().open_id,
                ready_to_repull: false,
            }
            .decode()?;
            txn.atomic(|| {
                let previous = txn
                    .page_receipt_read(subscription)?
                    .map(|receipt| receipt.page_id);
                if let Some(existing) = txn.page_attempt_read(subscription)? {
                    if existing.page_id == page_id {
                        if existing.opened_by == txn.store().open_id {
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
                            && existing.opened_by == txn.store().open_id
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
                    opened_by: txn.store().open_id,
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
                    );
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
                let open_id = txn.store().open_id;
                txn.driver.keys(&mut |keys| {
                    if resolution == RemotePageAttemptResolution::Applied {
                        keys.page_attempt_delete(&identity, subscription);
                    } else if let Some(held) = keys.page_attempt_read(&identity, subscription)? {
                        keys.page_attempt_write(
                            &identity,
                            &RemotePageAttempt {
                                opened_by: open_id,
                                ready_to_repull: true,
                                ..held
                            },
                        );
                    }
                    Ok(())
                })?;
                Ok(Some(resolution))
            })
        })
    }
}

impl UnresolvedAttempt<'_> {
    pub fn read(&self) -> Result<Option<RemotePageAttempt>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.page_attempt_unresolved(&identity))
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
                    keys.retired_delete(&identity, replica_id);
                    Ok(())
                })
            })
        })
    }
}

impl Settled<'_> {
    /// Releases the rows applied settlements wrote at or before `through` that no held query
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
