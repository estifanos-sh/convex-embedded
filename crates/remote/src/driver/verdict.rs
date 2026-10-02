//! Adopting a hosted push verdict: validation of the settlement against the queued envelope, and the local write it becomes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::{AuthoritativeRow, EmbeddedStore};

use super::{
    dispatch::{hosted_id_of, mutation_push_response, queued_envelope, PushLane},
    session::Session,
};
use crate::push::PushResponse;
use crate::{
    codec,
    push::{PushEnvelope, PushOutcome},
    sync::FunctionResult,
    RemoteError, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteResult, RemoteTick,
};

#[derive(Debug, PartialEq, Eq)]
pub enum AuthoritativeLocalAddress {
    Matched(String),
    SoleDurable(String),
    AdoptHosted,
}

/// A hosted verdict checked against the durable queue front and bound to local addresses.
struct Validated {
    queued: PushEnvelope,
    envelope: Arc<PushEnvelope>,
    response: PushResponse,
    ids: Vec<storage::RemoteIdMapping>,
    schedules: Vec<storage::RemoteScheduleMapping>,
    revisions: BTreeMap<(String, String), String>,
    projections: Vec<AuthoritativeRow>,
}

fn validate(
    store: &EmbeddedStore,
    envelope: Arc<PushEnvelope>,
    response: PushResponse,
    now_ms: i64,
    committed_at: Option<f64>,
) -> RemoteResult<Validated> {
    let queued = queued_front(store, &envelope, "settlement")?;
    if response.mutation_id != envelope.mutation_id {
        return Err(RemoteError::protocol(
            "remote push settlement mutation ID does not match its queued envelope",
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
    let revisions = validate_revision_settlement(store, &queued, &response)?;
    let projections = if response.outcome() == PushOutcome::Rebase {
        Vec::new()
    } else {
        authoritative_projections(store, &queued, &envelope, &response, now_ms, committed_at)?
    };
    Ok(Validated {
        queued,
        envelope,
        response,
        ids,
        schedules,
        revisions,
        projections,
    })
}

impl PushLane {
    /// Adopt the server re-run verdict (§2/§11 D2): bind each inserted local id to its hosted id,
    /// count conflicts, and drain the settled envelope from the durable queue by `op_id`. LWW is
    /// demoted to pull-adoption order (e1 §8) — the server verdict is authoritative here, and the
    /// pull response delivers the authoritative rows the client converges on.
    pub fn complete(
        &mut self,
        session: &Session,
        envelope: Arc<PushEnvelope>,
        result: &FunctionResult,
        result_tick: RemoteTick,
        hosted_ms: u64,
        committed_at: Option<f64>,
    ) -> RemoteResult<(RemoteTick, PushOutcome)> {
        let response = mutation_push_response(&envelope, result)?;
        let now = session.clock.now_ms()?;
        let Validated {
            queued,
            envelope,
            response,
            ids,
            schedules,
            revisions,
            projections,
        } = session
            .store
            .read(move |store| validate(store, envelope, response, now, committed_at))?;
        let Some(settled_outcome) = RemoteMutationOutcome::settled(response.verdict) else {
            return self.rebase(session, &envelope, result_tick, hosted_ms);
        };
        self.rebase_retried = None;
        let response_outcome = response.outcome();
        let cause = response.reason.as_deref().map(|reason| {
            let code = match response.verdict {
                crate::push::PushVerdict::Rejected(code) => Some(code.as_str()),
                _ => None,
            };
            RemoteMutationCause::new(code, reason)
        });
        let mut tick = RemoteTick {
            push_error: cause.as_ref().map(RemoteMutationCause::describe),
            ..RemoteTick::default()
        };
        let outcome = match response_outcome {
            PushOutcome::Applied => storage::RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                merge: applied_merge_writes(&queued, &envelope, &response)?,
                committed_at,
            },
            PushOutcome::Conflict | PushOutcome::Rejected => {
                if !response.merge.is_empty() {
                    return Err(RemoteError::protocol(
                        "non-applied settlement carried merge acknowledgements",
                    ));
                }
                let rejection = match response.verdict {
                    crate::push::PushVerdict::Rejected(code) => code.rejection(),
                    _ => storage::Rejection::Conflict,
                };
                rejected_outcome(&queued, &revisions, rejection, projections)
            }
            PushOutcome::Rebase => unreachable!("a rebase verdict never settles"),
        };
        let settlement = storage::RemoteSettlementWrite {
            mutation_id: envelope.mutation_id.clone(),
            expected_commit_seq: envelope.commit_seq,
            now_ms: now,
            outcome,
        };
        let settled = session
            .store
            .write(move |store| Ok(store.remote().settlement().write(&settlement)?))?;
        match response_outcome {
            PushOutcome::Applied => {
                tick.push_accepted += 1;
                tick.pushed += 1;
            }
            PushOutcome::Conflict => tick.push_conflicts += 1,
            PushOutcome::Rejected => tick.push_failed += 1,
            PushOutcome::Rebase => unreachable!("a rebase verdict never settles"),
        }
        let retained_revisions = absorb_settlement(&mut tick, settled);
        tick.settlements.push(RemoteMutationSettlement {
            mutation_id: envelope.mutation_id.clone(),
            function: envelope.function.clone(),
            outcome: settled_outcome,
            cause,
            retained_revisions,
            hosted_ms,
        });
        tick.merge(result_tick);
        Ok((tick, response_outcome))
    }

    /// A rebase verdict retains the envelope at the queue front for one catch-up; a second rebase
    /// of the same envelope retires it instead.
    fn rebase(
        &mut self,
        session: &Session,
        envelope: &PushEnvelope,
        result_tick: RemoteTick,
        hosted_ms: u64,
    ) -> RemoteResult<(RemoteTick, PushOutcome)> {
        let mut tick = RemoteTick {
            push_rebases: 1,
            ..RemoteTick::default()
        };
        let key = (envelope.mutation_id.clone(), envelope.commit_seq);
        if self.rebase_retried.as_ref() == Some(&key) {
            self.rebase_retried = None;
            let cause = RemoteMutationCause::new(
                None,
                "Replay was rebased twice against a merge witness that kept moving, so it was retired without applying. Its local after-image is retained as a revision.",
            );
            tick.merge(Self::reject(
                session,
                envelope,
                Some(&cause),
                result_tick,
                hosted_ms,
            )?);
            return Ok((tick, PushOutcome::Rejected));
        }
        self.rebase_retried = Some(key);
        if session.config.watch {
            self.rebased = Some(rebased_rows(envelope));
        }
        self.replay = self.replay.wait_for_remote_write();
        tick.merge(result_tick);
        Ok((tick, PushOutcome::Rebase))
    }

    /// Settle what a deployment refused as already settled and reclaimed: every queued envelope at
    /// or below its `consumed_seq` is settled rejected as `Reclaimed`, its local after-images
    /// retained, and the replica takes a fresh id so the rest of the queue, and every later
    /// commit, is pushed under sequences the deployment has never consumed. Retrying under the
    /// old id could only be refused again.
    pub fn reclaim(
        session: &Session,
        consumed_seq: i64,
        hosted_ms: u64,
    ) -> RemoteResult<RemoteTick> {
        let now_ms = session.clock.now_ms()?;
        let settled = session.store.write(move |store| {
            let mut settled = Vec::new();
            while let Some(queued) =
                queued_envelope(store)?.filter(|queued| queued.commit_seq <= consumed_seq)
            {
                let settlement = storage::RemoteSettlementWrite {
                    mutation_id: queued.mutation_id.clone(),
                    expected_commit_seq: queued.commit_seq,
                    now_ms,
                    outcome: storage::RemoteSettlementOutcome::Rejected {
                        rejection: storage::Rejection::Reclaimed,
                        targets: rejected_write_targets(&queued)
                            .into_iter()
                            .map(|(table, local_document_id)| storage::RemoteRowTarget {
                                table: table.to_owned(),
                                local_document_id: local_document_id.to_owned(),
                                server_rev_id: None,
                                retain: true,
                            })
                            .collect(),
                        schedules: queued.local_schedule_ids.clone(),
                        projections: Vec::new(),
                    },
                };
                let written = store.remote().settlement().write(&settlement)?;
                settled.push((queued.mutation_id, queued.function, written));
            }
            store.replica().rotate()?;
            Ok(settled)
        })?;
        let mut tick = RemoteTick::default();
        for (mutation_id, function, written) in settled {
            let retained_revisions = absorb_settlement(&mut tick, written);
            tick.push_failed += 1;
            tick.settlements.push(RemoteMutationSettlement {
                mutation_id,
                function,
                outcome: RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Reclaimed),
                cause: None,
                retained_revisions,
                hosted_ms,
            });
        }
        Ok(tick)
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
    pub fn reject(
        session: &Session,
        envelope: &PushEnvelope,
        cause: Option<&RemoteMutationCause>,
        result_tick: RemoteTick,
        hosted_ms: u64,
    ) -> RemoteResult<RemoteTick> {
        let mutation_id = envelope.mutation_id.clone();
        let commit_seq = envelope.commit_seq;
        let now_ms = session.clock.now_ms()?;
        let settled = session.store.write(move |store| {
            let queued = store
                .remote()
                .envelope()
                .list(1)?
                .first()
                .map(|json| PushEnvelope::decode(json))
                .transpose()?
                .filter(|queued| {
                    queued.mutation_id == mutation_id && queued.commit_seq == commit_seq
                })
                .ok_or_else(|| {
                    RemoteError::protocol("remote push rejection is not at the durable queue front")
                })?;
            let settlement = storage::RemoteSettlementWrite {
                mutation_id,
                expected_commit_seq: commit_seq,
                now_ms,
                outcome: storage::RemoteSettlementOutcome::Rejected {
                    rejection: storage::Rejection::Rejected,
                    targets: rejected_write_targets(&queued)
                        .into_iter()
                        .map(|(table, local_document_id)| storage::RemoteRowTarget {
                            table: table.to_owned(),
                            local_document_id: local_document_id.to_owned(),
                            server_rev_id: None,
                            // A target that could not invoke its function has no authoritative
                            // replacement. Preserve every local after-image rather than
                            // silently restoring an old projection.
                            retain: true,
                        })
                        .collect(),
                    schedules: queued.local_schedule_ids,
                    projections: Vec::new(),
                },
            };
            Ok(store.remote().settlement().write(&settlement)?)
        })?;
        let mut tick = result_tick;
        let retained_revisions = absorb_settlement(&mut tick, settled);
        tick.push_failed += 1;
        if tick.push_error.is_none() {
            tick.push_error = cause.map(RemoteMutationCause::describe);
        }
        tick.settlements.push(RemoteMutationSettlement {
            mutation_id: envelope.mutation_id.clone(),
            function: envelope.function.clone(),
            outcome: RemoteMutationOutcome::Rejected(crate::push::RejectionCode::Rejected),
            cause: cause.cloned(),
            retained_revisions,
            hosted_ms,
        });
        Ok(tick)
    }
}

/// The durable queue front, which a verdict for `envelope` must still be.
fn queued_front(
    store: &EmbeddedStore,
    envelope: &PushEnvelope,
    what: &str,
) -> RemoteResult<PushEnvelope> {
    let queued = queued_envelope(store)?.ok_or_else(|| {
        RemoteError::Protocol(format!("remote push {what} lost its queued envelope"))
    })?;
    if queued.mutation_id != envelope.mutation_id || queued.commit_seq != envelope.commit_seq {
        return Err(RemoteError::Protocol(format!(
            "remote push {what} is not at the durable queue front"
        )));
    }
    Ok(queued)
}

pub fn authoritative_projections(
    store: &EmbeddedStore,
    queued: &PushEnvelope,
    prepared: &PushEnvelope,
    response: &crate::push::PushResponse,
    now_ms: i64,
    committed_at: Option<f64>,
) -> RemoteResult<Vec<AuthoritativeRow>> {
    let mut pending = Vec::with_capacity(response.authoritative.len());
    let mut unresolved_by_table = BTreeMap::<&str, usize>::new();
    for change in &response.authoritative {
        let (table, server_id, fields, plain_hash) = match change {
            crate::push::AuthoritativeChange::Put {
                table,
                row_id,
                fields,
                plain_hash,
            } => (table, row_id, Some(fields), plain_hash),
            crate::push::AuthoritativeChange::Delete {
                table,
                row_id,
                plain_hash,
            } => (table, row_id, None, plain_hash),
        };
        let address =
            local_id_for_authoritative(store, queued, prepared, response, table, server_id)?;
        if !matches!(address, AuthoritativeLocalAddress::Matched(_)) {
            *unresolved_by_table.entry(table).or_default() += 1;
        }
        let row = fields
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| {
                RemoteError::Protocol(format!("authoritative row JSON encode failed: {error}"))
            })?;
        pending.push((
            address,
            AuthoritativeRow {
                table: table.clone(),
                local_document_id: None,
                plain_hash: plain_hash.clone(),
                server_document_id: server_id.clone(),
                projection_hash: codec::sha256_value(fields.unwrap_or(&serde_json::Value::Null))?,
                current_root_id: None,
                current_node_id: None,
                row,
                logical_clock: committed_at,
                received_time: now_ms,
            },
        ));
    }

    let mut projections = Vec::with_capacity(pending.len());
    for (address, mut projection) in pending {
        let local_id = match address {
            AuthoritativeLocalAddress::Matched(local_id) => local_id,
            AuthoritativeLocalAddress::AdoptHosted => projection.server_document_id.clone(),
            AuthoritativeLocalAddress::SoleDurable(local_id) => {
                if unresolved_by_table.get(projection.table.as_str()).copied() != Some(1) {
                    return Err(RemoteError::protocol(
                        "authoritative rows have an ambiguous durable local address",
                    ));
                }
                local_id
            }
        };
        projection.local_document_id = Some(local_id);
        projections.push(projection);
    }
    let claimed = projections
        .iter()
        .map(|projection| (&projection.table, &projection.local_document_id))
        .collect::<BTreeSet<_>>();
    if claimed.len() != projections.len() {
        return Err(RemoteError::protocol(
            "authoritative rows resolved to the same local address",
        ));
    }
    Ok(projections)
}

pub fn local_id_for_authoritative(
    store: &EmbeddedStore,
    queued: &PushEnvelope,
    prepared: &PushEnvelope,
    response: &crate::push::PushResponse,
    table: &str,
    server_id: &str,
) -> RemoteResult<AuthoritativeLocalAddress> {
    if let Some(local_id) = authoritative_insert_local_id(queued, response, table, server_id)? {
        return Ok(AuthoritativeLocalAddress::Matched(local_id));
    }
    if let Some(local_id) = authoritative_hosted_local_id(store, queued, table, server_id)? {
        return Ok(AuthoritativeLocalAddress::Matched(local_id));
    }
    if let Some(local_id) = sole(
        authoritative_structural_local_ids(queued, prepared, table, server_id),
        "authoritative row has ambiguous local addresses",
    )? {
        return Ok(AuthoritativeLocalAddress::Matched(local_id));
    }
    // A cached hosted settlement can outlive the prepared after-image that originally named
    // the row (for example, an older runtime omitted an unresolved image while still sending
    // the mutation). A single durable address for this table is still unambiguous. Do not guess
    // when the envelope touched more than one possible row.
    if let Some(local_id) = sole(
        authoritative_durable_local_ids(queued, table),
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
    response: &crate::push::PushResponse,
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
            RemoteError::protocol("authoritative insert has no matching local allocation")
        })
}

/// The local row a push wrote, or edited a field of, by its hosted id.
fn after_image_local_id(
    store: &EmbeddedStore,
    envelope: &PushEnvelope,
    table: &str,
    server_id: &str,
) -> RemoteResult<Option<String>> {
    let written = envelope
        .after_images
        .iter()
        .map(|candidate| (&candidate.table, &candidate.row_id))
        .chain(
            envelope
                .merge
                .iter()
                .map(|effect| (&effect.table, &effect.row_id)),
        );
    for (candidate_table, row_id) in written {
        if candidate_table == table && hosted_id_of(store, row_id)?.as_deref() == Some(server_id) {
            return Ok(Some(row_id.clone()));
        }
    }
    Ok(None)
}

fn authoritative_hosted_local_id(
    store: &EmbeddedStore,
    queued: &PushEnvelope,
    table: &str,
    server_id: &str,
) -> RemoteResult<Option<String>> {
    if let Some(local_id) = after_image_local_id(store, queued, table, server_id)? {
        return Ok(Some(local_id));
    }
    for witness in &queued.read_set {
        if let crate::push::BaseVersion::Point {
            table: witness_table,
            id,
            ..
        } = witness
        {
            if witness_table == table && hosted_id_of(store, id)?.as_deref() == Some(server_id) {
                return Ok(Some(id.clone()));
            }
        }
    }
    Ok(None)
}

fn authoritative_structural_local_ids<'q>(
    queued: &'q PushEnvelope,
    prepared: &PushEnvelope,
    table: &str,
    server_id: &str,
) -> BTreeSet<&'q str> {
    let mut structural = BTreeSet::new();
    for prepared_candidate in &prepared.after_images {
        if prepared_candidate.table != table || prepared_candidate.row_id != server_id {
            continue;
        }
        for queued_candidate in &queued.after_images {
            if queued_candidate.table == table
                && queued_candidate.content == prepared_candidate.content
            {
                structural.insert(queued_candidate.row_id.as_str());
            }
        }
    }
    for prepared_witness in &prepared.read_set {
        let crate::push::BaseVersion::Point {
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
            let crate::push::BaseVersion::Point {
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
                && same_logical_clock(*queued_version, *prepared_version)
                && queued_hash == prepared_hash
            {
                structural.insert(queued_id.as_str());
            }
        }
    }
    structural
}

fn authoritative_durable_local_ids<'q>(queued: &'q PushEnvelope, table: &str) -> BTreeSet<&'q str> {
    let mut durable = BTreeSet::new();
    durable.extend(
        queued
            .after_images
            .iter()
            .filter(|candidate| candidate.table == table)
            .map(|candidate| candidate.row_id.as_str()),
    );
    durable.extend(queued.read_set.iter().filter_map(|witness| match witness {
        crate::push::BaseVersion::Point {
            table: witness_table,
            id,
            ..
        } if witness_table == table => Some(id.as_str()),
        _ => None,
    }));
    durable.extend(
        queued
            .merge
            .iter()
            .filter(|effect| effect.table == table)
            .map(|effect| effect.row_id.as_str()),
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
    store: &EmbeddedStore,
    envelope: &PushEnvelope,
    response: &crate::push::PushResponse,
) -> RemoteResult<BTreeMap<(String, String), String>> {
    if matches!(
        response.outcome(),
        PushOutcome::Applied | PushOutcome::Rebase
    ) {
        if !response.revisions.is_empty() {
            return Err(RemoteError::protocol(
                "an applied or rebase settlement cannot retain rejected revisions",
            ));
        }
        return Ok(BTreeMap::new());
    }

    let mut settled = BTreeMap::new();
    let mut rev_ids = BTreeSet::new();
    for receipt in &response.revisions {
        // A receipt naming no table or row addresses no offered after-image, which the lookup
        // below refuses.
        if receipt.rev_id.is_empty() {
            return Err(RemoteError::protocol(
                "retained revision receipts require a rev ID",
            ));
        }
        if !rev_ids.insert(receipt.rev_id.clone()) {
            return Err(RemoteError::protocol(
                "retained revision receipts contain a duplicate rev ID",
            ));
        }

        let local_id = after_image_local_id(store, envelope, &receipt.table, &receipt.row_id)?
            .ok_or_else(|| {
                RemoteError::protocol(
                    "retained revision receipt does not address a row the push wrote",
                )
            })?;
        if settled
            .insert((receipt.table.clone(), local_id), receipt.rev_id.clone())
            .is_some()
        {
            return Err(RemoteError::protocol(
                "retained revision receipts contain a duplicate row address",
            ));
        }
    }
    Ok(settled)
}

/// The one address a candidate set names, `None` for an empty set, and an error for several.
fn sole(candidates: BTreeSet<&str>, ambiguous: &str) -> RemoteResult<Option<String>> {
    let mut candidates = candidates.into_iter();
    match (candidates.next(), candidates.next()) {
        (Some(only), None) => Ok(Some(only.to_owned())),
        (Some(_), Some(_)) => Err(RemoteError::protocol(ambiguous)),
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
        return Err(RemoteError::protocol(
            "applied settlement merge acknowledgements do not match the envelope",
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
                return Err(RemoteError::protocol(
                    "applied settlement merge acknowledgement changed identity",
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
    rejection: storage::Rejection,
    projections: Vec<AuthoritativeRow>,
) -> storage::RemoteSettlementOutcome {
    let conflict = rejection == storage::Rejection::Conflict;
    storage::RemoteSettlementOutcome::Rejected {
        rejection,
        schedules: queued.local_schedule_ids.clone(),
        targets: rejected_write_targets(queued)
            .into_iter()
            .map(|key| storage::RemoteRowTarget {
                retain: rejected_target_should_retain(queued, revisions, key, !conflict),
                server_rev_id: revision_of(revisions, key).cloned(),
                table: key.0.to_owned(),
                local_document_id: key.1.to_owned(),
            })
            .collect(),
        projections,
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

/// The settled entries an applied verdict must return: one per declaration, in ordinal order,
/// and none at all for any other verdict. Each declaration must be an ordinal this mutation owns.
fn settled_in_order<'a, D, S>(
    envelope: &PushEnvelope,
    declared: &[D],
    settled: &'a [S],
    applied: bool,
    what: &str,
    declaration: impl Fn(&D) -> (&str, usize),
    ordinal: impl Fn(&S) -> usize,
) -> RemoteResult<&'a [S]> {
    for (expected, reference) in declared.iter().enumerate() {
        if declaration(reference) != (envelope.mutation_id.as_str(), expected) {
            return Err(RemoteError::Protocol(format!(
                "queued push {what} must be contiguous ordinals owned by the mutation"
            )));
        }
    }
    if !applied {
        if !settled.is_empty() {
            return Err(RemoteError::Protocol(format!(
                "a non-applied push settlement cannot contain hosted {what}"
            )));
        }
        return Ok(&[]);
    }
    if settled.len() != declared.len() {
        return Err(RemoteError::Protocol(format!(
            "applied push settlement {what} count does not match its declarations"
        )));
    }
    if settled
        .iter()
        .enumerate()
        .any(|(expected, entry)| ordinal(entry) != expected)
    {
        return Err(RemoteError::Protocol(format!(
            "applied push {what} must be returned once in ordinal order"
        )));
    }
    Ok(settled)
}

fn validate_insert_settlement(
    envelope: &PushEnvelope,
    response: &crate::push::PushResponse,
) -> RemoteResult<Vec<storage::RemoteIdMapping>> {
    if envelope.inserts.len() != envelope.id_allocations.len() {
        return Err(RemoteError::protocol(
            "queued push insert declarations do not match its local ID allocations",
        ));
    }
    for (ordinal, allocation) in envelope.id_allocations.iter().enumerate() {
        if allocation.is_empty() || envelope.id_allocations[..ordinal].contains(allocation) {
            return Err(RemoteError::protocol(
                "queued push contains an empty or duplicate local ID allocation",
            ));
        }
    }
    let settled = settled_in_order(
        envelope,
        &envelope.inserts,
        &response.inserts,
        response.outcome() == PushOutcome::Applied,
        "inserts",
        |insert| (insert.mutation_id.as_str(), insert.ordinal),
        |settled| settled.ordinal,
    )?;
    let mut mappings = Vec::with_capacity(settled.len());
    for (ordinal, settled) in settled.iter().enumerate() {
        if settled.table != envelope.inserts[ordinal].table || settled.id.is_empty() {
            return Err(RemoteError::protocol(
                "applied push inserts must match their declarations in ordinal order",
            ));
        }
        if response.inserts[..ordinal]
            .iter()
            .any(|prior| prior.table == settled.table && prior.id == settled.id)
        {
            return Err(RemoteError::protocol(
                "applied push contains a duplicate hosted insert ID",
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
    response: &crate::push::PushResponse,
) -> RemoteResult<Vec<(String, String)>> {
    if envelope.schedules.len() != envelope.local_schedule_ids.len() {
        return Err(RemoteError::protocol(
            "queued push schedule declarations do not match its local schedule IDs",
        ));
    }
    for (ordinal, local) in envelope.local_schedule_ids.iter().enumerate() {
        if envelope.local_schedule_ids[..ordinal].contains(local) {
            return Err(RemoteError::protocol(
                "queued push contains a duplicate local schedule ID",
            ));
        }
    }
    let settled = settled_in_order(
        envelope,
        &envelope.schedules,
        &response.schedules,
        response.outcome() == PushOutcome::Applied,
        "schedules",
        |reference| (reference.mutation_id.as_str(), reference.ordinal),
        |settled| settled.ordinal,
    )?;
    let mut mappings = Vec::with_capacity(settled.len());
    for (ordinal, settled) in settled.iter().enumerate() {
        if settled.id.is_empty()
            || response.schedules[..ordinal]
                .iter()
                .any(|prior| prior.id == settled.id)
        {
            return Err(RemoteError::protocol(
                "applied push contains an empty or duplicate hosted schedule ID",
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
    response: &crate::push::PushResponse,
) -> RemoteResult<()> {
    let settled = settled_in_order(
        envelope,
        &envelope.uploads,
        &response.uploads,
        response.outcome() == PushOutcome::Applied,
        "uploads",
        |reference| (reference.mutation_id.as_str(), reference.ordinal),
        |settled| settled.ordinal,
    )?;
    for (ordinal, settled) in settled.iter().enumerate() {
        if settled.url.is_empty()
            || response.uploads[..ordinal]
                .iter()
                .any(|prior| prior.url == settled.url)
        {
            return Err(RemoteError::protocol(
                "applied push contains an empty or duplicate hosted upload URL",
            ));
        }
    }
    Ok(())
}

#[must_use]
pub fn rejected_write_targets(envelope: &PushEnvelope) -> BTreeSet<(&str, &str)> {
    envelope
        .after_images
        .iter()
        .map(|candidate| (candidate.table.as_str(), candidate.row_id.as_str()))
        .chain(
            envelope
                .merge
                .iter()
                .map(|effect| (effect.table.as_str(), effect.row_id.as_str())),
        )
        .collect()
}

#[must_use]
pub fn rejected_target_should_retain(
    envelope: &PushEnvelope,
    revisions: &BTreeMap<(String, String), String>,
    key: (&str, &str),
    retain_rejected: bool,
) -> bool {
    retain_rejected
        || revision_of(revisions, key).is_some()
        || envelope
            .merge
            .iter()
            .any(|effect| (effect.table.as_str(), effect.row_id.as_str()) == key)
}

fn revision_of<'r>(
    revisions: &'r BTreeMap<(String, String), String>,
    key: (&str, &str),
) -> Option<&'r String> {
    revisions
        .iter()
        .find(|((table, id), _)| (table.as_str(), id.as_str()) == key)
        .map(|(_, revision)| revision)
}

/// The rows whose merge fields a rebased envelope witnessed.
fn rebased_rows(envelope: &PushEnvelope) -> Vec<(String, String)> {
    envelope
        .read_set
        .iter()
        .filter_map(|base| match base {
            crate::push::BaseVersion::Point {
                table, id, merge, ..
            } if !merge.is_empty() => Some((table.clone(), id.clone())),
            _ => None,
        })
        .collect()
}
