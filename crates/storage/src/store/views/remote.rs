use super::Scope;
use crate::store::remote::ResultDisclosure;
use crate::store::{
    count, int_at, optional_text_at, remote_cursor_key_encode, sql, text_at, text_value,
    AuthoritativeApplyResult, ControlFlow, Ident, MembershipRange, OriginKind, RemoteMember,
    RemotePageWrite, RemotePageWriteResult, RemotePending, RemoteSettlementOutcome,
    RemoteSettlementWrite, RemoteSettlementWriteResult, RowHead, StorageError, Value,
    REMOTE_CURSOR_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END,
};

#[derive(Clone, Copy)]
pub struct Remote<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Remote<'a> {
    #[must_use]
    pub fn cursor(&self) -> Cursor<'a> {
        Cursor { scope: self.scope }
    }

    #[must_use]
    pub fn progress(&self) -> Progress<'a> {
        Progress { scope: self.scope }
    }

    #[must_use]
    pub fn subscription(&self) -> Subscription<'a> {
        Subscription { scope: self.scope }
    }

    #[must_use]
    pub fn member(&self) -> Member<'a> {
        Member { scope: self.scope }
    }

    #[must_use]
    pub fn membership(&self) -> Membership<'a> {
        Membership { scope: self.scope }
    }

    #[must_use]
    pub fn envelope(&self) -> Envelope<'a> {
        Envelope { scope: self.scope }
    }

    #[must_use]
    pub fn replay(&self) -> Replay<'a> {
        Replay { scope: self.scope }
    }

    #[must_use]
    pub fn pending(&self) -> Pending<'a> {
        Pending { scope: self.scope }
    }

    #[must_use]
    pub fn settlement(&self) -> Settlement<'a> {
        Settlement { scope: self.scope }
    }

    #[must_use]
    pub fn doc(&self) -> RemoteDoc<'a> {
        RemoteDoc { scope: self.scope }
    }

    #[must_use]
    pub fn projection(&self) -> ProjectionHead<'a> {
        ProjectionHead { scope: self.scope }
    }

    #[must_use]
    pub fn page(&self) -> RemotePage<'a> {
        RemotePage { scope: self.scope }
    }

    #[doc(hidden)]
    pub fn consumed_seq(&self) -> Result<i64, StorageError> {
        self.scope.run(|txn| {
            let first = txn.driver.run_row(
                sql::replication::read_remote_push_envelopes(),
                vec![
                    text_value(txn.identity_key),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END),
                ],
                |row| txn.hydrate_push_envelope(&text_at(row, 1)?),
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

#[derive(Clone, Copy)]
pub struct Cursor<'a> {
    pub(super) scope: Scope<'a>,
}

impl Cursor<'_> {
    pub fn read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| {
            txn.driver
                .run_row(
                    sql::replication::read_remote_cursor(),
                    vec![
                        text_value(txn.identity_key),
                        text_value(remote_cursor_key_encode(subscription)),
                    ],
                    |row| optional_text_at(row, 0),
                )
                .map(Option::flatten)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn write(
        &self,
        subscription: &str,
        cursor: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.driver.execute(
                    sql::replication::write_remote_cursor(),
                    vec![
                        text_value(txn.identity_key),
                        text_value(remote_cursor_key_encode(subscription)),
                        Value::from_i64(0),
                        cursor.map_or(Value::Null, text_value),
                        Value::from_i64(now_ms),
                    ],
                )?;
                txn.origin_remote_cursor_write(subscription, cursor, None, now_ms)
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct Progress<'a> {
    pub(super) scope: Scope<'a>,
}

impl Progress<'_> {
    pub fn has(&self) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
            Ok(txn
                .driver
                .run_row(
                    sql::replication::remote_progress_has(),
                    vec![
                        text_value(txn.identity_key),
                        text_value(format!("{REMOTE_CURSOR_PREFIX}%")),
                    ],
                    |_row| Ok(()),
                )?
                .is_some())
        })
    }
}

#[derive(Clone, Copy)]
pub struct Subscription<'a> {
    pub(super) scope: Scope<'a>,
}

impl Subscription<'_> {
    pub fn list(&self) -> Result<Vec<String>, StorageError> {
        self.scope.run(|txn| {
            let mut subscriptions = Vec::new();
            txn.driver.run_rows(
                sql::projections::read_subscriptions(),
                vec![text_value(txn.identity_key)],
                |row| {
                    subscriptions.push(text_at(row, 0)?);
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
        self.scope.run(|txn| {
            let result = txn.atomic(|| {
                txn.materialize_dirty_heads_in_tx()?;
                let mut projection = AuthoritativeApplyResult {
                    committed: Vec::new(),
                    reroots: Vec::new(),
                };
                let projection_deleted = txn.membership_snapshot_write(
                    subscription,
                    &[],
                    &ResultDisclosure::default(),
                    now_ms,
                    &mut projection,
                )?;
                txn.driver.execute(
                    sql::replication::delete_remote_cursor(),
                    vec![
                        text_value(txn.identity_key),
                        text_value(remote_cursor_key_encode(subscription)),
                    ],
                )?;
                txn.origin_delete(OriginKind::RemoteCursor, subscription.as_bytes())?;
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

#[derive(Clone, Copy)]
pub struct Member<'a> {
    pub(super) scope: Scope<'a>,
}

impl Member<'_> {
    pub fn list(&self, subscription: &str) -> Result<Vec<RemoteMember>, StorageError> {
        self.scope.run(|txn| {
            let mut members = Vec::new();
            txn.driver.run_rows(
                sql::projections::read_membership(),
                vec![text_value(txn.identity_key), text_value(subscription)],
                |row| {
                    members.push(RemoteMember {
                        table: text_at(row, 0)?,
                        server_document_id: text_at(row, 1)?,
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

#[derive(Clone, Copy)]
pub struct Membership<'a> {
    pub(super) scope: Scope<'a>,
}

impl Membership<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self, subscription: &str) -> Result<Vec<RemoteMember>, StorageError> {
        self.scope
            .run(|txn| txn.remote().member().list(subscription))
    }

    pub fn range(&self, subscription: &str) -> Result<Option<MembershipRange>, StorageError> {
        self.scope.run(|txn| {
            txn.driver.run_row(
                sql::projections::read_membership_range(),
                vec![text_value(txn.identity_key), text_value(subscription)],
                |row| {
                    Ok(MembershipRange {
                        lower: optional_text_at(row, 0)?,
                        upper: optional_text_at(row, 1)?,
                        order: optional_text_at(row, 2)?,
                    })
                },
            )
        })
    }
}

#[derive(Clone, Copy)]
pub struct Envelope<'a> {
    pub(super) scope: Scope<'a>,
}

impl Envelope<'_> {
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn write(
        &self,
        op_id: &str,
        ordinal: i64,
        envelope_json: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.commit_seq_note(ordinal);
                txn.driver.execute(
                    sql::replication::write_remote_cursor(),
                    vec![
                        text_value(txn.identity_key),
                        text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}")),
                        Value::from_i64(ordinal),
                        text_value(envelope_json),
                        Value::from_i64(now_ms),
                    ],
                )?;
                txn.origin_write(
                    OriginKind::PushEnvelope,
                    op_id.as_bytes(),
                    envelope_json.as_bytes(),
                )
            })
        })
    }

    pub fn list(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        self.scope.run(|txn| {
            if num_items == 0 {
                return Ok(Vec::new());
            }
            let mut envelopes = Vec::with_capacity(num_items);
            txn.driver.run_rows_until(
                sql::replication::read_remote_push_envelopes(),
                vec![
                    text_value(txn.identity_key),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END),
                ],
                |row| {
                    envelopes.push(txn.hydrate_push_envelope(&text_at(row, 1)?)?);
                    Ok(if envelopes.len() == num_items {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    })
                },
            )?;
            Ok(envelopes)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn list_raw(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        self.scope.run(|txn| {
            if num_items == 0 {
                return Ok(Vec::new());
            }
            let mut envelopes = Vec::with_capacity(num_items);
            txn.driver.run_rows_until(
                sql::replication::read_remote_push_envelopes(),
                vec![
                    text_value(txn.identity_key),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX),
                    text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END),
                ],
                |row| {
                    envelopes.push(text_at(row, 1)?);
                    Ok(if envelopes.len() == num_items {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    })
                },
            )?;
            Ok(envelopes)
        })
    }
}

#[derive(Clone, Copy)]
pub struct Replay<'a> {
    pub(super) scope: Scope<'a>,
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
        self.scope.run(|txn| {
        if replay_id.is_empty() || replay_id == expected_replay_id {
            return Err(StorageError::Unsatisfiable(
                "remote replay id rotation requires a distinct non-empty id".to_owned(),
            ));
        }
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}");
        let commit_seq = txn
            .driver
            .run_row(
                sql::replication::read_remote_commit_seq(),
                vec![text_value(txn.identity_key), text_value(&watermark)],
                |row| int_at(row, 0),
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
                sql::replication::read_remote_cursor(),
                vec![text_value(txn.identity_key), text_value(&watermark)],
                |row| optional_text_at(row, 0),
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
                sql::replication::write_remote_cursor(),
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

#[derive(Clone, Copy)]
pub struct Pending<'a> {
    pub(super) scope: Scope<'a>,
}

impl Pending<'_> {
    pub fn read(&self) -> Result<RemotePending, StorageError> {
        self.scope.run(|txn| {
            let range = |start: &str, end: &str| {
                txn.driver
                    .run_row(
                        sql::replication::read_remote_pending(),
                        vec![
                            text_value(txn.identity_key),
                            text_value(start),
                            text_value(end),
                        ],
                        |row| int_at(row, 0),
                    )
                    .map(count)
            };
            let mutations = range(REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END)?;
            let uploads = txn
                .driver
                .run_row(
                    sql::assets::read_upload_pending(),
                    vec![text_value(txn.identity_key)],
                    |row| int_at(row, 0),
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

#[derive(Clone, Copy)]
pub struct Settlement<'a> {
    pub(super) scope: Scope<'a>,
}

impl Settlement<'_> {
    pub fn write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        self.scope.run(|txn| {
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

#[derive(Clone, Copy)]
pub struct RemoteDoc<'a> {
    pub(super) scope: Scope<'a>,
}

impl RemoteDoc<'_> {
    pub fn read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            txn.remote_doc_read(table, local_document_id)
        })
    }
}

#[derive(Clone, Copy)]
pub struct ProjectionHead<'a> {
    pub(super) scope: Scope<'a>,
}

impl ProjectionHead<'_> {
    pub fn read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            txn.remote_projection_read(table, server_document_id)
        })
    }
}

#[derive(Clone, Copy)]
pub struct RemotePage<'a> {
    pub(super) scope: Scope<'a>,
}

impl RemotePage<'_> {
    pub fn write(&self, pull: &RemotePageWrite) -> Result<RemotePageWriteResult, StorageError> {
        self.scope.run(|txn| {
            if pull.subscription.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "remote pull subscription must not be empty".to_owned(),
                ));
            }
            txn.validate_remote_pull(pull)?;
            let result = txn.atomic(|| txn.remote_page_write(pull))?;
            txn.store()
                .observe_commit_results(&result.projection.committed);
            txn.store().observe_authoritative_clocks(&pull.projections);
            #[cfg(debug_assertions)]
            txn.store().debug_assert_rev_invariants();
            Ok(result)
        })
    }
}
