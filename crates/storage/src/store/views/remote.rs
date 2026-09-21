use super::Scope;
use super::{scoped, subviews};
use crate::sql;
use crate::store::remote::ResultDisclosure;
use crate::store::{
    count, remote_cursor_key_encode, text_value, AuthoritativeApplyResult, ControlFlow, Ident,
    MembershipRange, OriginKind, RemoteMember, RemotePageWrite, RemotePageWriteResult,
    RemotePending, RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult,
    RowHead, StorageError, Txn, Value, REMOTE_CURSOR_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX,
    REMOTE_PUSH_ENVELOPE_PREFIX_END,
};

scoped! { Remote, Cursor, Progress, Subscription, Member, Membership, Envelope, Replay, Pending, Settlement, RemoteDoc, ProjectionHead, RemotePage }

subviews!(Remote {
    cursor: Cursor,
    progress: Progress,
    subscription: Subscription,
    member: Member,
    membership: Membership,
    envelope: Envelope,
    replay: Replay,
    pending: Pending,
    settlement: Settlement,
    doc: RemoteDoc,
    projection: ProjectionHead,
    page: RemotePage,
});

impl Remote<'_> {
    #[doc(hidden)]
    pub fn consumed_seq(&self) -> Result<i64, StorageError> {
        self.scope.run(|txn| {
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
        self.scope.run(|txn| {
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
                    sql::replication::WRITE_REMOTE_CURSOR,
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

impl Progress<'_> {
    pub fn has(&self) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
            Ok(txn
                .driver
                .run_row(
                    sql::replication::REMOTE_PROGRESS_HAS,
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

impl Subscription<'_> {
    pub fn list(&self) -> Result<Vec<String>, StorageError> {
        self.scope.run(|txn| {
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
                    sql::replication::DELETE_REMOTE_CURSOR,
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

impl Member<'_> {
    pub fn list(&self, subscription: &str) -> Result<Vec<RemoteMember>, StorageError> {
        self.scope.run(|txn| {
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

impl Membership<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self, subscription: &str) -> Result<Vec<RemoteMember>, StorageError> {
        self.scope
            .run(|txn| txn.remote().member().list(subscription))
    }

    pub fn range(&self, subscription: &str) -> Result<Option<MembershipRange>, StorageError> {
        self.scope.run(|txn| {
            txn.driver.run_row(
                sql::projections::READ_MEMBERSHIP_RANGE,
                vec![text_value(txn.identity_key), text_value(subscription)],
                |row| {
                    Ok(MembershipRange {
                        lower: row.optional_text(0)?,
                        upper: row.optional_text(1)?,
                        order: row.optional_text(2)?,
                    })
                },
            )
        })
    }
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
                    sql::replication::WRITE_REMOTE_CURSOR,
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
        self.scope
            .run(|txn| txn.push_envelopes(num_items, Txn::hydrate_push_envelope))
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn list_raw(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        self.scope
            .run(|txn| txn.push_envelopes(num_items, |_, stored| Ok(stored.to_owned())))
    }
}

impl Txn<'_> {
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
        self.scope.run(|txn| {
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
