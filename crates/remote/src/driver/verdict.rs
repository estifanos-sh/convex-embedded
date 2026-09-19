//! Adopting a hosted push verdict: validation of the settlement against the queued envelope, and the local write it becomes.

use std::collections::{BTreeMap, BTreeSet};

use convex::base_client::FunctionResult;
use storage::{AuthoritativeRow, PushEnvelope, PushOutcome};

use super::{dispatch::mutation_push_response, RemoteDriver};
use crate::codec;
use crate::{
    store::{RemoteClock, RemoteStore},
    transport::RemoteTransport,
    upload::RemoteUploader,
    RemoteError, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteResult, RemoteTick,
};
use storage::PushResponse;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum AuthoritativeLocalAddress {
    Matched(String),
    SoleDurable(String),
    AdoptHosted,
}

impl<T, S, C, U> RemoteDriver<T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    /// Adopt the server re-run verdict (§2/§11 D2): bind each inserted local id to its hosted id,
    /// count conflicts, and drain the settled envelope from the durable queue by `op_id`. LWW is
    /// demoted to pull-adoption order (e1 §8) — the server verdict is authoritative here, and the
    /// pull response delivers the authoritative rows the client converges on.
    pub(super) fn complete_remote_push(
        &mut self,
        envelope: &PushEnvelope,
        result: &FunctionResult,
        result_tick: RemoteTick,
        hosted_ms: u64,
        committed_at: Option<f64>,
    ) -> RemoteResult<(RemoteTick, PushOutcome)> {
        let response = mutation_push_response(envelope, result)?;
        let queued = self.queued_front(envelope, "settlement")?;
        if response.mutation_id != envelope.mutation_id {
            return Err(RemoteError::Protocol(
                "remote push settlement mutation ID does not match its queued envelope".to_owned(),
            ));
        }
        let ids = validate_insert_settlement(&queued, &response)?;
        let schedules = validate_schedule_settlement(&queued, &response)?
            .into_iter()
            .map(|(local_id, server_id)| storage::RemoteScheduleMapping {
                local_id,
                server_id,
            })
            .collect();
        validate_upload_settlement(&queued, &response)?;
        let revisions = self.validate_revision_settlement(&queued, &response)?;
        let Some(settled_outcome) = RemoteMutationOutcome::settled(response.verdict) else {
            return self.rebase_remote_push(envelope, result_tick, hosted_ms);
        };
        self.replay_rebase_retried = None;
        let response_outcome = response.outcome();
        let cause = response.reason.as_deref().map(|reason| {
            let code = match response.verdict {
                storage::PushVerdict::Rejected(code) => Some(code.as_str()),
                _ => None,
            };
            RemoteMutationCause::new(code, reason)
        });
        let mut tick = RemoteTick {
            push_error: cause.as_ref().map(RemoteMutationCause::describe),
            ..RemoteTick::default()
        };
        let now = self.clock.now_ms()?;
        let projections =
            self.authoritative_projections(&queued, envelope, &response, now, committed_at)?;
        let outcome = match response_outcome {
            PushOutcome::Applied => storage::RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                merge: applied_merge_writes(&queued, envelope, &response)?,
            },
            PushOutcome::Conflict | PushOutcome::Rejected => {
                if !response.merge.is_empty() {
                    return Err(RemoteError::Protocol(
                        "non-applied settlement carried merge acknowledgements".to_owned(),
                    ));
                }
                rejected_outcome(&queued, &revisions, response_outcome, projections)
            }
            PushOutcome::Rebase => unreachable!("a rebase verdict never settles"),
        };
        let settled = self
            .store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: envelope.mutation_id.clone(),
                expected_commit_seq: envelope.commit_seq,
                now_ms: now,
                outcome,
            })?;
        match response_outcome {
            PushOutcome::Applied => {
                tick.push_accepted += 1;
                tick.pushed += 1;
            }
            PushOutcome::Conflict => tick.push_conflicts += 1,
            PushOutcome::Rejected => tick.push_failed += 1,
            PushOutcome::Rebase => unreachable!("a rebase verdict never settles"),
        }
        let retained = absorb_settlement(&mut tick, settled);
        tick.settlements.push(RemoteMutationSettlement::new(
            &envelope.mutation_id,
            &envelope.function,
            settled_outcome,
            cause,
            hosted_ms,
            retained,
        ));
        tick.merge(result_tick);
        Ok((tick, response_outcome))
    }

    /// A rebase verdict retains the envelope at the queue front for one catch-up; a second rebase
    /// of the same envelope retires it instead.
    fn rebase_remote_push(
        &mut self,
        envelope: &PushEnvelope,
        result_tick: RemoteTick,
        hosted_ms: u64,
    ) -> RemoteResult<(RemoteTick, PushOutcome)> {
        let mut tick = RemoteTick {
            push_rebases: 1,
            ..RemoteTick::default()
        };
        let key = (envelope.mutation_id.clone(), envelope.commit_seq);
        if self.replay_rebase_retried.as_ref() == Some(&key) {
            self.replay_rebase_retried = None;
            let cause = RemoteMutationCause::new(
                None,
                "Replay was rebased twice against a merge witness that kept moving, so it was retired without applying. Its local after-image is retained as a revision.",
            );
            tick.merge(self.reject_remote_push(envelope, Some(&cause), result_tick, hosted_ms)?);
            return Ok((tick, PushOutcome::Rejected));
        }
        self.replay_rebase_retried = Some(key);
        self.wait_for_rebase_remote_write();
        tick.merge(result_tick);
        Ok((tick, PushOutcome::Rebase))
    }

    /// Reject one durable replay whose target function produced a terminal Convex application
    /// error instead of the Embedded settlement envelope. The durable after-image is retained as a
    /// revision so app code can recover it.
    ///
    /// `cause` is reported, never persisted: the durable disposition stays the closed
    /// `EMBEDDED_REJECTED` code and untrusted application text never enters the settlement wire
    /// shape, which stays closed to `code` alone. It rides only on this tick, bounded by
    /// [`RemoteMutationCause`], because `EMBEDDED_REJECTED` alone cannot distinguish the several
    /// conditions that reach here.
    pub(super) fn reject_remote_push(
        &mut self,
        envelope: &PushEnvelope,
        cause: Option<&RemoteMutationCause>,
        result_tick: RemoteTick,
        hosted_ms: u64,
    ) -> RemoteResult<RemoteTick> {
        let queued = self.queued_front(envelope, "rejection")?;
        let settled = self
            .store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: envelope.mutation_id.clone(),
                expected_commit_seq: envelope.commit_seq,
                now_ms: self.clock.now_ms()?,
                outcome: storage::RemoteSettlementOutcome::Rejected {
                    schedules: queued.local_schedule_ids.clone(),
                    targets: rejected_write_targets(&queued)
                        .into_iter()
                        .map(|(table, local_document_id)| storage::RemoteRowTarget {
                            table,
                            local_document_id,
                            server_rev_id: None,
                            // A target that could not invoke its function has no authoritative
                            // replacement. Preserve every local after-image rather than silently
                            // restoring an old projection.
                            retain: true,
                        })
                        .collect(),
                    projections: Vec::new(),
                    merge: (!queued.merge.is_empty()).then(|| storage::MergeRejection {
                        code: storage::MergeGroupRejectionCode::BundleRejected,
                        cause: storage::MergeRecoveryCause {
                            code: cause.and_then(|value| value.code().map(str::to_owned)),
                            message: cause.map_or_else(
                                || {
                                    "Authored merge group was rejected before hosted apply."
                                        .to_owned()
                                },
                                |value| value.message().to_owned(),
                            ),
                        },
                    }),
                },
            })?;
        let mut tick = result_tick;
        let retained = absorb_settlement(&mut tick, settled);
        tick.push_failed += 1;
        if tick.push_error.is_none() {
            tick.push_error = cause.map(RemoteMutationCause::describe);
        }
        tick.settlements.push(RemoteMutationSettlement::new(
            &envelope.mutation_id,
            &envelope.function,
            RemoteMutationOutcome::Rejected(storage::RejectionCode::Rejected),
            cause.cloned(),
            hosted_ms,
            retained,
        ));
        Ok(tick)
    }

    /// The durable queue front, which a verdict for `envelope` must still be.
    fn queued_front(&self, envelope: &PushEnvelope, what: &str) -> RemoteResult<PushEnvelope> {
        let queued = self.read_queued_envelope()?.ok_or_else(|| {
            RemoteError::Protocol(format!("remote push {what} lost its queued envelope"))
        })?;
        if queued.mutation_id != envelope.mutation_id || queued.commit_seq != envelope.commit_seq {
            return Err(RemoteError::Protocol(format!(
                "remote push {what} is not at the durable queue front"
            )));
        }
        Ok(queued)
    }

    pub(super) fn authoritative_projections(
        &self,
        queued: &PushEnvelope,
        prepared: &PushEnvelope,
        response: &storage::PushResponse,
        now_ms: i64,
        committed_at: Option<f64>,
    ) -> RemoteResult<Vec<AuthoritativeRow>> {
        let mut pending = Vec::with_capacity(response.authoritative.len());
        for change in &response.authoritative {
            let (table, server_id, fields, plain_hash) = match change {
                storage::AuthoritativeChange::Put {
                    table,
                    row_id,
                    fields,
                    plain_hash,
                } => (table, row_id, Some(fields), plain_hash),
                storage::AuthoritativeChange::Delete {
                    table,
                    row_id,
                    plain_hash,
                } => (table, row_id, None, plain_hash),
            };
            let address =
                self.local_id_for_authoritative(queued, prepared, response, table, server_id)?;
            let row = fields
                .map(serde_json::to_string)
                .transpose()
                .map_err(|error| {
                    RemoteError::Protocol(format!("authoritative row JSON encode failed: {error}"))
                })?;
            pending.push((
                table.clone(),
                address,
                AuthoritativeRow {
                    table: table.clone(),
                    local_document_id: None,
                    plain_hash: plain_hash.clone(),
                    server_document_id: server_id.clone(),
                    projection_hash: codec::sha256_value(
                        fields.unwrap_or(&serde_json::Value::Null),
                    )?,
                    current_root_id: None,
                    current_node_id: None,
                    row,
                    logical_clock: committed_at,
                    received_time: now_ms,
                },
            ));
        }

        let mut unresolved_by_table = BTreeMap::<String, usize>::new();
        for (table, address, _) in &pending {
            if !matches!(address, AuthoritativeLocalAddress::Matched(_)) {
                *unresolved_by_table.entry(table.clone()).or_default() += 1;
            }
        }
        let mut claimed = BTreeSet::new();
        let mut projections = Vec::with_capacity(pending.len());
        for (table, address, mut projection) in pending {
            let local_id = match address {
                AuthoritativeLocalAddress::Matched(local_id) => local_id,
                AuthoritativeLocalAddress::AdoptHosted => projection.server_document_id.clone(),
                AuthoritativeLocalAddress::SoleDurable(local_id) => {
                    if unresolved_by_table.get(&table).copied() != Some(1) {
                        return Err(RemoteError::Protocol(
                            "authoritative rows have an ambiguous durable local address".to_owned(),
                        ));
                    }
                    local_id
                }
            };
            if !claimed.insert((table, local_id.clone())) {
                return Err(RemoteError::Protocol(
                    "authoritative rows resolved to the same local address".to_owned(),
                ));
            }
            projection.local_document_id = Some(local_id);
            projections.push(projection);
        }
        Ok(projections)
    }

    pub(super) fn local_id_for_authoritative(
        &self,
        queued: &PushEnvelope,
        prepared: &PushEnvelope,
        response: &storage::PushResponse,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<AuthoritativeLocalAddress> {
        if let Some(local_id) =
            Self::authoritative_insert_local_id(queued, response, table, server_id)?
        {
            return Ok(AuthoritativeLocalAddress::Matched(local_id));
        }
        if let Some(local_id) = self.authoritative_hosted_local_id(queued, table, server_id)? {
            return Ok(AuthoritativeLocalAddress::Matched(local_id));
        }
        if let Some(local_id) = sole(
            Self::authoritative_structural_local_ids(queued, prepared, table, server_id),
            "authoritative row has ambiguous local addresses",
        )? {
            return Ok(AuthoritativeLocalAddress::Matched(local_id));
        }
        // A cached hosted settlement can outlive the prepared after-image that originally named
        // the row (for example, an older runtime omitted an unresolved image while still sending
        // the mutation). A single durable address for this table is still unambiguous. Do not guess
        // when the envelope touched more than one possible row.
        if let Some(local_id) = sole(
            Self::authoritative_durable_local_ids(queued, table),
            "authoritative row has ambiguous durable local addresses",
        )? {
            return Ok(AuthoritativeLocalAddress::SoleDurable(local_id));
        }
        // No durable local address survived. The hosted mutation is already terminal, so adopt this
        // row exactly like an ordinary pull: passing the hosted id as the proposed address makes the
        // store allocate its deterministic local projection id. This preserves the authoritative
        // result and drains the envelope without inventing an association to unrelated local state.
        Ok(AuthoritativeLocalAddress::AdoptHosted)
    }

    fn authoritative_insert_local_id(
        queued: &PushEnvelope,
        response: &storage::PushResponse,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<Option<String>> {
        let Some(insert) = response
            .inserts
            .iter()
            .find(|insert| insert.table == table && insert.id == server_id)
        else {
            return Ok(None);
        };
        queued
            .id_allocations
            .get(insert.ordinal)
            .cloned()
            .map(Some)
            .ok_or_else(|| {
                RemoteError::Protocol(
                    "authoritative insert has no matching local allocation".to_owned(),
                )
            })
    }

    fn authoritative_hosted_local_id(
        &self,
        queued: &PushEnvelope,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<Option<String>> {
        for candidate in &queued.after_images {
            if candidate.table == table
                && self.hosted_id_of(&candidate.row_id)?.as_deref() == Some(server_id)
            {
                return Ok(Some(candidate.row_id.clone()));
            }
        }
        for witness in &queued.read_set {
            if let storage::BaseVersion::Point {
                table: witness_table,
                id,
                ..
            } = witness
            {
                if witness_table == table && self.hosted_id_of(id)?.as_deref() == Some(server_id) {
                    return Ok(Some(id.clone()));
                }
            }
        }
        Ok(None)
    }

    fn authoritative_structural_local_ids(
        queued: &PushEnvelope,
        prepared: &PushEnvelope,
        table: &str,
        server_id: &str,
    ) -> BTreeSet<String> {
        let mut structural = BTreeSet::new();
        for prepared_candidate in &prepared.after_images {
            if prepared_candidate.table != table || prepared_candidate.row_id != server_id {
                continue;
            }
            for queued_candidate in &queued.after_images {
                if queued_candidate.table == table
                    && queued_candidate.content == prepared_candidate.content
                {
                    structural.insert(queued_candidate.row_id.clone());
                }
            }
        }
        for prepared_witness in &prepared.read_set {
            let storage::BaseVersion::Point {
                table: prepared_table,
                id: prepared_id,
                version: prepared_version,
                content_hash: prepared_hash,
                ..
            } = prepared_witness
            else {
                continue;
            };
            if prepared_table != table || prepared_id != server_id {
                continue;
            }
            for queued_witness in &queued.read_set {
                let storage::BaseVersion::Point {
                    table: queued_table,
                    id: queued_id,
                    version: queued_version,
                    content_hash: queued_hash,
                    ..
                } = queued_witness
                else {
                    continue;
                };
                if queued_table == table
                    && Self::same_logical_clock(*queued_version, *prepared_version)
                    && queued_hash == prepared_hash
                {
                    structural.insert(queued_id.clone());
                }
            }
        }
        structural
    }

    fn authoritative_durable_local_ids(queued: &PushEnvelope, table: &str) -> BTreeSet<String> {
        let mut durable = BTreeSet::new();
        durable.extend(
            queued
                .after_images
                .iter()
                .filter(|candidate| candidate.table == table)
                .map(|candidate| candidate.row_id.clone()),
        );
        durable.extend(queued.read_set.iter().filter_map(|witness| match witness {
            storage::BaseVersion::Point {
                table: witness_table,
                id,
                ..
            } if witness_table == table => Some(id.clone()),
            _ => None,
        }));
        durable.extend(
            queued
                .merge
                .iter()
                .filter(|effect| effect.table == table)
                .map(|effect| effect.row_id.clone()),
        );
        durable
    }

    /// `logicalClock` is a durable version identity here, not a numeric measurement. Only a
    /// finite, bit-identical clock can prove that the queued and prepared witnesses describe the
    /// same row version.
    fn same_logical_clock(queued: f64, prepared: f64) -> bool {
        queued.is_finite() && prepared.is_finite() && queued.to_bits() == prepared.to_bits()
    }

    fn validate_revision_settlement(
        &self,
        envelope: &PushEnvelope,
        response: &storage::PushResponse,
    ) -> RemoteResult<BTreeMap<(String, String), String>> {
        if matches!(
            response.outcome(),
            PushOutcome::Applied | PushOutcome::Rebase
        ) {
            if !response.revisions.is_empty() {
                return Err(RemoteError::Protocol(
                    "an applied or rebase settlement cannot retain rejected revisions".to_owned(),
                ));
            }
            return Ok(BTreeMap::new());
        }

        let mut settled = BTreeMap::new();
        let mut rev_ids = BTreeSet::new();
        for receipt in &response.revisions {
            if receipt.table.is_empty() || receipt.row_id.is_empty() || receipt.rev_id.is_empty() {
                return Err(RemoteError::Protocol(
                    "retained revision receipts require a table, row ID, and rev ID".to_owned(),
                ));
            }
            if !rev_ids.insert(receipt.rev_id.clone()) {
                return Err(RemoteError::Protocol(
                    "retained revision receipts contain a duplicate rev ID".to_owned(),
                ));
            }

            let mut local_id = None;
            for candidate in &envelope.after_images {
                if candidate.table != receipt.table {
                    continue;
                }
                if self.hosted_id_of(&candidate.row_id)?.as_deref() == Some(receipt.row_id.as_str())
                {
                    local_id = Some(candidate.row_id.clone());
                    break;
                }
            }
            let local_id = local_id.ok_or_else(|| {
                RemoteError::Protocol(
                    "retained revision receipt does not address an offered after-image".to_owned(),
                )
            })?;
            if settled
                .insert((receipt.table.clone(), local_id), receipt.rev_id.clone())
                .is_some()
            {
                return Err(RemoteError::Protocol(
                    "retained revision receipts contain a duplicate row address".to_owned(),
                ));
            }
        }
        Ok(settled)
    }
}

/// The one address a candidate set names, `None` for an empty set, and an error for several.
fn sole(candidates: BTreeSet<String>, ambiguous: &str) -> RemoteResult<Option<String>> {
    let mut candidates = candidates.into_iter();
    match (candidates.next(), candidates.next()) {
        (Some(only), None) => Ok(Some(only)),
        (Some(_), Some(_)) => Err(RemoteError::Protocol(ambiguous.to_owned())),
        (None, _) => Ok(None),
    }
}

/// The merge writes an applied settlement acknowledges, each checked against the envelope that
/// was sent and the one that is queued.
fn applied_merge_writes(
    queued: &PushEnvelope,
    prepared: &PushEnvelope,
    response: &PushResponse,
) -> RemoteResult<Vec<storage::MergeRemoteWrite>> {
    if response.merge.len() != prepared.merge.len() || prepared.merge.len() != queued.merge.len() {
        return Err(RemoteError::Protocol(
            "applied settlement merge acknowledgements do not match the envelope".to_owned(),
        ));
    }
    response
        .merge
        .iter()
        .zip(&prepared.merge)
        .zip(&queued.merge)
        .map(|((settled, prepared), local)| {
            if prepared.table != local.table
                || prepared.field != local.field
                || prepared.kind != local.kind
                || prepared.payload != local.payload
                || prepared.effect_id != local.effect_id
                || prepared.hash != local.hash
                || settled.effect_id != prepared.effect_id
                || settled.table != prepared.table
                || settled.row_id != prepared.row_id
                || settled.field != prepared.field
                || settled.kind != prepared.kind
                || settled.hash != prepared.hash
            {
                return Err(RemoteError::Protocol(
                    "applied settlement merge acknowledgement changed identity".to_owned(),
                ));
            }
            Ok(storage::MergeRemoteWrite {
                table: local.table.clone(),
                id: local.row_id.clone(),
                field: local.field.clone(),
                kind: local.kind,
                effect_id: local.effect_id.clone(),
                payload: prepared.payload.clone(),
                hash: prepared.hash.clone(),
            })
        })
        .collect()
}

fn rejected_outcome(
    queued: &PushEnvelope,
    revisions: &BTreeMap<(String, String), String>,
    outcome: PushOutcome,
    projections: Vec<AuthoritativeRow>,
) -> storage::RemoteSettlementOutcome {
    let conflict = outcome == PushOutcome::Conflict;
    storage::RemoteSettlementOutcome::Rejected {
        schedules: queued.local_schedule_ids.clone(),
        targets: rejected_write_targets(queued)
            .into_iter()
            .map(|(table, local_document_id)| {
                let key = (table.clone(), local_document_id.clone());
                storage::RemoteRowTarget {
                    retain: rejected_target_should_retain(queued, revisions, &key, !conflict),
                    server_rev_id: revisions.get(&key).cloned(),
                    table,
                    local_document_id,
                }
            })
            .collect(),
        projections,
        merge: (!queued.merge.is_empty()).then(|| storage::MergeRejection {
            code: if conflict {
                storage::MergeGroupRejectionCode::IdentityConflict
            } else {
                storage::MergeGroupRejectionCode::BundleRejected
            },
            cause: storage::MergeRecoveryCause {
                code: None,
                message: if conflict {
                    "Hosted mutation rejected the authored merge group because its identity conflicted."
                } else {
                    "Hosted mutation rejected the authored merge group."
                }
                .to_owned(),
            },
        }),
    }
}

/// Fold what a settlement write committed into the tick; the revisions it retained are returned
/// for the settlement record.
fn absorb_settlement(
    tick: &mut RemoteTick,
    settled: storage::RemoteSettlementWriteResult,
) -> Vec<storage::RetainedRevision> {
    tick.rows_applied += settled.projection.committed.len();
    for commit in settled.projection.committed {
        for table in commit.changed_tables {
            if !tick.changed_tables.contains(&table) {
                tick.changed_tables.push(table);
            }
        }
    }
    let retained = settled.projection.reroots;
    tick.retained_revisions.extend(retained.iter().cloned());
    retained
}

fn validate_insert_settlement(
    envelope: &PushEnvelope,
    response: &storage::PushResponse,
) -> RemoteResult<Vec<storage::RemoteIdMapping>> {
    if envelope.inserts.len() != envelope.id_allocations.len() {
        return Err(RemoteError::Protocol(
            "queued push insert declarations do not match its local ID allocations".to_owned(),
        ));
    }
    for (ordinal, insert) in envelope.inserts.iter().enumerate() {
        if insert.mutation_id != envelope.mutation_id || insert.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "queued push inserts must be contiguous ordinals owned by the mutation".to_owned(),
            ));
        }
        if envelope.id_allocations[ordinal].is_empty()
            || envelope.id_allocations[..ordinal].contains(&envelope.id_allocations[ordinal])
        {
            return Err(RemoteError::Protocol(
                "queued push contains an empty or duplicate local ID allocation".to_owned(),
            ));
        }
    }
    if response.outcome() != PushOutcome::Applied {
        if !response.inserts.is_empty() {
            return Err(RemoteError::Protocol(
                "a non-applied push settlement cannot contain hosted inserts".to_owned(),
            ));
        }
        return Ok(Vec::new());
    }
    if response.inserts.len() != envelope.inserts.len() {
        return Err(RemoteError::Protocol(
            "applied push settlement insert count does not match its declarations".to_owned(),
        ));
    }
    let mut mappings = Vec::with_capacity(response.inserts.len());
    for (ordinal, settled) in response.inserts.iter().enumerate() {
        let expected = &envelope.inserts[ordinal];
        if settled.ordinal != ordinal || settled.table != expected.table || settled.id.is_empty() {
            return Err(RemoteError::Protocol(
                "applied push inserts must match their declarations in ordinal order".to_owned(),
            ));
        }
        if response.inserts[..ordinal]
            .iter()
            .any(|prior| prior.table == settled.table && prior.id == settled.id)
        {
            return Err(RemoteError::Protocol(
                "applied push contains a duplicate hosted insert ID".to_owned(),
            ));
        }
        mappings.push(storage::RemoteIdMapping {
            table: settled.table.clone(),
            server_document_id: settled.id.clone(),
            local_document_id: envelope.id_allocations[ordinal].clone(),
        });
    }
    Ok(mappings)
}

fn validate_schedule_settlement(
    envelope: &PushEnvelope,
    response: &storage::PushResponse,
) -> RemoteResult<Vec<(String, String)>> {
    if envelope.schedules.len() != envelope.local_schedule_ids.len() {
        return Err(RemoteError::Protocol(
            "queued push schedule declarations do not match its local schedule IDs".to_owned(),
        ));
    }
    for (ordinal, reference) in envelope.schedules.iter().enumerate() {
        if reference.mutation_id != envelope.mutation_id || reference.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "queued push schedules must be contiguous ordinals owned by the mutation"
                    .to_owned(),
            ));
        }
        if envelope.local_schedule_ids[..ordinal].contains(&envelope.local_schedule_ids[ordinal]) {
            return Err(RemoteError::Protocol(
                "queued push contains a duplicate local schedule ID".to_owned(),
            ));
        }
    }

    if response.outcome() != PushOutcome::Applied {
        if !response.schedules.is_empty() {
            return Err(RemoteError::Protocol(
                "a non-applied push settlement cannot contain hosted schedules".to_owned(),
            ));
        }
        return Ok(Vec::new());
    }
    if response.schedules.len() != envelope.schedules.len() {
        return Err(RemoteError::Protocol(
            "applied push settlement schedule count does not match its declarations".to_owned(),
        ));
    }

    let mut mappings = Vec::with_capacity(response.schedules.len());
    for (ordinal, settled) in response.schedules.iter().enumerate() {
        if settled.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "applied push schedules must be returned once in ordinal order".to_owned(),
            ));
        }
        if settled.id.is_empty()
            || response.schedules[..ordinal]
                .iter()
                .any(|prior| prior.id == settled.id)
        {
            return Err(RemoteError::Protocol(
                "applied push contains an empty or duplicate hosted schedule ID".to_owned(),
            ));
        }
        mappings.push((
            envelope.local_schedule_ids[ordinal].clone(),
            settled.id.clone(),
        ));
    }
    Ok(mappings)
}

fn validate_upload_settlement(
    envelope: &PushEnvelope,
    response: &storage::PushResponse,
) -> RemoteResult<()> {
    for (ordinal, reference) in envelope.uploads.iter().enumerate() {
        if reference.mutation_id != envelope.mutation_id || reference.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "queued push uploads must be contiguous ordinals owned by the mutation".to_owned(),
            ));
        }
    }
    if response.outcome() != PushOutcome::Applied {
        if !response.uploads.is_empty() {
            return Err(RemoteError::Protocol(
                "a non-applied push settlement cannot contain hosted upload URLs".to_owned(),
            ));
        }
        return Ok(());
    }
    if response.uploads.len() != envelope.uploads.len() {
        return Err(RemoteError::Protocol(
            "applied push settlement upload count does not match its declarations".to_owned(),
        ));
    }
    for (ordinal, settled) in response.uploads.iter().enumerate() {
        if settled.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "applied push uploads must be returned once in ordinal order".to_owned(),
            ));
        }
        if settled.url.is_empty()
            || response.uploads[..ordinal]
                .iter()
                .any(|prior| prior.url == settled.url)
        {
            return Err(RemoteError::Protocol(
                "applied push contains an empty or duplicate hosted upload URL".to_owned(),
            ));
        }
    }
    Ok(())
}

pub(super) fn rejected_write_targets(envelope: &PushEnvelope) -> BTreeSet<(String, String)> {
    envelope
        .after_images
        .iter()
        .map(|candidate| (candidate.table.clone(), candidate.row_id.clone()))
        .chain(
            envelope
                .merge
                .iter()
                .map(|effect| (effect.table.clone(), effect.row_id.clone())),
        )
        .collect()
}

pub(super) fn rejected_target_should_retain(
    envelope: &PushEnvelope,
    revisions: &BTreeMap<(String, String), String>,
    key: &(String, String),
    retain_rejected: bool,
) -> bool {
    retain_rejected
        || revisions.contains_key(key)
        || envelope
            .merge
            .iter()
            .any(|effect| (&effect.table, &effect.row_id) == (&key.0, &key.1))
}
