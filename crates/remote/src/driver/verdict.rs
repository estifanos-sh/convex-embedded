//! Adopting a hosted push verdict: validation of the settlement against the queued envelope, and the local write it becomes.

use std::collections::BTreeSet;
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

/// A hosted verdict checked against the durable queue front and bound to local addresses.
struct Validated {
    queued: PushEnvelope,
    envelope: Arc<PushEnvelope>,
    response: PushResponse,
    ids: Vec<storage::RemoteIdMapping>,
    dropped: Vec<storage::RemoteRowTarget>,
    schedules: Vec<storage::RemoteScheduleMapping>,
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
    let (ids, dropped) = validate_insert_settlement(&queued, &response)?;
    let schedules = validate_schedule_settlement(&queued, &response)?
        .into_iter()
        .map(|(local_id, server_id)| storage::RemoteScheduleMapping {
            local_id,
            server_id,
        })
        .collect();
    validate_upload_settlement(&queued, &response)?;
    let projections = if response.outcome() == PushOutcome::Rebase {
        Vec::new()
    } else {
        authoritative_projections(store, &queued, &response, now_ms, committed_at)?
    };
    Ok(Validated {
        queued,
        envelope,
        response,
        ids,
        dropped,
        schedules,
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
            dropped,
            schedules,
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
            PushOutcome::Applied => {
                let (merge, refused) = applied_merge_writes(&queued, &envelope, &response)?;
                storage::RemoteSettlementOutcome::Applied {
                    ids,
                    dropped,
                    schedules,
                    projections,
                    merge,
                    refused,
                    committed_at,
                }
            }
            PushOutcome::Rejected => {
                if !response.merge.is_empty() {
                    return Err(RemoteError::protocol(
                        "non-applied settlement carried merge acknowledgements",
                    ));
                }
                let crate::push::PushVerdict::Rejected(code) = response.verdict else {
                    unreachable!("a rejected outcome is a rejected verdict")
                };
                rejected_outcome(&queued, code.rejection(), projections)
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

/// The rows an applied or rejected settlement names, each bound to the local row it replaces.
/// A row the deployment's run wrote that this device holds no row of is left to row sync.
pub fn authoritative_projections(
    store: &EmbeddedStore,
    queued: &PushEnvelope,
    response: &crate::push::PushResponse,
    now_ms: i64,
    committed_at: Option<f64>,
) -> RemoteResult<Vec<AuthoritativeRow>> {
    let mut projections = Vec::with_capacity(response.authoritative.len());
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
        let Some(local_id) = local_id_for_authoritative(store, queued, response, table, server_id)?
        else {
            continue;
        };
        let row = fields
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| {
                RemoteError::Protocol(format!("authoritative row JSON encode failed: {error}"))
            })?;
        projections.push(AuthoritativeRow {
            table: table.clone(),
            local_document_id: Some(local_id),
            plain_hash: plain_hash.clone(),
            server_document_id: server_id.clone(),
            projection_hash: codec::sha256_value(fields.unwrap_or(&serde_json::Value::Null))?,
            current_root_id: None,
            current_node_id: None,
            row,
            logical_clock: committed_at,
            received_time: now_ms,
        });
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

/// The local row an authoritative row replaces: one the push inserted or wrote, or one the device
/// holds under the hosted id; `None` when the device holds no row of it.
pub fn local_id_for_authoritative(
    store: &EmbeddedStore,
    queued: &PushEnvelope,
    response: &crate::push::PushResponse,
    table: &str,
    server_id: &str,
) -> RemoteResult<Option<String>> {
    if let Some(local_id) = authoritative_insert_local_id(queued, response, table, server_id)? {
        return Ok(Some(local_id));
    }
    if let Some(local_id) = after_image_local_id(store, queued, table, server_id)? {
        return Ok(Some(local_id));
    }
    let Some(local_id) = store.id().local().read(table, server_id)? else {
        return Ok(None);
    };
    Ok(store
        .remote()
        .doc()
        .read(table, &local_id)?
        .map(|_| local_id))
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

/// The merge writes an applied settlement acknowledges, each checked against the envelope that
/// was sent and the one that is queued.
/// The groups an applied settlement admitted, and the effect id of each it did not. The run wins,
/// so the acknowledgements are the envelope's effects in order with those the run did not take
/// left out: each left out is a group the deployment never admitted, which the device keeps
/// refused.
fn applied_merge_writes(
    queued: &PushEnvelope,
    prepared: &PushEnvelope,
    response: &PushResponse,
) -> RemoteResult<(Vec<storage::MergeRemoteWrite>, Vec<String>)> {
    if prepared.merge.len() != queued.merge.len() {
        return Err(RemoteError::protocol(
            "applied settlement merge acknowledgements do not match the envelope",
        ));
    }
    let mut acknowledged = response.merge.iter().peekable();
    let mut admitted = Vec::with_capacity(response.merge.len());
    let mut refused = Vec::new();
    for (prepared, local) in prepared.merge.iter().zip(&queued.merge) {
        if prepared.table != local.table
            || prepared.field != local.field
            || prepared.kind != local.kind
            || prepared.payload != local.payload
            || prepared.effect_id != local.effect_id
            || prepared.hash != local.hash
        {
            return Err(RemoteError::protocol(
                "applied settlement merge acknowledgement changed identity",
            ));
        }
        let Some(settled) = acknowledged.next_if(|settled| settled.effect_id == prepared.effect_id)
        else {
            refused.push(local.effect_id.clone());
            continue;
        };
        if settled.table != prepared.table
            || settled.row_id != prepared.row_id
            || settled.field != prepared.field
            || settled.kind != prepared.kind
            || settled.hash != prepared.hash
        {
            return Err(RemoteError::protocol(
                "applied settlement merge acknowledgement changed identity",
            ));
        }
        admitted.push(storage::MergeRemoteWrite {
            table: local.table.clone(),
            id: local.row_id.clone(),
            field: local.field.clone(),
            kind: local.kind,
            effect_id: local.effect_id.clone(),
            payload: prepared.payload.clone(),
            hash: prepared.hash.clone(),
        });
    }
    if acknowledged.next().is_some() {
        return Err(RemoteError::protocol(
            "applied settlement merge acknowledgements do not match the envelope",
        ));
    }
    Ok((admitted, refused))
}

fn rejected_outcome(
    queued: &PushEnvelope,
    rejection: storage::Rejection,
    projections: Vec<AuthoritativeRow>,
) -> storage::RemoteSettlementOutcome {
    storage::RemoteSettlementOutcome::Rejected {
        rejection,
        schedules: queued.local_schedule_ids.clone(),
        targets: rejected_write_targets(queued)
            .into_iter()
            .map(|key| storage::RemoteRowTarget {
                retain: true,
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

/// The deployment's run wins on inserts: an applied settlement names, by the device's ordinal and
/// in ascending order, each insert the run made a row for, and the device binds each to its hosted
/// id. Every insert it leaves out names a row the run did not make, which the device drops.
fn validate_insert_settlement(
    envelope: &PushEnvelope,
    response: &crate::push::PushResponse,
) -> RemoteResult<(Vec<storage::RemoteIdMapping>, Vec<storage::RemoteRowTarget>)> {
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
    for (expected, reference) in envelope.inserts.iter().enumerate() {
        if reference.mutation_id != envelope.mutation_id || reference.ordinal != expected {
            return Err(RemoteError::protocol(
                "queued push inserts must be contiguous ordinals owned by the mutation",
            ));
        }
    }
    if response.outcome() != PushOutcome::Applied {
        if !response.inserts.is_empty() {
            return Err(RemoteError::protocol(
                "a non-applied push settlement cannot contain hosted inserts",
            ));
        }
        return Ok((Vec::new(), Vec::new()));
    }
    let mut mappings = Vec::with_capacity(response.inserts.len());
    let mut taken = vec![false; envelope.inserts.len()];
    let mut previous = None;
    for (index, settled) in response.inserts.iter().enumerate() {
        let declared = envelope.inserts.get(settled.ordinal);
        if previous.is_some_and(|previous| settled.ordinal <= previous)
            || declared.is_none_or(|declared| declared.table != settled.table)
            || settled.id.is_empty()
        {
            return Err(RemoteError::protocol(
                "applied push inserts must name declared ordinals in ascending order",
            ));
        }
        if response.inserts[..index]
            .iter()
            .any(|prior| prior.table == settled.table && prior.id == settled.id)
        {
            return Err(RemoteError::protocol(
                "applied push contains a duplicate hosted insert ID",
            ));
        }
        previous = Some(settled.ordinal);
        taken[settled.ordinal] = true;
        mappings.push(storage::RemoteIdMapping {
            table: settled.table.clone(),
            server_document_id: settled.id.clone(),
            local_document_id: envelope.id_allocations[settled.ordinal].clone(),
        });
    }
    let dropped = envelope
        .inserts
        .iter()
        .zip(&envelope.id_allocations)
        .zip(taken)
        .filter(|(_, taken)| !taken)
        .map(|((declared, local), _)| storage::RemoteRowTarget {
            table: declared.table.clone(),
            local_document_id: local.clone(),
            retain: false,
        })
        .collect();
    Ok((mappings, dropped))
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

/// The rows whose merge fields a rebased envelope witnessed.
fn rebased_rows(envelope: &PushEnvelope) -> Vec<(String, String)> {
    envelope
        .read_set
        .iter()
        .filter(|read| !read.merge.is_empty())
        .map(|read| (read.table.clone(), read.id.clone()))
        .collect()
}
