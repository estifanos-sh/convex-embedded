use super::{
    blob_at, cols_are_in_table_order, combine_rollback, crdt_effect_reference_encode,
    crdt_hydrated_field_key, durable_doc_data, hex, int_at, is_local_document_id_for_table,
    is_sha256_hex, json_array_values_mut, json_bytes, json_decode, json_map_str, json_str, lock,
    optional_text_at, origin_key, projection_logical_clock, real_at, record_order,
    remote_cursor_key_encode, remote_doc_encode, remote_doc_id_encode,
    remote_member_projection_hash, result_disclosed_rows, result_disclosed_rows_from_paths,
    result_paths_encode, revision_checkpoint_blob_keys, row_to_id_mapping, sql, text_at,
    text_value, validate_ident, ArchiveServerIds, AuthoritativeApplyResult, AuthoritativeRow,
    BTreeMap, ColValue, CommitOptions, CommitResult, CommitSource, ControlFlow, CrdtChangeField,
    DeleteIn, Digest, EmbeddedStore, FxHashMap, FxHashSet, IdMapping, IdMappingContent,
    MembershipRange, OriginKind, ProjectionRemoteIdMapping, RecordOrder, RemoteMember,
    RemotePageWrite, RemotePageWriteResult, RemotePending, RemoteSeedRecord,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    RowChange, RowChangeOp, RowHead, Sha256, StorageError, SubscriptionStateDigest, Value,
    WriteBatch, REMOTE_CURSOR_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END,
    REMOTE_SEED_MIN_BATCH, REMOTE_SEED_PARAMETER_BUDGET,
};

impl EmbeddedStore {
    pub(super) fn write_push_envelope_unlocked(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(push) = options.push() else {
            return Ok(());
        };
        let envelope_json = push.json.as_str();
        let now_ms = push.now_ms;
        let mutation_id = push.mutation_id.as_str();
        let mut envelope: serde_json::Value =
            serde_json::from_str(envelope_json).map_err(|error| StorageError::Decode {
                expected: "push envelope JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let object = envelope
            .as_object_mut()
            .ok_or_else(|| StorageError::Decode {
                expected: "push envelope object",
                index: 0,
                got: envelope_json.chars().take(32).collect(),
            })?;
        if object.get("mutationId").and_then(serde_json::Value::as_str) != Some(mutation_id) {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        object.insert(
            "commitSeq".to_owned(),
            serde_json::Value::from(result.commit_seq),
        );
        if !object.get("crdt").is_some_and(serde_json::Value::is_array) {
            return Err(StorageError::Decode {
                expected: "push envelope crdt array",
                index: 0,
                got: "missing crdt".to_owned(),
            });
        }
        object.insert(
            "crdt".to_owned(),
            crdt_effect_reference_encode(&result.crdt_ops),
        );
        for checkpoint in json_array_values_mut(&mut envelope, "revisionCheckpoints")? {
            self.revision_checkpoint_blob_write_unlocked(mutation_id, checkpoint)?;
        }
        let envelope_json =
            serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
                expected: "encoded push envelope",
                index: 0,
                got: error.to_string(),
            })?;
        self.driver.execute(
            sql::replication::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                Value::from_i64(result.commit_seq),
                text_value(envelope_json.clone()),
                Value::from_i64(now_ms),
            ],
        )?;
        self.origin_write_unlocked(
            OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            envelope_json.as_bytes(),
        )
    }

    /// Move one checkpoint's inline snapshot bytes into local blob storage and leave a `blobKey`
    /// reference behind, so the durable envelope never carries a second copy of causal bytes.
    pub(super) fn revision_checkpoint_blob_write_unlocked(
        &self,
        mutation_id: &str,
        checkpoint: &mut serde_json::Value,
    ) -> Result<(), StorageError> {
        let ordinal = checkpoint
            .get("ordinal")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| json_decode("revision checkpoint ordinal"))?;
        for snapshot in json_array_values_mut(checkpoint, "snapshots")? {
            let snapshot = snapshot
                .as_object_mut()
                .ok_or_else(|| json_decode("revision checkpoint snapshot"))?;
            let field = json_map_str(snapshot, "field", "revision checkpoint field")?;
            let hash = json_map_str(snapshot, "hash", "revision checkpoint hash")?;
            let bytes = json_bytes(snapshot.get("bytes"), "revision checkpoint bytes")?;
            if hex(&Sha256::digest(&bytes)) != hash {
                return Err(StorageError::Unsatisfiable(
                    "revision checkpoint hash does not match its bytes".to_owned(),
                ));
            }
            let blob_key = format!("revision-checkpoint/{mutation_id}/{ordinal}/{field}/{hash}");
            self.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(blob_key.clone()),
                    Value::Blob(bytes),
                ],
            )?;
            snapshot.remove("bytes");
            snapshot.insert("blobKey".to_owned(), serde_json::Value::String(blob_key));
        }
        Ok(())
    }

    pub fn remote_cursor_read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(remote_cursor_key_encode(subscription)),
                ],
                |row| optional_text_at(row, 0),
            )
            .map(Option::flatten)
    }

    pub fn remote_progress_has(&self) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        Ok(self
            .driver
            .run_row(
                sql::replication::remote_progress_has(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(format!("{REMOTE_CURSOR_PREFIX}%")),
                ],
                |_row| Ok(()),
            )?
            .is_some())
    }

    pub fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut subscriptions = Vec::new();
        self.driver.run_rows(
            sql::projections::read_subscriptions(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                subscriptions.push(text_at(row, 0)?);
                Ok(())
            },
        )?;
        subscriptions.sort();
        Ok(subscriptions)
    }

    pub fn remote_member_read(
        &self,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut members = Vec::new();
        self.driver.run_rows(
            sql::projections::read_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                members.push(RemoteMember {
                    table: text_at(row, 0)?,
                    server_document_id: text_at(row, 1)?,
                });
                Ok(())
            },
        )?;
        members.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        Ok(members)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn subscription_membership_read(
        &self,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        self.remote_member_read(subscription)
    }

    /// Inject a queued envelope for protocol tests that need a server-authored or malformed state.
    /// Production callers can enqueue only through [`Self::commit`].
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn remote_push_envelope_write(
        &self,
        op_id: &str,
        ordinal: i64,
        envelope_json: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.commit_seq_note_unlocked(ordinal);
            self.driver.execute(
                sql::replication::write_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}")),
                    Value::from_i64(ordinal),
                    text_value(envelope_json.to_owned()),
                    Value::from_i64(now_ms),
                ],
            )?;
            self.origin_write_unlocked(
                OriginKind::PushEnvelope,
                op_id.as_bytes(),
                envelope_json.as_bytes(),
            )
        })
    }

    /// Pending push envelope JSON in local commit order, bounded by `num_items`.
    pub fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.operation_lock);
        let mut envelopes = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::replication::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX.to_owned()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END.to_owned()),
            ],
            |row| {
                envelopes.push(self.hydrate_push_envelope_unlocked(&text_at(row, 1)?)?);
                Ok(if envelopes.len() == num_items {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )?;
        Ok(envelopes)
    }

    #[doc(hidden)]
    pub fn remote_consumed_seq(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        let first = self.driver.run_row(
            sql::replication::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX.to_owned()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END.to_owned()),
            ],
            |row| self.hydrate_push_envelope_unlocked(&text_at(row, 1)?),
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
            None => self.commit_seq_high_unlocked(),
        }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn remote_push_envelope_raw_read(
        &self,
        num_items: usize,
    ) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.operation_lock);
        let mut envelopes = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::replication::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX.to_owned()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END.to_owned()),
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
    }

    /// Rebuild a queued envelope into the transient, byte-carrying form the push request needs.
    /// The durable row keeps references only; the resolved bytes never go back to storage.
    pub(super) fn hydrate_push_envelope_unlocked(
        &self,
        envelope_json: &str,
    ) -> Result<String, StorageError> {
        let mut envelope =
            serde_json::from_str::<serde_json::Value>(envelope_json).map_err(|error| {
                StorageError::Decode {
                    expected: "queued push envelope JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })?;
        for effect in json_array_values_mut(&mut envelope, "crdt")? {
            let effect = effect.as_object_mut().ok_or_else(|| StorageError::Decode {
                expected: "queued push CRDT effect",
                index: 0,
                got: "non-object effect".to_owned(),
            })?;
            let payload = self.crdt_effect_payload_read_unlocked(effect)?;
            effect.insert(
                "payload".to_owned(),
                serde_json::json!({ "$bytes": base64::encode(payload) }),
            );
        }
        for checkpoint in json_array_values_mut(&mut envelope, "revisionCheckpoints")? {
            for snapshot in json_array_values_mut(checkpoint, "snapshots")? {
                let snapshot = snapshot
                    .as_object_mut()
                    .ok_or_else(|| json_decode("queued revision checkpoint snapshot"))?;
                let bytes = self.revision_checkpoint_blob_read_unlocked(snapshot)?;
                snapshot.insert(
                    "bytes".to_owned(),
                    serde_json::json!({ "$bytes": base64::encode(bytes) }),
                );
                snapshot.remove("blobKey");
            }
        }
        serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
            expected: "hydrated push envelope JSON",
            index: 0,
            got: error.to_string(),
        })
    }

    /// Read one staged revision-checkpoint snapshot back out of local blob storage, rejecting a
    /// queued snapshot that kept its bytes and a blob that no longer matches its reference hash.
    pub(super) fn revision_checkpoint_blob_read_unlocked(
        &self,
        snapshot: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        if snapshot.contains_key("bytes") {
            return Err(StorageError::Unsatisfiable(
                "queued revision checkpoint retained snapshot bytes".to_owned(),
            ));
        }
        let blob_key = json_map_str(snapshot, "blobKey", "queued revision checkpoint blobKey")?;
        let expected_hash = json_map_str(snapshot, "hash", "queued revision checkpoint hash")?;
        let bytes = self
            .driver
            .run_row(
                sql::ledger::read_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(blob_key.to_owned()),
                ],
                |row| blob_at(row, 0),
            )?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("queued revision checkpoint blob is absent".to_owned())
            })?;
        if hex(&Sha256::digest(&bytes)) != expected_hash {
            return Err(StorageError::Unsatisfiable(
                "queued revision checkpoint blob hash does not match its reference".to_owned(),
            ));
        }
        Ok(bytes)
    }

    /// Atomically rotate only the hosted replay-attempt id for an exact queued mutation.
    ///
    /// The logical mutation id, commit sequence, CRDT payloads, and every local document row stay
    /// unchanged. This is intentionally compare-and-swap shaped so a crashed recovery retries the
    /// already-persisted attempt instead of creating another one.
    pub fn remote_push_replay_write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        if replay_id.is_empty() || replay_id == expected_replay_id {
            return Err(StorageError::Unsatisfiable(
                "remote replay id rotation requires a distinct non-empty id".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}");
        let commit_seq = self
            .driver
            .run_row(
                sql::replication::read_remote_commit_seq(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(watermark.clone()),
                ],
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
        let envelope_json = self
            .driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(watermark.clone()),
                ],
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
        self.driver.execute(
            sql::replication::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(watermark),
                Value::from_i64(commit_seq),
                text_value(encoded.clone()),
                Value::from_i64(now_ms),
            ],
        )?;
        self.origin_write_unlocked(
            OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            encoded.as_bytes(),
        )
    }

    /// Exact durable work counts used by the remote actor's convergence snapshot.
    pub fn remote_pending_read(&self) -> Result<RemotePending, StorageError> {
        let _guard = lock(&self.operation_lock);
        let range = |start: &str, end: &str| {
            self.driver
                .run_row(
                    sql::replication::read_remote_pending(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(start.to_owned()),
                        text_value(end.to_owned()),
                    ],
                    |row| int_at(row, 0),
                )
                .map(|value| value.unwrap_or(0).max(0) as usize)
        };
        let mutations = range(REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END)?;
        let uploads = self
            .driver
            .run_row(
                sql::assets::read_upload_pending(),
                vec![text_value(self.identity_key.clone())],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0)
            .max(0) as usize;
        Ok(RemotePending {
            mutations,
            settlements: 0,
            uploads,
        })
    }

    /// Apply every local consequence of one terminal hosted push verdict in one transaction.
    pub fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        self.validate_remote_push_settlement(settlement)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written = self.remote_settlement_write_unlocked(settlement);
        match written {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    lock(&self.hydrated_field_cache).clear();
                    self.observe_commit_results(&result.projection.committed);
                    let projections = match &settlement.outcome {
                        RemoteSettlementOutcome::Applied { projections, .. }
                        | RemoteSettlementOutcome::Rejected { projections, .. } => projections,
                    };
                    self.observe_authoritative_clocks(projections);
                    Ok(result)
                }
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    pub(super) fn remote_settlement_write_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        let commit_seq = self.remote_push_commit_seq_unlocked(settlement)?;
        let projection = match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                crdt,
            } => self.remote_push_apply_unlocked(
                settlement,
                commit_seq,
                ids,
                schedules,
                projections,
                crdt,
            )?,
            RemoteSettlementOutcome::Rejected {
                schedules,
                targets,
                projections,
                crdt,
            } => self.remote_push_reject_unlocked(
                settlement,
                commit_seq,
                schedules,
                targets,
                projections,
                crdt.as_ref(),
            )?,
        };
        Ok(RemoteSettlementWriteResult { projection })
    }

    pub(super) fn remote_push_commit_seq_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<i64, StorageError> {
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{}", settlement.mutation_id);
        let commit_seq = self
            .driver
            .run_row(
                sql::replication::read_remote_commit_seq(),
                vec![text_value(self.identity_key.clone()), text_value(watermark)],
                |row| int_at(row, 0),
            )?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {} must exist before settlement",
                    settlement.mutation_id
                ))
            })?;
        if commit_seq != settlement.expected_commit_seq {
            return Err(StorageError::Unsatisfiable(format!(
                "push settlement commit sequence {} does not match queued sequence {commit_seq}",
                settlement.expected_commit_seq
            )));
        }
        Ok(commit_seq)
    }

    pub(super) fn remote_push_apply_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
        commit_seq: i64,
        ids: &[crate::types::RemoteIdMapping],
        schedules: &[crate::types::RemoteScheduleMapping],
        projections: &[AuthoritativeRow],
        crdt: &[crate::types::CrdtRemoteWrite],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        self.schedule_remote_complete_unlocked(schedules, settlement.now_ms)?;
        for mapping in ids {
            self.projection_map_remote_id_unlocked(
                &mapping.table,
                &mapping.server_document_id,
                Some(&mapping.local_document_id),
                settlement.now_ms,
            )?;
        }
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            let mapping = self.projection_map_remote_id_unlocked(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                settlement.now_ms,
            )?;
            let confirmed_own_delete = self
                .read_dirty_head_unlocked(&projection.table, &mapping.local_id)?
                .is_some_and(|head| {
                    head.updated_commit_seq == settlement.expected_commit_seq
                        && head.change.op == RowChangeOp::Delete
                });
            if confirmed_own_delete {
                self.driver.execute(
                    sql::crdt_state::delete_local_fields_row(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(projection.table.clone()),
                        text_value(mapping.local_id),
                    ],
                )?;
            }
        }
        let projection =
            self.remote_settle_applied_unlocked(projections, settlement.expected_commit_seq)?;
        self.remote_push_complete_unlocked(
            &settlement.mutation_id,
            crdt,
            settlement.now_ms,
            commit_seq,
        )?;
        Ok(projection)
    }

    pub(super) fn remote_push_reject_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
        commit_seq: i64,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
        crdt: Option<&crate::crdt::CrdtRejection>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        for job_id in schedules {
            self.schedule_fail_unlocked(job_id, settlement.now_ms)?;
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        for target in targets {
            let (reroot, commit) = self.remote_settle_rejected_dirty_unlocked(
                &target.table,
                &target.local_document_id,
                target.server_rev_id.as_deref(),
                target.retain,
                settlement.expected_commit_seq,
                settlement.now_ms,
            )?;
            reroots.extend(reroot);
            committed.extend(commit);
        }
        self.crdt_reject_envelope_unlocked(&settlement.mutation_id, settlement.now_ms, crdt)?;
        let authoritative =
            self.remote_settle_applied_unlocked(projections, settlement.expected_commit_seq)?;
        committed.extend(authoritative.committed);
        reroots.extend(authoritative.reroots);
        self.remote_push_complete_unlocked(
            &settlement.mutation_id,
            &[],
            settlement.now_ms,
            commit_seq,
        )?;
        Ok(AuthoritativeApplyResult { committed, reroots })
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn remote_push_complete_unlocked(
        &self,
        op_id: &str,
        crdt: &[crate::types::CrdtRemoteWrite],
        now_ms: i64,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let push_watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}");
        let revision_blob_keys = self
            .driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(push_watermark.clone()),
                ],
                |row| optional_text_at(row, 0),
            )?
            .flatten()
            .map(|json| revision_checkpoint_blob_keys(&json))
            .transpose()?;
        for write in crdt {
            let mut manifest = self
                .crdt_manifest_read_unlocked(&write.table, &write.id, &write.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "settled CRDT field is missing: {}.{}:{}",
                        write.table, write.field, write.id
                    ))
                })?;
            if manifest.kind != write.kind {
                return Err(StorageError::Unsatisfiable(
                    "settled CRDT effect changed its field kind".to_owned(),
                ));
            }
            self.crdt_remote_effect_write_unlocked(
                &write.table,
                &write.id,
                &write.field,
                write.kind,
                manifest.epoch,
                &crate::types::RemoteCrdtEffect {
                    effect_id: write.effect_id.clone(),
                    cursor: write.cursor.clone(),
                    payload: write.payload.clone(),
                    hash: write.hash.clone(),
                },
                now_ms,
            )?;
            if manifest
                .accepted_cursor
                .as_deref()
                .is_none_or(|cursor| cursor < write.cursor.as_str())
            {
                manifest.accepted_cursor = Some(write.cursor.clone());
            }
            manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
            })?;
            let (accepted, _) = self.crdt_repository_hydrate_accepted_unlocked(&manifest)?;
            let (hydrated, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = hydrated.frontier();
            self.crdt_manifest_write_unlocked(&manifest)?;
            lock(&self.hydrated_field_cache).insert(
                crdt_hydrated_field_key(&manifest),
                hydrated,
                bytes,
            );
        }
        self.driver.execute(
            sql::replication::delete_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(push_watermark),
            ],
        )?;
        for blob_key in revision_blob_keys.unwrap_or_default() {
            self.driver.execute(
                sql::ledger::delete_blob(),
                vec![text_value(self.identity_key.clone()), text_value(blob_key)],
            )?;
        }
        self.origin_delete_unlocked(OriginKind::PushEnvelope, op_id.as_bytes())?;
        self.origin_delete_unlocked(OriginKind::Mutation, op_id.as_bytes())?;
        for write in crdt {
            self.origin_delete_unlocked(
                OriginKind::CrdtEffect,
                &origin_key(&[
                    commit_seq.to_be_bytes().as_slice(),
                    write.table.as_bytes(),
                    write.id.as_bytes(),
                    write.field.as_bytes(),
                    write.effect_id.as_bytes(),
                ]),
            )?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "testkit mirrors the owned binding cursor shape"
    )]
    pub fn remote_cursor_write(
        &self,
        subscription: &str,
        cursor: Option<String>,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::write_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(remote_cursor_key_encode(subscription)),
                    Value::from_i64(0),
                    cursor.clone().map_or(Value::Null, text_value),
                    Value::from_i64(now_ms),
                ],
            )?;
            self.origin_remote_cursor_write_unlocked(subscription, cursor.as_deref(), None, now_ms)
        })
    }

    /// Read a subscription's stored index-range descriptor for range-coverage checks. All
    /// of a subscription's edges carry the same descriptor, so the first row answers.
    pub fn membership_range_read(
        &self,
        subscription: &str,
    ) -> Result<Option<MembershipRange>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::projections::read_membership_range(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                Ok(MembershipRange {
                    lower: optional_text_at(row, 0)?,
                    upper: optional_text_at(row, 1)?,
                    order: optional_text_at(row, 2)?,
                })
            },
        )
    }

    pub fn remote_doc_read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.remote_doc_read_unlocked(table, local_document_id)
    }

    /// Point-read one durable projection by the server id the deployment discloses. Acceptance of a
    /// delivered pull change is a statement about what this store currently holds, never about the
    /// last wire message a driver saw, so the decision must resolve through this read.
    pub fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.remote_projection_read_unlocked(table, server_document_id)
    }

    pub(super) fn remote_settle_rejected_dirty_unlocked(
        &self,
        table: &str,
        local_id: &str,
        server_rev_id: Option<&str>,
        retain: bool,
        expected_commit_seq: i64,
        now_ms: i64,
    ) -> Result<(Option<crate::types::RetainedRevision>, Option<CommitResult>), StorageError> {
        validate_ident(table)?;
        if self
            .read_dirty_head_unlocked(table, local_id)?
            .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
        {
            return Ok((None, None));
        }
        let Some(dirty) = self.read_pending_local_edit_unlocked(table, local_id)? else {
            return Ok((None, None));
        };
        let projection = self.remote_doc_read_unlocked(table, local_id)?;
        let accepted_row = projection
            .as_ref()
            .and_then(|state| state.server_row.clone());
        let current_root_id = projection
            .as_ref()
            .and_then(|state| state.current_root_id.clone());
        let base_root_id = dirty.base_root_id.or_else(|| current_root_id.clone());
        let base_node_id = dirty.base_node_id;
        let reroot = if retain {
            self.materialize_dirty_head_for_row_unlocked(table, local_id)?;
            self.archive_current_rev_unlocked(
                table,
                local_id,
                ArchiveServerIds {
                    server_rev_id: server_rev_id.map(str::to_owned),
                    server_root_id: None,
                    server_node_id: None,
                    base_root_id: base_root_id.clone(),
                    base_node_id: base_node_id.clone(),
                },
                now_ms,
            )?
            .map(|archived_rev_id| crate::types::RetainedRevision {
                table: table.to_owned(),
                local_document_id: local_id.to_owned(),
                archived_rev_id,
                server_rev_id: server_rev_id.map(str::to_owned),
            })
        } else {
            None
        };
        let batch = match accepted_row.as_ref() {
            Some(row) => WriteBatch {
                doc_writes: vec![remote_doc_encode(
                    self.def(table)?.as_ref(),
                    local_id,
                    row,
                    now_ms,
                )?],
                ..WriteBatch::default()
            },
            None => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: local_id.to_owned(),
                }],
                ..WriteBatch::default()
            },
        };
        let restored = self.commit_unlocked(
            &batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        if accepted_row.is_some() {
            self.clear_current_rev_unlocked(table, local_id)?;
        } else {
            self.rev_delete_current_unlocked(table, local_id)?;
            self.origin_delete_unlocked(
                OriginKind::RemoteProjection,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )?;
        }
        self.clear_pending_row_unlocked(table, local_id)?;
        Ok((reroot, Some(restored)))
    }

    pub(super) fn crdt_reject_envelope_unlocked(
        &self,
        mutation_id: &str,
        now_ms: i64,
        rejection: Option<&crate::crdt::CrdtRejection>,
    ) -> Result<(), StorageError> {
        let payload = self
            .driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                ],
                |row| optional_text_at(row, 0),
            )?
            .flatten()
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected push envelope is missing".to_owned())
            })?;
        let envelope = serde_json::from_str::<serde_json::Value>(&payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        let mut changed = FxHashSet::default();
        for reference in envelope
            .get("crdt")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let table = json_str(reference, "table")?;
            let row_id = json_str(reference, "rowId")?;
            let field = json_str(reference, "field")?;
            let effect_id = json_str(reference, "effectId")?;
            let hash = json_str(reference, "hash")?;
            let manifest = self
                .crdt_manifest_read_unlocked(table, row_id, field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected CRDT field is missing".to_owned())
                })?;
            let effect = self
                .crdt_effect_read_unlocked(table, row_id, field, effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected CRDT effect is missing".to_owned())
                })?;
            if effect.hash != hash {
                return Err(StorageError::Unsatisfiable(
                    "rejected CRDT effect hash does not match its queued reference".to_owned(),
                ));
            }
            if let Some(rejection) = rejection {
                self.crdt_refusal_retain_unlocked(table, row_id, field, effect_id, rejection)?;
                changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
            }
            match effect.status {
                crate::types::CrdtEffectStatus::Pending => {
                    self.driver.execute(
                        sql::crdt_state::reject_crdt_effect(),
                        vec![
                            text_value(self.identity_key.clone()),
                            text_value(table.to_owned()),
                            text_value(row_id.to_owned()),
                            text_value(field.to_owned()),
                            Value::from_i64(manifest.epoch),
                            text_value(effect_id.to_owned()),
                        ],
                    )?;
                    changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
                }
                crate::types::CrdtEffectStatus::Rejected => {}
                crate::types::CrdtEffectStatus::Applied => {
                    return Err(StorageError::Unsatisfiable(
                        "rejected CRDT effect was already accepted".to_owned(),
                    ));
                }
            }
        }
        for (table, row_id, field) in changed {
            let mut manifest = self
                .crdt_manifest_read_unlocked(&table, &row_id, &field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected CRDT manifest is missing".to_owned())
                })?;
            manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
            })?;
            let (accepted, _) = self.crdt_repository_hydrate_accepted_unlocked(&manifest)?;
            let (hydrated, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = hydrated.frontier();
            self.crdt_manifest_write_unlocked(&manifest)?;
            lock(&self.hydrated_field_cache).insert(
                crdt_hydrated_field_key(&manifest),
                hydrated,
                bytes,
            );
        }
        let _ = now_ms;
        Ok(())
    }

    pub fn schema_table_names(&self) -> Vec<String> {
        let mut names: Vec<_> = lock(&self.tables).keys().cloned().collect();
        names.sort();
        names
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn remote_doc_page_write_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        if let Some(seed) = self.remote_doc_page_seed_unlocked(records)? {
            return Ok(seed);
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        let mut archived_current_local_ids = FxHashSet::default();
        for record in records {
            let table = self.def(&record.table)?;
            let mapping = self.projection_map_remote_id_unlocked(
                &record.table,
                &record.server_document_id,
                record.local_document_id.as_deref(),
                record.received_time,
            )?;
            let local_id = mapping.local_id;
            let stale_document_ids = mapping.stale_document_ids;
            for stale_id in &stale_document_ids {
                self.detach_stale_projection_document_unlocked(record, stale_id, &mut reroots)?;
            }
            let existing_projection = self.remote_doc_read_unlocked(&record.table, &local_id)?;
            let dirty_current = self.read_pending_local_edit_unlocked(&record.table, &local_id)?;
            let remote_matches_dirty_base = dirty_current.as_ref().is_some_and(|dirty| {
                dirty.base_projection_hash.as_deref() == Some(record.plain_hash.as_str())
            });
            let order = if remote_matches_dirty_base {
                RecordOrder::Stale
            } else {
                record_order(record, existing_projection.as_ref())
            };
            // Membership exit deliberately retains the authoritative projection metadata while
            // removing the materialized document. If the same row later re-enters a subscription,
            // an equal projection hash is not a zero-write duplicate: the document must be
            // materialized again. Treat `Known` as a no-op only while its physical row exists.
            let order = if matches!(order, RecordOrder::Known)
                && record.row.is_some()
                && self.doc_read_unlocked(&record.table, &local_id)?.is_none()
            {
                RecordOrder::Adopt
            } else {
                order
            };
            match order {
                RecordOrder::Stale => {
                    if let Some(commit) = self
                        .delete_stale_projection_rows_unlocked(&record.table, &stale_document_ids)?
                    {
                        committed.push(commit);
                    }
                    continue;
                }
                RecordOrder::Known => {
                    let head = RowHead {
                        current_rev_id: existing_projection.as_ref().map_or_else(
                            || "main".to_owned(),
                            |state| state.current_rev_id.clone(),
                        ),
                        server_base: Some(record.plain_hash.clone()),
                        server_row: record.row.clone(),
                        current_node_id: record.current_node_id.clone(),
                        current_root_id: record.current_root_id.clone(),
                        local_document_id: local_id.clone(),
                        projection_hash: record.projection_hash.clone(),
                        server_document_id: record.server_document_id.clone(),
                        table: record.table.clone(),
                        updated_time: record.received_time,
                        logical_clock: projection_logical_clock(
                            record,
                            existing_projection.as_ref(),
                        ),
                    };
                    self.remote_doc_write_unlocked(&head)?;
                    self.origin_remote_projection_write_unlocked(&head)?;
                    self.clear_current_rev_unlocked(&record.table, &local_id)?;
                    if let Some(commit) = self
                        .delete_stale_projection_rows_unlocked(&record.table, &stale_document_ids)?
                    {
                        committed.push(commit);
                    }
                    continue;
                }
                RecordOrder::Adopt => {}
            }
            let batch = match &record.row {
                Some(row) => WriteBatch {
                    doc_writes: vec![remote_doc_encode(
                        &table,
                        &local_id,
                        row,
                        record.received_time,
                    )?],
                    local_field_writes: vec![],
                    local_field_deletes: vec![],
                    crdt_ops: vec![],
                    crdt_restores: vec![],
                    fresh_ids: vec![],
                    data_only_ids: vec![],
                    commit_ts_doc_writes: vec![],
                    commit_ts_local_field_writes: vec![],
                    schedules: vec![],
                    id_mappings: vec![IdMapping {
                        created_time: record.received_time,
                        local_id: local_id.clone(),
                        mapping: IdMappingContent::Mapped {
                            convex_id: record.server_document_id.clone(),
                        },
                        table: record.table.clone(),
                        updated_time: record.received_time,
                    }],
                    deletes: stale_document_ids
                        .iter()
                        .map(|id| crate::types::DeleteIn {
                            id: id.clone(),
                            table: record.table.clone(),
                        })
                        .collect(),
                },
                None => WriteBatch {
                    doc_writes: Vec::new(),
                    local_field_writes: vec![],
                    local_field_deletes: vec![],
                    crdt_ops: vec![],
                    crdt_restores: vec![],
                    fresh_ids: vec![],
                    data_only_ids: vec![],
                    commit_ts_doc_writes: vec![],
                    commit_ts_local_field_writes: vec![],
                    schedules: vec![],
                    id_mappings: vec![IdMapping {
                        created_time: record.received_time,
                        local_id: local_id.clone(),
                        mapping: IdMappingContent::Deleted {
                            convex_id: Some(record.server_document_id.clone()),
                        },
                        table: record.table.clone(),
                        updated_time: record.received_time,
                    }],
                    deletes: std::iter::once(local_id.clone())
                        .chain(stale_document_ids.iter().cloned())
                        .collect::<FxHashSet<_>>()
                        .into_iter()
                        .map(|id| crate::types::DeleteIn {
                            id,
                            table: record.table.clone(),
                        })
                        .collect(),
                },
            };
            if let Some(dirty) =
                dirty_current.filter(|_| archived_current_local_ids.insert(local_id.clone()))
            {
                self.materialize_dirty_head_for_row_unlocked(&record.table, &local_id)?;
                let base_root_id = dirty
                    .base_root_id
                    .or_else(|| record.current_root_id.clone());
                let base_node_id = dirty.base_node_id;
                if let Some(archived_rev_id) = self.archive_current_rev_unlocked(
                    &record.table,
                    &local_id,
                    ArchiveServerIds {
                        server_rev_id: None,
                        server_root_id: None,
                        server_node_id: None,
                        base_root_id: base_root_id.clone(),
                        base_node_id: base_node_id.clone(),
                    },
                    record.received_time,
                )? {
                    reroots.push(crate::types::RetainedRevision {
                        table: record.table.clone(),
                        local_document_id: local_id.clone(),
                        archived_rev_id,
                        server_rev_id: None,
                    });
                }
                self.clear_pending_row_unlocked(&record.table, &local_id)?;
            }
            let commit = self.commit_unlocked(
                &batch,
                &CommitOptions {
                    source: CommitSource::Remote,
                    ..CommitOptions::default()
                },
            )?;
            if record.row.is_some() {
                let head = RowHead {
                    current_rev_id: "main".to_owned(),
                    server_base: Some(record.plain_hash.clone()),
                    server_row: record.row.clone(),
                    current_node_id: record.current_node_id.clone(),
                    current_root_id: record.current_root_id.clone(),
                    local_document_id: local_id.clone(),
                    projection_hash: record.projection_hash.clone(),
                    server_document_id: record.server_document_id.clone(),
                    table: record.table.clone(),
                    updated_time: record.received_time,
                    logical_clock: projection_logical_clock(record, existing_projection.as_ref()),
                };
                self.remote_doc_write_unlocked(&head)?;
                self.origin_remote_projection_write_unlocked(&head)?;
            } else {
                self.rev_delete_current_unlocked(&record.table, &local_id)?;
                let head = RowHead {
                    current_rev_id: "main".to_owned(),
                    server_base: Some(record.plain_hash.clone()),
                    server_row: None,
                    current_node_id: record.current_node_id.clone(),
                    current_root_id: record.current_root_id.clone(),
                    local_document_id: local_id.clone(),
                    projection_hash: record.projection_hash.clone(),
                    server_document_id: record.server_document_id.clone(),
                    table: record.table.clone(),
                    updated_time: record.received_time,
                    logical_clock: projection_logical_clock(record, existing_projection.as_ref()),
                };
                self.remote_doc_write_unlocked(&head)?;
                self.origin_remote_projection_write_unlocked(&head)?;
            }
            self.clear_current_rev_unlocked(&record.table, &local_id)?;
            committed.push(commit);
        }
        Ok(AuthoritativeApplyResult { committed, reroots })
    }

    /// Cold pulls contain no local conflicts, retained revisions, or prior ID choices. Treat the
    /// page as one logical remote commit and batch its physical rows, while the general per-record
    /// path above remains responsible for merges and re-roots.
    pub(super) fn remote_doc_page_seed_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<Option<AuthoritativeApplyResult>, StorageError> {
        if !self.remote_seed_is_eligible_unlocked(records)? {
            return Ok(None);
        }
        let prepared = self.remote_seed_records_prepare_unlocked(records)?;
        let mut by_table = BTreeMap::<String, Vec<usize>>::new();
        for (index, record) in prepared.iter().enumerate() {
            by_table
                .entry(record.doc.table.clone())
                .or_default()
                .push(index);
        }
        self.remote_seed_docs_write_unlocked(&prepared, &by_table)?;
        self.remote_seed_mappings_write_unlocked(&prepared)?;

        let changed_tables = by_table.keys().cloned().collect::<Vec<_>>();
        let commit = self.write_commit_unlocked(
            changed_tables,
            Vec::new(),
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default().omit_changes()
            },
        )?;

        self.remote_seed_projections_write_unlocked(&prepared)?;
        self.remote_seed_origins_write_unlocked(&prepared)?;
        Ok(Some(AuthoritativeApplyResult {
            committed: std::iter::repeat_n(commit, records.len()).collect(),
            reroots: Vec::new(),
        }))
    }

    pub(super) fn remote_seed_is_eligible_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<bool, StorageError> {
        if records.len() < REMOTE_SEED_MIN_BATCH
            || records
                .iter()
                .any(|record| record.row.is_none() || record.local_document_id.is_some())
        {
            return Ok(false);
        }
        let identity_key = self.identity_key.clone();
        let has_state = self
            .driver
            .run_row(
                sql::replication::remote_seed_has_state(),
                vec![
                    text_value(identity_key.clone()),
                    text_value(identity_key.clone()),
                    text_value(identity_key.clone()),
                ],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0)
            != 0;
        Ok(!has_state)
    }

    pub(super) fn remote_seed_records_prepare_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<Vec<RemoteSeedRecord>, StorageError> {
        let mut unique = FxHashSet::default();
        let mut prepared = Vec::with_capacity(records.len());
        for record in records {
            if !unique.insert((record.table.clone(), record.server_document_id.clone())) {
                return Err(StorageError::Unsatisfiable(
                    "remote projection page contains a duplicate row".to_owned(),
                ));
            }
            let table = self.runtime(&record.table)?;
            let local_id = remote_doc_id_encode(&record.table, &record.server_document_id);
            let row = record.row.as_deref().ok_or_else(|| {
                StorageError::Unsatisfiable("cold remote seed row is missing".to_owned())
            })?;
            let doc = remote_doc_encode(&table.def, &local_id, row, record.received_time)?;
            let mapping = IdMapping {
                created_time: record.received_time,
                local_id: local_id.clone(),
                mapping: IdMappingContent::Mapped {
                    convex_id: record.server_document_id.clone(),
                },
                table: record.table.clone(),
                updated_time: record.received_time,
            };
            let head = RowHead {
                current_rev_id: "main".to_owned(),
                server_base: Some(record.plain_hash.clone()),
                server_row: record.row.clone(),
                current_node_id: record.current_node_id.clone(),
                current_root_id: record.current_root_id.clone(),
                local_document_id: local_id,
                projection_hash: record.projection_hash.clone(),
                server_document_id: record.server_document_id.clone(),
                table: record.table.clone(),
                updated_time: record.received_time,
                logical_clock: projection_logical_clock(record, None),
            };
            prepared.push(RemoteSeedRecord { doc, mapping, head });
        }
        Ok(prepared)
    }

    pub(super) fn remote_seed_docs_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
        by_table: &BTreeMap<String, Vec<usize>>,
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.clone();
        for (table_name, indexes) in by_table {
            let table = self.runtime(table_name)?;
            let width = 4 + table.def.columns.len();
            let chunk_size = (REMOTE_SEED_PARAMETER_BUDGET / width).max(1);
            for chunk in indexes.chunks(chunk_size) {
                let mut params = Vec::with_capacity(chunk.len() * width);
                for &index in chunk {
                    let doc = &prepared[index].doc;
                    // The batched cold-pull seed is still an ordinary durable row write. An
                    // authoritative row carries a CRDT field's plain projection, never its causal
                    // state, so it must be stripped here exactly as `doc_write_unlocked` does;
                    // leaving it behind lets a read surface a value the field's Doc doc does not
                    // contain. `durable_doc_data` validates the row on the way through.
                    let data = durable_doc_data(&table.def, &doc.data, &[])?;
                    self.creation_time_note_unlocked(doc.creation_time);
                    params.extend([
                        text_value(doc.id.clone()),
                        text_value(identity_key.clone()),
                        Value::from_f64(doc.creation_time),
                        text_value(data),
                    ]);
                    if cols_are_in_table_order(doc, &table) {
                        for (_, value) in &doc.cols {
                            params.push(Value::Blob(value.encode_key()));
                        }
                    } else {
                        let mut columns = vec![ColValue::Undefined; table.def.columns.len()];
                        for (name, value) in &doc.cols {
                            if let Some(&position) = table.column_positions.get(name) {
                                columns[position] = value.clone();
                            }
                        }
                        params.extend(
                            columns
                                .into_iter()
                                .map(|value| Value::Blob(value.encode_key())),
                        );
                    }
                }
                self.driver
                    .execute(&sql::documents::write_docs(&table.def, chunk.len()), params)?;
            }
        }
        Ok(())
    }

    pub(super) fn remote_seed_mappings_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.clone();
        for chunk in prepared.chunks(REMOTE_SEED_PARAMETER_BUDGET / 7) {
            let mut params = Vec::with_capacity(chunk.len() * 7);
            for record in chunk {
                params.extend([
                    text_value(identity_key.clone()),
                    text_value(record.mapping.table.clone()),
                    text_value(record.mapping.local_id.clone()),
                    record
                        .mapping
                        .convex_id()
                        .map_or(Value::Null, |id| text_value(id.to_owned())),
                    text_value(record.mapping.mapping.as_str().to_owned()),
                    Value::from_i64(record.mapping.created_time),
                    Value::from_i64(record.mapping.updated_time),
                ]);
            }
            self.driver
                .execute(&sql::replication::write_id_mappings(chunk.len()), params)?;
        }
        Ok(())
    }

    pub(super) fn remote_seed_projections_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.clone();
        for chunk in prepared.chunks(REMOTE_SEED_PARAMETER_BUDGET / 12) {
            let mut params = Vec::with_capacity(chunk.len() * 12);
            for record in chunk {
                let head = &record.head;
                params.extend([
                    text_value(identity_key.clone()),
                    text_value(head.table.clone()),
                    text_value(head.local_document_id.clone()),
                    text_value(head.current_rev_id.clone()),
                    text_value(head.server_document_id.clone()),
                    text_value(head.projection_hash.clone()),
                    head.current_root_id.clone().map_or(Value::Null, text_value),
                    head.current_node_id.clone().map_or(Value::Null, text_value),
                    head.server_base.clone().map_or(Value::Null, text_value),
                    head.server_row.clone().map_or(Value::Null, text_value),
                    Value::from_i64(head.updated_time),
                    Value::from_f64(head.logical_clock),
                ]);
            }
            self.driver
                .execute(&sql::projections::write_projections(chunk.len()), params)?;
        }
        Ok(())
    }

    pub(super) fn remote_seed_origins_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
    ) -> Result<(), StorageError> {
        let mut origins = Vec::with_capacity(prepared.len() * 2);
        for record in prepared {
            origins.push((
                OriginKind::IdMapping,
                origin_key(&[
                    record.mapping.table.as_bytes(),
                    record.mapping.local_id.as_bytes(),
                ]),
                serde_json::json!({
                    "table": record.mapping.table,
                    "localId": record.mapping.local_id,
                    "state": record.mapping.mapping.as_str(),
                    "convexId": record.mapping.convex_id(),
                    "createdTime": record.mapping.created_time,
                    "updatedTime": record.mapping.updated_time,
                }),
            ));
            origins.push((
                OriginKind::RemoteProjection,
                origin_key(&[
                    record.head.table.as_bytes(),
                    record.head.local_document_id.as_bytes(),
                ]),
                serde_json::json!({
                    "table": record.head.table,
                    "localDocumentId": record.head.local_document_id,
                    "currentRevId": record.head.current_rev_id,
                    "serverDocumentId": record.head.server_document_id,
                    "projectionHash": record.head.projection_hash,
                    "currentRootId": record.head.current_root_id,
                    "currentNodeId": record.head.current_node_id,
                    "serverBase": record.head.server_base,
                    "serverRow": record.head.server_row,
                    "logicalClock": record.head.logical_clock,
                    "updatedTime": record.head.updated_time,
                }),
            ));
        }
        self.origin_json_batch_write_unlocked(&origins)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn membership_snapshot_write_unlocked(
        &self,
        subscription: &str,
        members: &[RemoteMember],
        retained: &FxHashSet<RemoteMember>,
        released: &FxHashSet<RemoteMember>,
        replacing_result_key: Option<&str>,
        now_ms: i64,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<usize, StorageError> {
        let mut previous = FxHashSet::default();
        self.driver.run_rows(
            sql::projections::read_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                previous.insert(RemoteMember {
                    table: text_at(row, 0)?,
                    server_document_id: text_at(row, 1)?,
                });
                Ok(())
            },
        )?;

        let current = members.iter().cloned().collect::<FxHashSet<_>>();
        if current.len() != members.len() {
            return Err(StorageError::Unsatisfiable(
                "remote pull membership contains a duplicate row".to_owned(),
            ));
        }
        let mut current = current.into_iter().collect::<Vec<_>>();
        current.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        for member in &current {
            self.def(&member.table)?;
        }
        if previous.len() == current.len()
            && previous.iter().all(|member| {
                current
                    .binary_search_by(|candidate| {
                        (&candidate.table, &candidate.server_document_id)
                            .cmp(&(&member.table, &member.server_document_id))
                    })
                    .is_ok()
            })
            && released.is_empty()
        {
            return Ok(0);
        }

        self.remote_subscription_state_cache_invalidate_unlocked(subscription);

        self.driver.execute(
            sql::projections::delete_subscription_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
        )?;
        for member in &previous {
            self.origin_delete_unlocked(
                OriginKind::RemoteMembership,
                &origin_key(&[
                    subscription.as_bytes(),
                    member.table.as_bytes(),
                    member.server_document_id.as_bytes(),
                ]),
            )?;
        }
        for chunk in current.chunks(256) {
            let mut params = Vec::with_capacity(chunk.len() * 4);
            for member in chunk {
                params.extend([
                    text_value(self.identity_key.clone()),
                    text_value(subscription.to_owned()),
                    text_value(member.table.clone()),
                    text_value(member.server_document_id.clone()),
                ]);
            }
            self.driver
                .execute(&sql::projections::write_memberships(chunk.len()), params)?;
        }
        self.origin_remote_memberships_write_unlocked(subscription, &current)?;

        let mut projection_deleted = 0;
        let current = current.into_iter().collect::<FxHashSet<_>>();
        let mut exited = previous
            .difference(&current)
            .cloned()
            .collect::<FxHashSet<_>>();
        exited.extend(released.iter().cloned());
        let result_edges = if exited.is_empty() {
            FxHashSet::default()
        } else {
            self.result_edges_read_unlocked(replacing_result_key)?
        };
        for exited in &exited {
            if retained.contains(exited)
                || self.membership_row_has_edge_unlocked(exited)?
                || result_edges.contains(exited)
            {
                continue;
            }
            if self.membership_projection_delete_unlocked(exited, now_ms, projection)? {
                projection_deleted += 1;
            }
        }
        Ok(projection_deleted)
    }

    pub(super) fn membership_row_has_edge_unlocked(
        &self,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::projections::membership_has_row(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(member.table.clone()),
                    text_value(member.server_document_id.clone()),
                ],
                |_| Ok(()),
            )?
            .is_some())
    }

    /// Content identity of every row a pull cursor authorizes. A cursor is carried only with this
    /// digest, and candidate materialization recomputes it after projections and membership edges
    /// have been restored. This makes "old cursor + empty projection" an invalid state rather than
    /// a possible partial migration outcome.
    pub(super) fn remote_subscription_state_hash_unlocked(
        &self,
        subscription: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let cache_key = (
            self.driver.generation(),
            self.identity_key.clone(),
            subscription.to_owned(),
        );
        if let Some(cached) = lock(&self.remote_state_cache).get(&cache_key).copied() {
            return Ok(cached.finish());
        }
        let mut members = Vec::new();
        self.driver.run_rows(
            sql::projections::read_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                members.push(RemoteMember {
                    table: text_at(row, 0)?,
                    server_document_id: text_at(row, 1)?,
                });
                Ok(())
            },
        )?;
        let digest = self.remote_members_projection_digest_unlocked(
            members,
            &format!("remote subscription {subscription}"),
        )?;
        lock(&self.remote_state_cache).insert(cache_key, digest);
        Ok(digest.finish())
    }

    pub(super) fn remote_subscription_state_cache_invalidate_unlocked(&self, subscription: &str) {
        let generation = self.driver.generation();
        let identity = self.identity_key.clone();
        lock(&self.remote_state_cache).remove(&(generation, identity, subscription.to_owned()));
    }

    pub(super) fn remote_subscription_state_cache_clear_unlocked(&self) {
        lock(&self.remote_state_cache).clear();
    }

    pub(super) fn remote_result_projection_hash_unlocked(
        &self,
        result: &ResultEntry,
    ) -> Result<Vec<u8>, StorageError> {
        let members = result_disclosed_rows_from_paths(&result.paths)?
            .into_iter()
            .collect::<Vec<_>>();
        Ok(self
            .remote_members_projection_digest_unlocked(
                members,
                &format!("retained result {}", result.key),
            )?
            .finish())
    }

    pub(super) fn remote_members_projection_digest_unlocked(
        &self,
        mut members: Vec<RemoteMember>,
        owner: &str,
    ) -> Result<SubscriptionStateDigest, StorageError> {
        members.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        let mut digest = SubscriptionStateDigest::default();
        let mut table_start = 0;
        while table_start < members.len() {
            let table = members[table_start].table.clone();
            let table_end = members[table_start..]
                .iter()
                .position(|member| member.table != table)
                .map_or(members.len(), |offset| table_start + offset);
            let table_members = &members[table_start..table_end];
            self.remote_table_projection_digest_write_unlocked(
                &table,
                table_members,
                owner,
                &mut digest,
            )?;
            table_start = table_end;
        }
        Ok(digest)
    }

    pub(super) fn remote_table_projection_digest_write_unlocked(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        let total = self
            .driver
            .run_row(
                sql::projections::count_table_projections(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                ],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0) as usize;
        if !members.is_empty() && members.len().saturating_mul(4) >= total {
            return self
                .remote_table_projection_full_digest_write_unlocked(table, members, owner, digest);
        }
        self.remote_table_projection_members_digest_write_unlocked(table, members, owner, digest)
    }

    pub(super) fn remote_table_projection_full_digest_write_unlocked(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        let requested = members
            .iter()
            .map(|member| member.server_document_id.as_str())
            .collect::<FxHashSet<_>>();
        let mut missing = members
            .iter()
            .map(|member| member.server_document_id.clone())
            .collect::<FxHashSet<_>>();
        let mut found = 0;
        self.driver.run_rows(
            sql::projections::read_table_projections(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
            ],
            |row| {
                let server_document_id = text_at(row, 1)?;
                if !requested.contains(server_document_id.as_str()) {
                    return Ok(());
                }
                missing.remove(&server_document_id);
                let projection = RowHead {
                    table: text_at(row, 0)?,
                    server_document_id,
                    local_document_id: text_at(row, 2)?,
                    current_rev_id: text_at(row, 3)?,
                    projection_hash: text_at(row, 4)?,
                    current_root_id: optional_text_at(row, 5)?,
                    current_node_id: optional_text_at(row, 6)?,
                    server_base: optional_text_at(row, 7)?,
                    server_row: optional_text_at(row, 8)?,
                    logical_clock: real_at(row, 9)?,
                    updated_time: int_at(row, 10)?,
                };
                digest.write(&remote_member_projection_hash(&projection));
                digest.count += 1;
                found += 1;
                Ok(())
            },
        )?;
        if let Some(server_document_id) = missing.into_iter().next() {
            return Err(StorageError::IncompatibleStore(format!(
                "{owner} references missing projection {table}:{server_document_id}"
            )));
        }
        if found != members.len() {
            return Err(StorageError::IncompatibleStore(format!(
                "{owner} references an ambiguous projection in table {table}"
            )));
        }
        Ok(())
    }

    pub(super) fn remote_table_projection_members_digest_write_unlocked(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        for chunk in members.chunks(896) {
            let mut params = Vec::with_capacity(chunk.len().saturating_add(2));
            params.push(text_value(self.identity_key.clone()));
            params.push(text_value(table.to_owned()));
            for member in chunk {
                params.push(text_value(member.server_document_id.clone()));
            }
            let mut missing = chunk
                .iter()
                .map(|member| member.server_document_id.clone())
                .collect::<FxHashSet<_>>();
            let mut found = 0;
            self.driver.run_rows(
                &sql::projections::read_result_projections(chunk.len()),
                params,
                |row| {
                    let table = text_at(row, 0)?;
                    let server_document_id = text_at(row, 1)?;
                    missing.remove(&server_document_id);
                    let local_document_id = text_at(row, 2)?;
                    let projection = RowHead {
                        table,
                        server_document_id,
                        local_document_id,
                        current_rev_id: text_at(row, 3)?,
                        projection_hash: text_at(row, 4)?,
                        current_root_id: optional_text_at(row, 5)?,
                        current_node_id: optional_text_at(row, 6)?,
                        server_base: optional_text_at(row, 7)?,
                        server_row: optional_text_at(row, 8)?,
                        logical_clock: real_at(row, 9)?,
                        updated_time: int_at(row, 10)?,
                    };
                    digest.write(&remote_member_projection_hash(&projection));
                    digest.count += 1;
                    found += 1;
                    Ok(())
                },
            )?;
            if let Some(server_document_id) = missing.into_iter().next() {
                return Err(StorageError::IncompatibleStore(format!(
                    "{owner} references missing projection {table}:{server_document_id}"
                )));
            }
            if found != chunk.len() {
                return Err(StorageError::IncompatibleStore(format!(
                    "{owner} references an ambiguous projection in table {table}"
                )));
            }
        }
        Ok(())
    }

    pub(super) fn remote_doc_id_read_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.driver.run_row(
            sql::projections::read_projection_by_server(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(server_document_id.to_owned()),
            ],
            |row| text_at(row, 0),
        )
    }

    pub(super) fn membership_projection_delete_unlocked(
        &self,
        member: &RemoteMember,
        now_ms: i64,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<bool, StorageError> {
        let Some(local_id) =
            self.remote_doc_id_read_unlocked(&member.table, &member.server_document_id)?
        else {
            return Ok(false);
        };
        if let Some(dirty) = self.read_pending_local_edit_unlocked(&member.table, &local_id)? {
            self.materialize_dirty_head_for_row_unlocked(&member.table, &local_id)?;
            if let Some(archived_rev_id) = self.archive_current_rev_unlocked(
                &member.table,
                &local_id,
                ArchiveServerIds {
                    base_root_id: dirty.base_root_id.clone(),
                    base_node_id: dirty.base_node_id.clone(),
                    ..ArchiveServerIds::default()
                },
                now_ms,
            )? {
                projection.reroots.push(crate::types::RetainedRevision {
                    table: member.table.clone(),
                    local_document_id: local_id.clone(),
                    archived_rev_id,
                    server_rev_id: None,
                });
            }
            self.clear_pending_row_unlocked(&member.table, &local_id)?;
        }
        let commit = self.commit_unlocked(
            &WriteBatch {
                deletes: vec![DeleteIn {
                    table: member.table.clone(),
                    id: local_id.clone(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        self.rev_delete_current_unlocked(&member.table, &local_id)?;
        self.origin_delete_unlocked(
            OriginKind::RemoteProjection,
            &origin_key(&[member.table.as_bytes(), local_id.as_bytes()]),
        )?;
        projection.committed.push(commit);
        Ok(true)
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn validate_remote_pull_unlocked(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<(), StorageError> {
        let mut members = FxHashSet::default();
        for member in &pull.members {
            self.replicated_def(&member.table)?;
            if !members.insert((member.table.clone(), member.server_document_id.clone())) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull membership contains a duplicate row".to_owned(),
                ));
            }
        }

        let mut projections = FxHashSet::default();
        for projection in &pull.projections {
            self.replicated_def(&projection.table)?;
            if projection.row.is_none() {
                return Err(StorageError::Unsatisfiable(
                    "complete remote pull pages cannot contain projection tombstones".to_owned(),
                ));
            }
            if !projections.insert((
                projection.table.clone(),
                projection.server_document_id.clone(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate authoritative projection".to_owned(),
                ));
            }
        }
        // A retained result discloses its rows by address rather than by membership, and the page
        // retains them exactly as it retains members. A projection for one of those rows is
        // therefore in scope: without it a result-channel-only page could never rematerialize the
        // very row its own skeleton splices back, and every read of that row would resolve against
        // server ids the local store does not hold.
        let disclosed = result_disclosed_rows(pull.result.as_deref())?
            .into_iter()
            .map(|member| (member.table, member.server_document_id))
            .chain(members.iter().cloned())
            .collect::<FxHashSet<_>>();
        if !projections.is_subset(&disclosed) {
            return Err(StorageError::Unsatisfiable(
                "remote pull projections must belong to complete membership".to_owned(),
            ));
        }

        let mut crdt_fields = FxHashSet::default();
        for change in &pull.crdt {
            if !members.contains(&(change.table.clone(), change.document_id.clone())) {
                return Err(StorageError::Unsatisfiable(format!(
                    "remote pull CRDT field {}:{} is outside complete membership",
                    change.table, change.document_id
                )));
            }
            if change.epoch < 0 {
                return Err(StorageError::Unsatisfiable(
                    "remote pull CRDT epoch must be nonnegative".to_owned(),
                ));
            }
            if let Some(checkpoint) = &change.checkpoint {
                if checkpoint.bytes.is_empty()
                    || !is_sha256_hex(&checkpoint.hash)
                    || checkpoint
                        .through_cursor
                        .as_deref()
                        .is_some_and(str::is_empty)
                    || hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
                {
                    return Err(StorageError::Unsatisfiable(
                        "remote checkpoint is invalid".to_owned(),
                    ));
                }
            }
            let mut previous = change
                .checkpoint
                .as_ref()
                .and_then(|checkpoint| checkpoint.through_cursor.as_deref());
            let mut effect_ids = FxHashSet::default();
            for effect in &change.effects {
                if effect.effect_id.is_empty()
                    || effect.cursor.is_empty()
                    || effect.payload.is_empty()
                    || !is_sha256_hex(&effect.hash)
                    || hex(&Sha256::digest(&effect.payload)) != effect.hash
                    || !effect_ids.insert(effect.effect_id.clone())
                    || previous.is_some_and(|cursor| effect.cursor.as_str() <= cursor)
                {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull contains an invalid causal effect page".to_owned(),
                    ));
                }
                previous = Some(effect.cursor.as_str());
            }
            if change.accepted_cursor.as_deref().is_some_and(|cursor| {
                cursor.is_empty() || previous.is_some_and(|last| last > cursor)
            }) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull accepted cursor does not cover its causal page".to_owned(),
                ));
            }
            if !crdt_fields.insert((
                change.table.clone(),
                change.document_id.clone(),
                change.field.clone(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate CRDT field".to_owned(),
                ));
            }
        }
        let mut blob_keys = FxHashSet::default();
        for blob in &pull.blobs {
            if blob.key.is_empty() || !blob_keys.insert(blob.key.clone()) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains an invalid or duplicate blob".to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_remote_push_settlement(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<(), StorageError> {
        if settlement.mutation_id.is_empty() || settlement.expected_commit_seq < 0 {
            return Err(StorageError::Unsatisfiable(
                "remote push settlement requires a mutation ID and commit sequence".to_owned(),
            ));
        }
        match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                crdt,
            } => self.validate_remote_push_applied(ids, schedules, projections, crdt)?,
            RemoteSettlementOutcome::Rejected {
                schedules,
                targets,
                projections,
                ..
            } => self.validate_remote_push_rejected(schedules, targets, projections)?,
        }
        Ok(())
    }

    pub(super) fn validate_remote_push_applied(
        &self,
        ids: &[crate::types::RemoteIdMapping],
        schedules: &[crate::types::RemoteScheduleMapping],
        projections: &[AuthoritativeRow],
        crdt: &[crate::types::CrdtRemoteWrite],
    ) -> Result<(), StorageError> {
        let mut local_ids = FxHashSet::default();
        let mut server_ids = FxHashSet::default();
        for mapping in ids {
            self.replicated_def(&mapping.table)?;
            if mapping.local_document_id.is_empty()
                || mapping.server_document_id.is_empty()
                || !local_ids.insert((mapping.table.clone(), mapping.local_document_id.clone()))
                || !server_ids.insert((mapping.table.clone(), mapping.server_document_id.clone()))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate ID mapping".to_owned(),
                ));
            }
        }
        Self::validate_remote_schedule_mappings(schedules)?;
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        let mut effect_ids: FxHashSet<(&str, &str, &str, &str)> = FxHashSet::default();
        let mut field_cursors: FxHashMap<(&str, &str, &str), &str> = FxHashMap::default();
        for write in crdt {
            self.replicated_def(&write.table)?;
            if write.id.is_empty()
                || write.field.is_empty()
                || write.effect_id.is_empty()
                || write.cursor.is_empty()
                || write.payload.is_empty()
                || !is_sha256_hex(&write.hash)
                || hex(&Sha256::digest(&write.payload)) != write.hash
                || !effect_ids.insert((
                    write.table.as_str(),
                    write.id.as_str(),
                    write.field.as_str(),
                    write.effect_id.as_str(),
                ))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate CRDT effect"
                        .to_owned(),
                ));
            }
            // One mutation may batch several effects into one field; the server appends them in
            // request order, so their cursors must strictly increase within that field.
            if field_cursors
                .insert(
                    (
                        write.table.as_str(),
                        write.id.as_str(),
                        write.field.as_str(),
                    ),
                    write.cursor.as_str(),
                )
                .is_some_and(|previous| write.cursor.as_str() <= previous)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement batches CRDT effects out of append order".to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_remote_schedule_mappings(
        schedules: &[crate::types::RemoteScheduleMapping],
    ) -> Result<(), StorageError> {
        let mut local_ids = FxHashSet::default();
        let mut server_ids = FxHashSet::default();
        for mapping in schedules {
            if mapping.local_id.is_empty()
                || mapping.server_id.is_empty()
                || !local_ids.insert(mapping.local_id.clone())
                || !server_ids.insert(mapping.server_id.clone())
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate schedule mapping"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_remote_push_rejected(
        &self,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
    ) -> Result<(), StorageError> {
        let mut schedule_ids = FxHashSet::default();
        for job_id in schedules {
            if job_id.is_empty() || !schedule_ids.insert(job_id.clone()) {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate schedule".to_owned(),
                ));
            }
        }
        let mut row_ids = FxHashSet::default();
        let mut server_rev_ids = FxHashSet::default();
        for target in targets {
            self.replicated_def(&target.table)?;
            if target.local_document_id.is_empty()
                || !row_ids.insert((target.table.clone(), target.local_document_id.clone()))
                || target.server_rev_id.as_ref().is_some_and(|rev_id| {
                    rev_id.is_empty() || !server_rev_ids.insert(rev_id.clone())
                })
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate row or rev".to_owned(),
                ));
            }
        }
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        Ok(())
    }

    pub(super) fn observe_authoritative_clocks(&self, records: &[AuthoritativeRow]) {
        let mut clock = lock(&self.clock);
        for value in records
            .iter()
            .filter_map(|record| record.logical_clock)
            .filter(|value| value.is_finite())
        {
            clock.observe(value);
        }
    }

    pub fn remote_page_write(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<RemotePageWriteResult, StorageError> {
        if pull.subscription.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "remote pull subscription must not be empty".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        self.validate_remote_pull_unlocked(pull)?;
        self.transaction_begin_unlocked()?;
        let applied = self.remote_page_write_unlocked(pull);
        match applied {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    lock(&self.hydrated_field_cache).clear();
                    self.observe_commit_results(&result.projection.committed);
                    self.observe_authoritative_clocks(&pull.projections);
                    #[cfg(debug_assertions)]
                    self.debug_assert_rev_invariants();
                    Ok(result)
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub(super) fn remote_page_write_unlocked(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.materialize_dirty_heads_in_tx_unlocked()?;
        let mut projection = self.remote_doc_page_write_unlocked(&pull.projections)?;

        let owning = pull
            .result
            .as_deref()
            .map(|entry| {
                Ok::<_, StorageError>(ResultEntry {
                    paths: result_paths_encode(&entry.paths, &pull.members)?,
                    ..entry.clone()
                })
            })
            .transpose()?;
        let retained = result_disclosed_rows(owning.as_ref())?;
        let (released, replacing_result_key) = match owning.as_ref() {
            Some(entry) => {
                let previous = self
                    .result_read_unlocked(&entry.key)?
                    .as_ref()
                    .map(|entry| result_disclosed_rows(Some(entry)))
                    .transpose()?
                    .unwrap_or_default();
                (
                    previous
                        .difference(&retained)
                        .cloned()
                        .collect::<FxHashSet<_>>(),
                    Some(entry.key.as_str()),
                )
            }
            None => (FxHashSet::default(), None),
        };
        let projection_deleted = self.membership_snapshot_write_unlocked(
            &pull.subscription,
            &pull.members,
            &retained,
            &released,
            replacing_result_key,
            pull.received_time,
            &mut projection,
        )?;
        self.remote_page_disclosure_verify_unlocked(pull)?;
        let crdt = self.remote_pull_crdt_unlocked(&pull.crdt, pull.received_time)?;

        for blob in &pull.blobs {
            self.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(blob.key.clone()),
                    Value::Blob(blob.bytes.clone()),
                ],
            )?;
        }

        let result_changed = match &owning {
            Some(entry) if self.result_write_unlocked(entry)? => Some(entry.key.clone()),
            _ => None,
        };

        self.driver.execute(
            sql::replication::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(remote_cursor_key_encode(&pull.subscription)),
                Value::from_i64(0),
                pull.cursor.clone().map_or(Value::Null, text_value),
                Value::from_i64(pull.received_time),
            ],
        )?;
        self.origin_remote_cursor_write_unlocked(
            &pull.subscription,
            pull.cursor.as_deref(),
            pull.result.as_deref().map(|entry| entry.key.as_str()),
            pull.received_time,
        )?;
        Ok(RemotePageWriteResult {
            projection,
            projection_deleted,
            crdt,
            result_changed,
        })
    }

    /// The page-commit invariant: every row this page disclosed resolves locally once the page
    /// commits. A row resolves when its server id maps to a local id and that local id carries a
    /// projection, or when the client itself holds an unpushed local edit for it.
    ///
    /// The disclosed set is the page's membership plus the rows it wrote projections for — which,
    /// through [`Self::validate_remote_pull_unlocked`], is exactly the result-addressed rows this
    /// page also carried. A result received before its first cursor stays cache-only and claims no
    /// projection dependency, so a retained address the page carried nothing for is not disclosure.
    ///
    /// This runs inside the page transaction, so a violation rolls the page back and is
    /// attributable to the write that created it rather than surfacing layers later as a document
    /// missing under a server id. It is bounded by the page's own row count.
    pub(super) fn remote_page_disclosure_verify_unlocked(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<(), StorageError> {
        let disclosed = pull
            .members
            .iter()
            .map(|member| (&member.table, &member.server_document_id))
            .chain(
                pull.projections
                    .iter()
                    .map(|record| (&record.table, &record.server_document_id)),
            );
        for (table, server_document_id) in disclosed {
            let desync = || StorageError::Desync {
                table: table.clone(),
                row_id: server_document_id.clone(),
            };
            let Some(local_id) = self.local_id_for_server_unlocked(table, server_document_id)?
            else {
                return Err(desync());
            };
            if self.remote_doc_read_unlocked(table, &local_id)?.is_none() {
                return Err(desync());
            }
            // A row the client itself deleted and has not pushed yet is resolved: reads answer from
            // its retained base until the push settles.
            if self.doc_read_unlocked(table, &local_id)?.is_none()
                && self
                    .read_pending_local_edit_unlocked(table, &local_id)?
                    .is_none()
            {
                return Err(desync());
            }
        }
        Ok(())
    }

    pub fn remote_subscription_delete(
        &self,
        subscription: &str,
        now_ms: i64,
    ) -> Result<RemotePageWriteResult, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let removed: Result<RemotePageWriteResult, StorageError> = (|| {
            self.materialize_dirty_heads_in_tx_unlocked()?;
            let mut projection = AuthoritativeApplyResult {
                committed: Vec::new(),
                reroots: Vec::new(),
            };
            let projection_deleted = self.membership_snapshot_write_unlocked(
                subscription,
                &[],
                &FxHashSet::default(),
                &FxHashSet::default(),
                None,
                now_ms,
                &mut projection,
            )?;
            self.driver.execute(
                sql::replication::delete_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(remote_cursor_key_encode(subscription)),
                ],
            )?;
            self.origin_delete_unlocked(OriginKind::RemoteCursor, subscription.as_bytes())?;
            Ok(RemotePageWriteResult {
                projection,
                projection_deleted,
                crdt: Vec::new(),
                result_changed: None,
            })
        })();
        match removed {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    self.observe_commit_results(&result.projection.committed);
                    Ok(result)
                }
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    pub(super) fn remote_settle_applied_unlocked(
        &self,
        projections: &[AuthoritativeRow],
        expected_commit_seq: i64,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut applicable = Vec::with_capacity(projections.len());
        for projection in projections {
            self.def(&projection.table)?;
            let local_id = self
                .projection_map_remote_id_unlocked(
                    &projection.table,
                    &projection.server_document_id,
                    projection.local_document_id.as_deref(),
                    projection.received_time,
                )?
                .local_id;
            if self
                .read_dirty_head_unlocked(&projection.table, &local_id)?
                .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
            {
                self.remote_doc_base_write_unlocked(projection, &local_id)?;
                continue;
            }
            if self
                .read_pending_local_edit_unlocked(&projection.table, &local_id)?
                .is_some()
            {
                self.clear_pending_row_unlocked(&projection.table, &local_id)?;
            }
            applicable.push(projection.clone());
        }
        self.remote_doc_page_write_unlocked(&applicable)
    }

    pub(super) fn remote_doc_base_write_unlocked(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let existing = self.remote_doc_read_unlocked(&record.table, local_id)?;
        let logical_clock = projection_logical_clock(record, existing.as_ref());
        let head = RowHead {
            table: record.table.clone(),
            local_document_id: local_id.to_owned(),
            current_rev_id: existing
                .as_ref()
                .map_or_else(|| "main".to_owned(), |state| state.current_rev_id.clone()),
            server_document_id: record.server_document_id.clone(),
            projection_hash: existing.as_ref().map_or_else(
                || record.projection_hash.clone(),
                |state| state.projection_hash.clone(),
            ),
            current_root_id: record.current_root_id.clone(),
            current_node_id: record.current_node_id.clone(),
            server_base: Some(record.plain_hash.clone()),
            server_row: record.row.clone(),
            logical_clock,
            updated_time: record.received_time,
        };
        self.remote_doc_write_unlocked(&head)?;
        self.origin_remote_projection_write_unlocked(&head)
    }

    pub(super) fn remote_pull_crdt_unlocked(
        &self,
        changes: &[crate::types::RemoteCrdtChange],
        now_ms: i64,
    ) -> Result<Vec<RowChange>, StorageError> {
        let mut out = Vec::new();
        for change in changes {
            if let Some(row) = self.remote_pull_crdt_change_unlocked(change, now_ms)? {
                out.push(row);
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn remote_pull_crdt_change_unlocked(
        &self,
        change: &crate::types::RemoteCrdtChange,
        now_ms: i64,
    ) -> Result<Option<RowChange>, StorageError> {
        let definition = self.def(&change.table)?;
        // A page's CRDT disclosure is computed from the deployment's schema, and the pull scope is
        // bounded by table rather than by field, so a device whose bundle dropped a field — or has
        // not yet added one the deployment gained — is handed state it has nowhere to put. That
        // state stays dormant per the rule, exactly as the candidate copy leaves
        // it and as the hosted query already answers `stale` for it. Skipping the change keeps the
        // page: refusing it would roll back every other row's projection, membership, and cursor,
        // and `record_pull_failure` would then hold the subscription until the manifest moved.
        let Some(field) = definition
            .crdt_fields
            .iter()
            .find(|field| field.field == change.field)
        else {
            return Ok(None);
        };
        if field.kind != change.kind {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull changed CRDT kind for {}.{}",
                change.table, change.field
            )));
        }
        let local_id = self
            .projection_map_remote_id_unlocked(&change.table, &change.document_id, None, now_ms)?
            .local_id;
        let _projection = self
            .remote_doc_read_unlocked(&change.table, &local_id)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "remote pull CRDT field {}.{} has no authoritative projection",
                    change.table, change.document_id
                ))
            })?;
        let local_row = self.doc_read_unlocked(&change.table, &local_id)?;
        let pending_delete = local_row.is_none()
            && self
                .read_dirty_head_unlocked(&change.table, &local_id)?
                .is_some_and(|head| head.change.op == RowChangeOp::Delete);
        if local_row.is_none() && !pending_delete {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull CRDT field {}.{} has no authoritative projection",
                change.table, change.document_id
            )));
        }
        let existing = self.crdt_manifest_read_unlocked(&change.table, &local_id, &change.field)?;
        if let Some(existing) = &existing {
            if existing.kind != change.kind {
                return Err(StorageError::Unsatisfiable(
                    "remote pull changed CRDT manifest kind".to_owned(),
                ));
            }
            if existing.epoch > change.epoch {
                return Ok(None);
            }
            if existing.epoch < change.epoch
                && self.crdt_repository_has_pending_unlocked(existing)?
            {
                return Err(StorageError::Unsatisfiable(
                    "remote pull cannot replace an epoch with pending local effects".to_owned(),
                ));
            }
        }
        let is_new_manifest = existing.is_none();
        let previous_epoch = existing.as_ref().map_or(change.epoch, |value| value.epoch);
        let mut materialized = existing
            .as_ref()
            .filter(|value| value.epoch == change.epoch)
            .map(|value| {
                self.crdt_repository_hydrate_unlocked(value)
                    .map(|(field, _)| field)
            })
            .transpose()?
            .unwrap_or_default();
        let mut accepted = existing
            .as_ref()
            .filter(|value| value.epoch == change.epoch)
            .map(|value| {
                self.crdt_repository_hydrate_accepted_unlocked(value)
                    .map(|(field, _)| field)
            })
            .transpose()?
            .unwrap_or_default();
        let mut manifest = existing.clone().unwrap_or(crate::types::CrdtFieldManifest {
            table: change.table.clone(),
            row_id: local_id.clone(),
            field: change.field.clone(),
            kind: change.kind,
            epoch: change.epoch,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
        });
        let replaces_epoch = manifest.epoch != change.epoch;
        if replaces_epoch {
            manifest.epoch = change.epoch;
            manifest.frontier.clear();
            manifest.accepted_frontier.clear();
            manifest.accepted_cursor = None;
            manifest.checkpoint = None;
        }
        let mut checkpoint_wrote_manifest = false;
        if let Some(checkpoint) = &change.checkpoint {
            let checkpoint = crate::types::CrdtCheckpoint {
                table: change.table.clone(),
                row_id: local_id.clone(),
                field: change.field.clone(),
                kind: change.kind,
                epoch: change.epoch,
                hash: checkpoint.hash.clone(),
                through_cursor: checkpoint.through_cursor.clone(),
                bytes: checkpoint.bytes.clone(),
                created_time: now_ms,
            };
            self.crdt_checkpoint_write_unlocked(&checkpoint)?;
            let reference = crate::types::CrdtCheckpointRef {
                hash: checkpoint.hash.clone(),
                through_cursor: checkpoint.through_cursor.clone(),
            };
            if manifest.checkpoint.as_ref() != Some(&reference) {
                let before = materialized.fork();
                materialized.admit_checkpoint(&checkpoint.bytes)?;
                accepted.admit_checkpoint(&checkpoint.bytes)?;
                manifest.checkpoint = Some(reference);
                if !is_new_manifest {
                    manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
                    })?;
                }
                manifest.frontier = materialized.frontier();
                manifest.accepted_frontier = accepted.frontier();
                self.crdt_manifest_write_unlocked(&manifest)?;
                let origin = if is_new_manifest {
                    merge::change::ChangeOrigin::Baseline(merge::change::BaselineOrigin {
                        tag: merge::change::BaselineTag::Baseline,
                    })
                } else {
                    merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                        tag: merge::change::RestoreTag::Restore,
                        previous_epoch: previous_epoch.to_string(),
                        epoch: change.epoch.to_string(),
                    })
                };
                let journal = crate::crdt::CrdtChangeVersion::derive(
                    &before,
                    &materialized,
                    change.kind,
                    change.epoch,
                    manifest.version,
                    origin,
                )?;
                if !journal.items.is_empty() {
                    self.crdt_change_version_write_unlocked(
                        &change.table,
                        &local_id,
                        &change.field,
                        change.kind,
                        &journal,
                    )?;
                }
                checkpoint_wrote_manifest = true;
            }
        }
        let mut previous_cursor = manifest
            .checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.through_cursor.as_deref());
        if !checkpoint_wrote_manifest
            && !change.effects.is_empty()
            && (is_new_manifest || replaces_epoch)
        {
            if replaces_epoch && !is_new_manifest {
                manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
                })?;
            }
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
        let mut admit_effect = Vec::with_capacity(change.effects.len());
        for effect in &change.effects {
            if effect.cursor.is_empty()
                || previous_cursor.is_some_and(|previous| effect.cursor.as_str() <= previous)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT effects are not strictly ordered by append cursor".to_owned(),
                ));
            }
            let already_applied = self
                .crdt_effect_read_unlocked(
                    &change.table,
                    &local_id,
                    &change.field,
                    &effect.effect_id,
                )?
                .is_some_and(|value| value.status == crate::types::CrdtEffectStatus::Applied);
            self.crdt_remote_effect_write_unlocked(
                &change.table,
                &local_id,
                &change.field,
                change.kind,
                change.epoch,
                effect,
                now_ms,
            )?;
            admit_effect.push(!already_applied);
            previous_cursor = Some(effect.cursor.as_str());
        }
        let prior_accepted_cursor = manifest.accepted_cursor.clone();
        if let Some(cursor) = &change.accepted_cursor {
            if cursor.is_empty()
                || previous_cursor.is_some_and(|previous| previous > cursor.as_str())
            {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT accepted cursor does not cover its checkpoint and effects"
                        .to_owned(),
                ));
            }
            if manifest
                .accepted_cursor
                .as_deref()
                .is_some_and(|previous| previous > cursor.as_str())
            {
                return Ok(None);
            }
            manifest.accepted_cursor = Some(cursor.clone());
        }
        let accepted_cursor_changed = manifest.accepted_cursor != prior_accepted_cursor;
        let mut wrote_import_group = false;
        for (effect, admit) in change.effects.iter().zip(admit_effect) {
            if !admit {
                continue;
            }
            wrote_import_group |= self.crdt_import_update_changes_unlocked(
                CrdtChangeField {
                    table: &change.table,
                    row_id: &local_id,
                    field: &change.field,
                    kind: change.kind,
                    epoch: change.epoch,
                },
                &mut manifest,
                &mut materialized,
                &mut accepted,
                &effect.payload,
            )?;
        }
        if !wrote_import_group
            && ((!checkpoint_wrote_manifest && (is_new_manifest || replaces_epoch))
                || accepted_cursor_changed)
        {
            if !is_new_manifest || checkpoint_wrote_manifest {
                manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
                })?;
            }
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = materialized.frontier();
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
        if is_new_manifest
            && change.checkpoint.is_none()
            && change.effects.is_empty()
            && change.accepted_cursor.is_none()
        {
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
        if is_new_manifest || replaces_epoch {
            let scope = if is_new_manifest {
                self.crdt_lineage_ensure_unlocked(&change.table, &local_id, &change.field)?
            } else {
                self.crdt_lineage_transition_unlocked(
                    &change.table,
                    &local_id,
                    &change.field,
                    previous_epoch,
                    manifest.epoch,
                )?
            };
            if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT lineage epoch does not match its manifest".to_owned(),
                ));
            }
        }
        let (hydrated, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        lock(&self.hydrated_field_cache).insert(
            crdt_hydrated_field_key(&manifest),
            hydrated,
            bytes,
        );
        if pending_delete {
            return Ok(None);
        }
        let Some(row) = self.doc_read_unlocked(&change.table, &local_id)? else {
            return Ok(None);
        };
        Ok(Some(RowChange {
            op: RowChangeOp::Write,
            table: change.table.clone(),
            id: local_id,
            row: Some(row),
        }))
    }

    pub(super) fn remote_doc_write_unlocked(&self, state: &RowHead) -> Result<(), StorageError> {
        let previous = self.remote_doc_read_unlocked(&state.table, &state.local_document_id)?;
        let mut subscriptions = Vec::new();
        self.driver.run_rows(
            sql::projections::read_membership_subscriptions_for_row(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(state.table.clone()),
                text_value(state.server_document_id.clone()),
            ],
            |row| {
                subscriptions.push(text_at(row, 0)?);
                Ok(())
            },
        )?;
        self.driver.execute(
            sql::projections::write_projection(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(state.table.clone()),
                text_value(state.local_document_id.clone()),
                text_value(state.current_rev_id.clone()),
                text_value(state.server_document_id.clone()),
                text_value(state.projection_hash.clone()),
                state
                    .current_root_id
                    .clone()
                    .map_or(Value::Null, text_value),
                state
                    .current_node_id
                    .clone()
                    .map_or(Value::Null, text_value),
                state.server_base.clone().map_or(Value::Null, text_value),
                state.server_row.clone().map_or(Value::Null, text_value),
                Value::from_i64(state.updated_time),
                Value::from_f64(state.logical_clock),
            ],
        )?;
        if previous.is_none() && !subscriptions.is_empty()
            || previous
                .as_ref()
                .is_some_and(|head| head.server_document_id != state.server_document_id)
        {
            self.remote_subscription_state_cache_clear_unlocked();
        } else if !subscriptions.is_empty() {
            let generation = self.driver.generation();
            let identity = self.identity_key.clone();
            let previous_hash = previous.as_ref().map(remote_member_projection_hash);
            let next_hash = remote_member_projection_hash(state);
            let mut cache = lock(&self.remote_state_cache);
            for subscription in subscriptions {
                if let Some(digest) = cache.get_mut(&(generation, identity.clone(), subscription)) {
                    if let Some(previous_hash) = previous_hash.as_ref() {
                        digest.write(previous_hash);
                    }
                    digest.write(&next_hash);
                }
            }
        }
        Ok(())
    }

    pub(super) fn remote_doc_read_unlocked(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.driver.run_row(
            sql::projections::read_projection(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(local_document_id.to_owned()),
            ],
            |row| {
                Ok(RowHead {
                    local_document_id: local_document_id.to_owned(),
                    current_rev_id: text_at(row, 0)?,
                    projection_hash: text_at(row, 2)?,
                    server_document_id: text_at(row, 1)?,
                    current_root_id: optional_text_at(row, 3)?,
                    current_node_id: optional_text_at(row, 4)?,
                    server_base: optional_text_at(row, 5)?,
                    table: table.to_owned(),
                    server_row: optional_text_at(row, 6)?,
                    updated_time: int_at(row, 7)?,
                    logical_clock: real_at(row, 8)?,
                })
            },
        )
    }

    pub(super) fn remote_projection_read_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.driver.run_row(
            sql::projections::read_projection_head_by_server(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(server_document_id.to_owned()),
            ],
            |row| {
                Ok(RowHead {
                    table: table.to_owned(),
                    server_document_id: server_document_id.to_owned(),
                    local_document_id: text_at(row, 0)?,
                    current_rev_id: text_at(row, 1)?,
                    projection_hash: text_at(row, 2)?,
                    current_root_id: optional_text_at(row, 3)?,
                    current_node_id: optional_text_at(row, 4)?,
                    server_base: optional_text_at(row, 5)?,
                    server_row: optional_text_at(row, 6)?,
                    updated_time: int_at(row, 7)?,
                    logical_clock: real_at(row, 8)?,
                })
            },
        )
    }

    pub(super) fn local_id_for_server_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::replication::read_id_mapping_by_convex_id(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(server_document_id.to_owned()),
                    text_value(
                        IdMappingContent::Deleted { convex_id: None }
                            .as_str()
                            .to_owned(),
                    ),
                ],
                |row| {
                    let mapping = row_to_id_mapping(row)?;
                    if is_local_document_id_for_table(table, &mapping.local_id)
                        && mapping.local_id != server_document_id
                    {
                        Ok(Some(mapping.local_id))
                    } else {
                        Ok(None)
                    }
                },
            )?
            .flatten())
    }

    pub(super) fn projection_map_remote_id_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
        proposed_local_document_id: Option<&str>,
        now_ms: i64,
    ) -> Result<ProjectionRemoteIdMapping, StorageError> {
        validate_ident(table)?;
        let (mapped_local_id, mapped_is_deleted) =
            match self.local_id_for_server_unlocked(table, server_document_id)? {
                Some(local_id) => (Some(local_id), false),
                None => (
                    self.deleted_local_id_for_server_unlocked(table, server_document_id)?,
                    true,
                ),
            };
        let proposed_local_id = proposed_local_document_id
            .filter(|id| is_local_document_id_for_table(table, id))
            .filter(|id| *id != server_document_id);
        let generated_local_id = remote_doc_id_encode(table, server_document_id);
        let local_id = match (mapped_local_id.as_deref(), proposed_local_id) {
            (Some(mapped), Some(proposed)) if mapped == generated_local_id => proposed.to_owned(),
            (Some(mapped), _) => mapped.to_owned(),
            (None, Some(proposed)) => proposed.to_owned(),
            (None, None) => generated_local_id,
        };
        let mut stale_document_ids = FxHashSet::default();
        if server_document_id != local_id {
            stale_document_ids.insert(server_document_id.to_owned());
        }
        for candidate in [mapped_local_id.as_deref(), proposed_local_document_id]
            .into_iter()
            .flatten()
        {
            if candidate != local_id {
                stale_document_ids.insert(candidate.to_owned());
            }
        }
        for stale_document_id in &stale_document_ids {
            self.crdt_lineage_rekey_unlocked(table, stale_document_id, &local_id)?;
            self.rekey_local_fields_unlocked(table, stale_document_id, &local_id)?;
            self.driver.execute(
                sql::replication::delete_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(stale_document_id.clone()),
                ],
            )?;
        }
        let mapping = match mapped_local_id.as_deref() {
            Some(mapped) if mapped == local_id && mapped_is_deleted => IdMappingContent::Deleted {
                convex_id: Some(server_document_id.to_owned()),
            },
            _ => IdMappingContent::Mapped {
                convex_id: server_document_id.to_owned(),
            },
        };
        self.id_write_unlocked(&IdMapping {
            created_time: now_ms,
            local_id: local_id.clone(),
            mapping,
            table: table.to_owned(),
            updated_time: now_ms,
        })?;
        Ok(ProjectionRemoteIdMapping {
            local_id,
            stale_document_ids,
        })
    }

    pub(super) fn rekey_local_fields_unlocked(
        &self,
        table: &str,
        from_id: &str,
        to_id: &str,
    ) -> Result<(), StorageError> {
        if from_id == to_id {
            return Ok(());
        }
        self.driver.execute(
            sql::crdt_state::rekey_local_fields(),
            vec![
                text_value(to_id.to_owned()),
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(from_id.to_owned()),
            ],
        )?;
        self.driver.execute(
            sql::crdt_state::delete_local_fields_row(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(from_id.to_owned()),
            ],
        )
    }

    pub(super) fn deleted_local_id_for_server_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let mut local_id = None;
        self.driver.run_rows(
            sql::replication::read_deleted_id_mappings_by_convex_id(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(server_document_id.to_owned()),
            ],
            |row| {
                let mapping = row_to_id_mapping(row)?;
                if is_local_document_id_for_table(table, &mapping.local_id)
                    && mapping.local_id != server_document_id
                    && local_id.is_none()
                {
                    local_id = Some(mapping.local_id);
                }
                Ok(())
            },
        )?;
        Ok(local_id)
    }
}
