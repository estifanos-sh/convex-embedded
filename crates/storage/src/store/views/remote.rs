use super::{scoped, subviews};
use crate::sql;
use crate::store::remote::ResultDisclosure;
use crate::store::{
    count, remote_cursor_key_encode, text_value, AuthoritativeApplyResult, ControlFlow, Ident,
    OriginKind, RemoteMember, RemotePageAttempt, RemotePageAttemptResolution, RemotePageReceipt,
    RemotePageWrite, RemotePageWriteResult, RemotePending, RemoteSettlementOutcome,
    RemoteSettlementWrite, RemoteSettlementWriteResult, RowHead, StorageError, Txn, Value,
    REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END,
};
use crate::types::HeldRow;

scoped! { Remote, Cursor, Subscription, Member, Envelope, Replay, Pending, Settlement, RemoteDoc, ProjectionHead, RemotePage, PageReceipt, PageAttempt, UnresolvedAttempt }

subviews!(Remote {
    cursor: Cursor,
    subscription: Subscription,
    member: Member,
    envelope: Envelope,
    replay: Replay,
    pending: Pending,
    settlement: Settlement,
    doc: RemoteDoc,
    projection: ProjectionHead,
    page: RemotePage,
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
            let first = txn.driver.run_row(
                sql::replication::READ_REMOTE_PUSH_ENVELOPES,
                vec![
                    text_value(txn.identity_key),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END),
                ],
                |row| txn.hydrate_push_envelope(&row.text(1)?),
            )?;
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

impl Cursor<'_> {
    pub fn read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .run_row(
                    sql::replication::READ_REMOTE_CURSOR,
                    vec![
                        text_value(txn.identity_key),
                        text_value(remote_cursor_key_encode(subscription)),
                    ],
                    |row| row.optional_text(0),
                )
                .map(Option::flatten)
        })
    }
}

impl Subscription<'_> {
    pub fn list(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| {
            let mut subscriptions = Vec::new();
            txn.driver.run_rows(
                sql::projections::READ_SUBSCRIPTIONS,
                vec![text_value(txn.identity_key)],
                |row| {
                    subscriptions.push(row.text(0)?);
                    Ok(())
                },
            )?;
            subscriptions.sort();
            Ok(subscriptions)
        })
    }

    pub fn delete(
        &self,
        subscription: &str,
        now_ms: i64,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.store.read(|txn| {
            let result = txn.atomic(|| {
                txn.materialize_dirty_heads_in_tx()?;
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
                txn.driver.execute(
                    sql::replication::DELETE_REMOTE_CURSOR,
                    vec![
                        text_value(txn.identity_key),
                        text_value(remote_cursor_key_encode(subscription)),
                    ],
                )?;
                txn.origin_delete(OriginKind::RemoteCursor, subscription.as_bytes())?;
                txn.driver.execute(
                    sql::replication::DELETE_REMOTE_PAGE_RECEIPT,
                    vec![text_value(txn.identity_key), text_value(subscription)],
                )?;
                txn.driver.execute(
                    sql::replication::DELETE_REMOTE_PAGE_ATTEMPT,
                    vec![text_value(txn.identity_key), text_value(subscription)],
                )?;
                Ok(RemotePageWriteResult {
                    projection,
                    projection_deleted,
                    merge: Vec::new(),
                    result_changed: None,
                })
            })?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            Ok(result)
        })
    }
}

impl Member<'_> {
    pub fn list(&self, subscription: &str) -> Result<Vec<RemoteMember>, StorageError> {
        self.store.read(|txn| {
            let mut members = Vec::new();
            txn.driver.run_rows(
                sql::projections::READ_MEMBERSHIP,
                vec![text_value(txn.identity_key), text_value(subscription)],
                |row| {
                    members.push(RemoteMember {
                        table: row.text(0)?,
                        server_document_id: row.text(1)?,
                    });
                    Ok(())
                },
            )?;
            members.sort_by(|left, right| {
                (&left.table, &left.server_document_id)
                    .cmp(&(&right.table, &right.server_document_id))
            });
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
    fn page_receipt_read(
        &self,
        subscription: &str,
    ) -> Result<Option<RemotePageReceipt>, StorageError> {
        let receipt = self.driver.run_row(
            sql::replication::READ_REMOTE_PAGE_RECEIPT,
            vec![text_value(self.identity_key), text_value(subscription)],
            |row| {
                Ok(RemotePageReceipt {
                    page_id: row.text(0)?,
                })
            },
        )?;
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
        self.driver.run_row(
            sql::replication::READ_REMOTE_PAGE_ATTEMPT,
            vec![text_value(self.identity_key), text_value(subscription)],
            RemotePageAttempt::decode_row,
        )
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
        let mut envelopes = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::replication::READ_REMOTE_PUSH_ENVELOPES,
            vec![
                text_value(self.identity_key),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END),
            ],
            |row| {
                envelopes.push(read(self, &row.text(1)?)?);
                Ok(if envelopes.len() == num_items {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )?;
        Ok(envelopes)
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
        let commit_seq = txn
            .driver
            .run_row(
                sql::replication::READ_REMOTE_COMMIT_SEQ,
                vec![text_value(txn.identity_key), text_value(&watermark)],
                |row| row.int(0),
            )?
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
        let envelope_json = txn
            .driver
            .run_row(
                sql::replication::READ_REMOTE_CURSOR,
                vec![text_value(txn.identity_key), text_value(&watermark)],
                |row| row.optional_text(0),
            )?
            .flatten()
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
            txn.driver.execute(
                sql::replication::WRITE_REMOTE_CURSOR,
                vec![
                    text_value(txn.identity_key),
                    text_value(watermark),
                    Value::from_i64(commit_seq),
                    text_value(&encoded),
                    Value::from_i64(now_ms),
                ],
            )?;
            txn.origin_write(
                OriginKind::PushEnvelope,
                mutation_id.as_bytes(),
                encoded.as_bytes(),
            )
        })
        })
    }
}

impl Pending<'_> {
    pub fn read(&self) -> Result<RemotePending, StorageError> {
        self.store.read(|txn| {
            let range = |start: &str, end: &str| {
                txn.driver
                    .run_row(
                        sql::replication::READ_REMOTE_PENDING,
                        vec![
                            text_value(txn.identity_key),
                            text_value(start),
                            text_value(end),
                        ],
                        |row| row.int(0),
                    )
                    .map(count)
            };
            let mutations = range(REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END)?;
            let uploads = txn
                .driver
                .run_row(
                    sql::assets::READ_UPLOAD_PENDING,
                    vec![text_value(txn.identity_key)],
                    |row| row.int(0),
                )
                .map(count)?;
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
        self.apply(pull, None)
    }

    fn apply(
        &self,
        pull: &RemotePageWrite,
        receipt: Option<&RemotePageReceipt>,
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
                if let Some(receipt) = receipt {
                    txn.driver.execute(
                        sql::replication::WRITE_REMOTE_PAGE_RECEIPT,
                        vec![
                            text_value(txn.identity_key),
                            text_value(&pull.subscription),
                            text_value(&receipt.page_id),
                        ],
                    )?;
                } else {
                    txn.driver.execute(
                        sql::replication::DELETE_REMOTE_PAGE_RECEIPT,
                        vec![text_value(txn.identity_key), text_value(&pull.subscription)],
                    )?;
                    txn.driver.execute(
                        sql::replication::DELETE_REMOTE_PAGE_ATTEMPT,
                        vec![text_value(txn.identity_key), text_value(&pull.subscription)],
                    )?;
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
        RemotePage { store: self.store }.apply(pull, Some(receipt))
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
            let mut attempts = Vec::new();
            txn.driver.run_rows(
                sql::replication::READ_REMOTE_PAGE_ATTEMPTS,
                vec![
                    text_value(txn.identity_key),
                    text_value(after),
                    Value::from_i64(limit),
                ],
                |row| {
                    attempts.push(RemotePageAttempt::decode_row(row)?);
                    Ok(())
                },
            )?;
            Ok(attempts)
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
                let attempt = RemotePageAttempt {
                    subscription: subscription.to_owned(),
                    page_id: page_id.to_owned(),
                    previous_page_id: previous,
                    opened_by: txn.store().open_id,
                    ready_to_repull: false,
                };
                attempt.decode()?;
                txn.driver.execute(
                    sql::replication::WRITE_REMOTE_PAGE_ATTEMPT,
                    vec![
                        text_value(txn.identity_key),
                        text_value(subscription),
                        text_value(page_id),
                        attempt
                            .previous_page_id
                            .as_deref()
                            .map_or(Value::Null, text_value),
                        Value::Blob(attempt.opened_by.to_vec()),
                    ],
                )?;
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
                let Some(attempt) = txn.page_attempt_read(subscription)? else {
                    return Ok(None);
                };
                if attempt.opened_by == txn.store().open_id {
                    return Err(StorageError::Unsatisfiable(
                        "remote page attempt requires a fresh store instance to resolve".to_owned(),
                    ));
                }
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
                if resolution == RemotePageAttemptResolution::Applied {
                    txn.driver.execute(
                        sql::replication::DELETE_REMOTE_PAGE_ATTEMPT,
                        vec![text_value(txn.identity_key), text_value(subscription)],
                    )?;
                } else {
                    txn.driver.execute(
                        sql::replication::READY_REMOTE_PAGE_ATTEMPT,
                        vec![
                            Value::Blob(txn.store().open_id.to_vec()),
                            text_value(txn.identity_key),
                            text_value(subscription),
                        ],
                    )?;
                }
                Ok(Some(resolution))
            })
        })
    }
}

impl UnresolvedAttempt<'_> {
    pub fn read(&self) -> Result<Option<RemotePageAttempt>, StorageError> {
        self.store.read(|txn| {
            let attempt = txn.driver.run_row(
                sql::replication::READ_UNRESOLVED_REMOTE_PAGE_ATTEMPT,
                vec![text_value(txn.identity_key)],
                RemotePageAttempt::decode_row,
            )?;
            Ok(attempt)
        })
    }
}
