//! docs/spec/sync/remote.yaml, Settled

use crate::store::Access::Partition;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use storage::{AuthoritativeRow, Locus};

use super::{
    dispatch::{filed, filing, hosted_id_of, named},
    outcome::Verdict,
    session::Session,
};
use crate::{
    RemoteError, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteResult, RemoteTick,
    held::Code,
    push::{AuthoritativeChange, PushEnvelope, RecordAnswer, RejectionCode},
    sync::{Timestamp, Value},
};

/// docs/spec/fields/merge.yaml, Assigned
type Wrote = (RemoteTick, storage::Written, Vec<(String, i64)>);

/// docs/spec/sync/remote.yaml, Settled
pub(super) struct Settlement<'a> {
    pub envelope: &'a PushEnvelope,
    pub answer: &'a RecordAnswer,
    pub settled: Result<Verdict, RejectionCode>,
    pub hosted_ms: u64,
    pub committed_at: Option<Timestamp>,
}

impl Settlement<'_> {
    /// docs/spec/fields/log.yaml, Prepared
    pub(super) fn write(
        &self,
        session: &Session,
        verdicts: Option<&mut dyn storage::RemoteVerdicts>,
    ) -> RemoteResult<Wrote> {
        #[cfg(feature = "counters")]
        let _settle = storage::Phase::enter("settle");
        let now = session.clock.now_ms();
        let answer = self.answer;
        let observed = session.observed();
        let mut tick = RemoteTick::default();
        let (settled, answered) = session.store.step(Partition, |store| {
            let queued = self.envelope;
            let projections =
                authoritative_projections(store, queued, answer, now, self.committed_at)?;
            let (outcome, rows) = match self.settled {
                Ok(verdict) => {
                    let (ids, dropped) = inserts(queued, answer)?;
                    uploads(queued, answer)?;
                    let outcome = storage::RemoteSettlementOutcome::Applied {
                        ids,
                        dropped,
                        schedules: schedules(queued, answer)?,
                        projections,
                        revisions: std::sync::Arc::clone(&answer.revisions),
                        committed_at: self.committed_at.map(i64::from),
                    };
                    let rows = storage::SettledRows::Stamped {
                        stamp: answer.stamp.unwrap_or(0),
                        refused: answer.refused.clone(),
                        archives: verdict != Verdict::Merge,
                    };
                    (outcome, rows)
                }
                Err(code) => {
                    if !answer.inserts.is_empty()
                        || !answer.schedules.is_empty()
                        || !answer.uploads.is_empty()
                    {
                        return Err(RemoteError::protocol(
                            "a refused record's answer carries what its run did",
                        ));
                    }
                    let rows = storage::SettledRows::Refused {
                        data: answer.data.as_ref().map(std::sync::Arc::clone),
                        reclaimed: code == RejectionCode::Reclaimed,
                    };
                    let outcome = rejected(store, queued, code.rejection(), projections)?;
                    (outcome, rows)
                }
            };
            #[cfg(feature = "counters")]
            let _store = storage::Phase::enter("store settle");
            let (mut settled, answered) =
                settle(store, queued, (now, observed), (outcome, rows), verdicts)?;
            tick.projected(&mut settled.projection, false);
            respelled(&mut tick, &settled.refused);
            ended(store, queued, &mut tick)?;
            Ok((settled, answered))
        })?;
        let cause = self.answer.reason.as_deref().map(|reason| {
            match self.answer.data.as_deref().and_then(described) {
                Some((inner, message)) => RemoteMutationCause::new(Some(inner), message),
                None => {
                    RemoteMutationCause::new(self.settled.err().map(RejectionCode::as_str), reason)
                }
            }
        });
        let cause = cause.or_else(|| {
            self.settled
                .err()
                .map(|code| RemoteMutationCause::new(Some(code.as_str()), code.text()))
        });
        if let Some(cause) = &cause {
            tick.push_error(cause.describe());
        }
        let (outcome, mapped) = match self.settled {
            Ok(_) => {
                tick.push_accepted += 1;
                tick.pushed += 1;
                (RemoteMutationOutcome::Applied, self.mapped())
            }
            Err(code) => {
                tick.push_failed += 1;
                (RemoteMutationOutcome::Rejected(code), Vec::new())
            }
        };
        let mut retained_revisions = settled.projection.reroots;
        tick.revisions(retained_revisions.iter().cloned(), crate::Retained::Archive);
        tick.revisions(settled.flipped.iter().cloned(), crate::Retained::Flip);
        retained_revisions.extend(settled.flipped);
        tick.settlement(RemoteMutationSettlement {
            mutation_id: self.envelope.mutation_id.clone(),
            function: self.envelope.function.clone(),
            outcome,
            cause,
            retained_revisions,
            hosted_ms: self.hosted_ms,
            rows: self.answer.rows(),
            mapped,
            framed: framed(self.envelope),
            rooms: rooms(self.envelope),
        });
        Ok((tick, answered, settled.unkeyed))
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn mapped(&self) -> Vec<(String, String, String)> {
        self.answer
            .inserts
            .iter()
            .filter_map(|settled| {
                let local = self.envelope.id_allocations.get(settled.ordinal)?;
                Some((settled.table.clone(), local.clone(), settled.id.clone()))
            })
            .collect()
    }
}

/// docs/spec/sync/remote.yaml, Settled
fn settle(
    store: &storage::Step<'_>,
    queued: &PushEnvelope,
    (now_ms, observed): (i64, Option<i64>),
    (outcome, rows): (storage::RemoteSettlementOutcome<'_>, storage::SettledRows),
    verdicts: Option<&mut dyn storage::RemoteVerdicts>,
) -> Result<(storage::RemoteSettlementWriteResult, storage::Written), storage::StorageError> {
    let write = storage::RemoteSettlementWrite {
        mutation_id: &queued.mutation_id,
        expected_commit_seq: queued.commit_seq,
        now_ms,
        outcome,
        rows: Some(rows),
        observed,
    };
    let settlement = store.remote().settlement();
    match verdicts {
        Some(verdicts) => settlement.answer(&write, verdicts),
        None => Ok((settlement.write(&write)?, storage::Written::default())),
    }
}

/// docs/spec/fields/merge.yaml, Assigned
fn respelled(tick: &mut RemoteTick, refused: &[storage::Rejection]) {
    for rejection in refused {
        tick.push_failed += 1;
        tick.push_error(Code::rejecting(*rejection).stated().to_owned());
    }
}

/// docs/spec/storage/ids.md, Behind
fn ended(
    store: &storage::Step<'_>,
    queued: &PushEnvelope,
    tick: &mut RemoteTick,
) -> RemoteResult<()> {
    for (table, row_id) in &queued.local_images {
        tick.ended(table, filed(store, table, row_id)?);
    }
    Ok(())
}

/// docs/spec/storage/ids.md, Behind; docs/spec/sync/pages.yaml, Rejected
fn rejected<'a>(
    store: &storage::Step<'_>,
    queued: &'a PushEnvelope,
    rejection: storage::Rejection,
    projections: Vec<AuthoritativeRow>,
) -> RemoteResult<storage::RemoteSettlementOutcome<'a>> {
    let mut targets = BTreeSet::new();
    for (table, row_id) in &queued.local_images {
        targets.insert((table.as_str(), filed(store, table, row_id)?));
    }
    Ok(storage::RemoteSettlementOutcome::Rejected {
        rejection,
        schedules: queued.local_schedule_ids.clone(),
        targets: targets
            .into_iter()
            .map(|(table, local_document_id)| storage::RemoteRowTarget {
                retain: true,
                table,
                local_document_id: Cow::Owned(local_document_id),
            })
            .collect(),
        projections,
    })
}

/// docs/spec/fields/lineage.yaml, Inline
fn lineaged(row: value::Shared) -> RemoteResult<value::Shared> {
    let refs = Value::decode(row.bytes()).ok().and_then(|row| {
        match row
            .get("embedded")
            .and_then(|embedded| embedded.get("refs"))
        {
            Some(Value::Object(refs)) => Some(refs.clone()),
            _ => None,
        }
    });
    match refs {
        None => Ok(row),
        Some(refs) => crate::pull::referenced(&row, refs).ok_or_else(|| {
            RemoteError::protocol("an answered row's lineages name no reference it holds")
        }),
    }
}

/// docs/spec/sync/remote.yaml, Settled
fn authoritative_projections(
    store: &storage::Step<'_>,
    queued: &PushEnvelope,
    answer: &RecordAnswer,
    now_ms: i64,
    committed_at: Option<Timestamp>,
) -> RemoteResult<Vec<AuthoritativeRow>> {
    let mut projections = Vec::with_capacity(answer.rows());
    if answer.rows() == 0 {
        return Ok(projections);
    }
    let rows = Rows::new(store, queued, answer)?;
    let minted = Minted {
        store,
        own: &rows.minted,
    };
    let same = answer
        .same
        .iter()
        .flat_map(Clone::clone)
        .map(|at| Cow::Owned(AuthoritativeChange::Same { at, fields: None }));
    for change in answer.authoritative.iter().map(Cow::Borrowed).chain(same) {
        let change = change.as_ref();
        let (table, server_id) = addressed(store, queued, &rows, change)?;
        let Some(local_id) = rows.local_id(store, queued, table, &server_id)? else {
            continue;
        };
        let (row, plain_hash) = answered(queued, &rows, change, &minted)?;
        projections.push(AuthoritativeRow {
            table: table.to_owned(),
            local_document_id: Some(local_id),
            plain_hash,
            server_document_id: server_id.into_owned(),
            row,
            logical_clock: committed_at.map(i64::from),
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

/// docs/spec/storage/ids.md, Behind
fn addressed<'a>(
    store: &storage::Step<'_>,
    queued: &'a PushEnvelope,
    rows: &Rows<'a>,
    change: &'a AuthoritativeChange,
) -> RemoteResult<(&'a str, Cow<'a, str>)> {
    match change {
        AuthoritativeChange::Whole {
            table,
            row_id,
            fields,
        } => match fields {
            Some(fields) if !object(fields) => {
                Err(RemoteError::protocol("an answered row is not an object"))
            }
            _ => Ok((table, Cow::Borrowed(row_id.as_str()))),
        },
        AuthoritativeChange::Same { at, fields } => {
            let Some(wrote) = queued.rows.get(*at) else {
                return Err(RemoteError::protocol(
                    "an answer names a row its record did not write",
                ));
            };
            match (&wrote.value, fields) {
                (None, _) | (Some(Value::Object(_)), None) => {}
                (Some(Value::Object(_)), Some(fields)) if object(fields) => {}
                (Some(Value::Object(_)), Some(_)) => {
                    return Err(RemoteError::protocol(
                        "an answered row's fields are not an object",
                    ));
                }
                (Some(_), _) => {
                    return Err(RemoteError::protocol("a written row is not an object"));
                }
            }
            let inserted = rows
                .minted
                .get(wrote.row_id.as_str())
                .filter(|(table, _)| *table == wrote.table);
            let hosted = match inserted {
                Some((_, hosted)) => Cow::Borrowed(*hosted),
                None => hosted_id_of(store, &wrote.table, &wrote.key)?
                    .map_or(Cow::Borrowed(wrote.key.as_str()), Cow::Owned),
            };
            Ok((&wrote.table, hosted))
        }
    }
}

/// docs/spec/sync/remote.yaml, Settled
fn object(fields: &value::Shared) -> bool {
    fields.bytes().first() == Some(&value::Tag::OBJECT)
}

/// docs/spec/sync/push.yaml, Answered
fn answered(
    queued: &PushEnvelope,
    rows: &Rows<'_>,
    change: &AuthoritativeChange,
    minted: &Minted<'_>,
) -> RemoteResult<(Option<value::Shared>, String)> {
    match change {
        AuthoritativeChange::Whole {
            table,
            row_id,
            fields,
        } => {
            let def = minted.store.table(table)?;
            let collaborative: Vec<&str> = def
                .merge_fields
                .iter()
                .map(|field| field.field.as_str())
                .collect();
            let entries = fields
                .as_ref()
                .map(|fields| value::Entries::new(fields.bytes()))
                .transpose()
                .map_err(|_| RemoteError::protocol("an answered row is not an object"))?;
            let plain = AuthoritativeRow::plain_encoded(entries, &collaborative);
            let created = rows
                .inserted
                .get(&(table.as_str(), row_id.as_str()))
                .and_then(|ordinal| queued.id_allocations.get(*ordinal))
                .and_then(|local| rows.images.get(&(table.as_str(), local.as_str())))
                .and_then(|at| queued.rows.get(*at))
                .map(|wrote| Value::Float64(wrote.creation_time).encode());
            let row = fields
                .as_ref()
                .map(|fields| match &created {
                    Some(created) => {
                        fields.patched(&mut [("_id", None), ("_creationTime", Some(created))])
                    }
                    None => fields.patched(&mut [("_id", None)]),
                })
                .transpose()
                .map_err(|_| RemoteError::protocol("an answered row is not an object"))?
                .map(value::Shared::new)
                .map(lineaged)
                .transpose()?;
            Ok((row, plain))
        }
        AuthoritativeChange::Same { at, fields } => {
            let Some(wrote) = queued.rows.get(*at) else {
                return Err(RemoteError::protocol(
                    "an answer names a row its record did not write",
                ));
            };
            let mut plain = None;
            let row = match &wrote.value {
                None => None,
                Some(Value::Object(held)) => {
                    let mut row = held.clone();
                    if bound(&mut row, minted)? {
                        plain = Some(AuthoritativeRow::plain(Some(&row), &[]));
                    }
                    row.insert("_creationTime", Value::Float64(wrote.creation_time));
                    if let Some(collaborative) = fields {
                        let entries = value::Entries::new(collaborative.bytes()).map_err(|_| {
                            RemoteError::protocol("an answered row's fields are not an object")
                        })?;
                        for (name, bytes) in entries {
                            let value = Value::decode(bytes).map_err(|_| {
                                RemoteError::protocol("an answered row's field is not a value")
                            })?;
                            row.insert(name, value);
                        }
                    }
                    Some(value::Shared::from(&Value::Object(row)))
                }
                Some(_) => return Err(RemoteError::protocol("a written row is not an object")),
            };
            let plain = plain.unwrap_or_else(|| wrote.plain.clone());
            Ok((row, plain))
        }
    }
}

/// docs/spec/sync/remote.yaml, Settled
struct Minted<'a> {
    store: &'a storage::Step<'a>,
    own: &'a BTreeMap<&'a str, (&'a str, &'a str)>,
}

impl Minted<'_> {
    fn hosted(&self, text: &str) -> RemoteResult<Option<String>> {
        if let Some((_, hosted)) = self.own.get(text) {
            return Ok(Some((*hosted).to_owned()));
        }
        Ok(named(self.store, text)?.and_then(Locus::hosted))
    }
}

/// docs/spec/sync/push.yaml, Answered
fn bound(row: &mut value::Object, minted: &Minted<'_>) -> RemoteResult<bool> {
    let mut renamed = Vec::new();
    let mut any = false;
    for (name, field) in row.iter_mut() {
        any |= bound_value(field, minted)?;
        if let Some(hosted) = minted.hosted(name)? {
            renamed.push((name.to_owned(), hosted));
        }
    }
    for (from, to) in renamed {
        if let Some(field) = row.remove(&from) {
            row.insert(to, field);
            any = true;
        }
    }
    Ok(any)
}

fn bound_value(value: &mut Value, minted: &Minted<'_>) -> RemoteResult<bool> {
    Ok(match value {
        Value::String(text) => match minted.hosted(text)? {
            Some(hosted) => {
                *text = hosted;
                true
            }
            None => false,
        },
        Value::Array(items) => {
            let mut any = false;
            for item in items {
                any |= bound_value(item, minted)?;
            }
            any
        }
        Value::Object(fields) => bound(fields, minted)?,
        _ => false,
    })
}

/// docs/spec/storage/ids.md, Behind
struct Rows<'a> {
    inserted: BTreeMap<(&'a str, &'a str), usize>,
    written: BTreeMap<String, (&'a str, Cow<'a, str>)>,
    /// docs/spec/sync/remote.yaml, Settled
    minted: BTreeMap<&'a str, (&'a str, &'a str)>,
    /// docs/spec/sync/remote.yaml, Settled
    images: BTreeMap<(&'a str, &'a str), usize>,
}

impl<'a> Rows<'a> {
    fn new(
        store: &storage::Step<'_>,
        queued: &'a PushEnvelope,
        answer: &'a RecordAnswer,
    ) -> RemoteResult<Self> {
        let inserted = answer
            .inserts
            .iter()
            .map(|insert| ((insert.table.as_str(), insert.id.as_str()), insert.ordinal))
            .collect();
        let mut written = BTreeMap::new();
        // docs/spec/mutations/settlement.yaml, Written
        for (table, row_id) in &queued.local_images {
            let (local, hosted) = match filing(store, table, row_id)? {
                Some(filing) => {
                    let moved = filing.id() != row_id;
                    let hosted = filing.hosted();
                    let local = match (&hosted, moved) {
                        (Some(hosted), true) => Cow::Owned(hosted.clone()),
                        _ => Cow::Borrowed(row_id.as_str()),
                    };
                    (local, hosted)
                }
                None => (
                    Cow::Borrowed(row_id.as_str()),
                    matches!(
                        value::RowId::decode(row_id),
                        Some(value::RowId::Hosted { .. })
                    )
                    .then(|| row_id.clone()),
                ),
            };
            if let Some(hosted) = hosted {
                written.entry(hosted).or_insert((table.as_str(), local));
            }
        }
        let minted = answer
            .inserts
            .iter()
            .filter_map(|insert| {
                let local = queued.id_allocations.get(insert.ordinal)?;
                Some((local.as_str(), (insert.table.as_str(), insert.id.as_str())))
            })
            .collect();
        let mut images = BTreeMap::new();
        if answer
            .authoritative
            .iter()
            .any(|change| matches!(change, AuthoritativeChange::Whole { .. }))
        {
            for (at, wrote) in queued.rows.iter().enumerate() {
                images
                    .entry((wrote.table.as_str(), wrote.row_id.as_str()))
                    .or_insert(at);
            }
        }
        Ok(Self {
            inserted,
            written,
            minted,
            images,
        })
    }

    /// docs/spec/sync/remote.yaml, Settled
    fn local_id(
        &self,
        store: &storage::Step<'_>,
        queued: &PushEnvelope,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<Option<String>> {
        if let Some(ordinal) = self.inserted.get(&(table, server_id)) {
            return queued
                .id_allocations
                .get(*ordinal)
                .cloned()
                .map(Some)
                .ok_or_else(|| {
                    RemoteError::protocol("authoritative insert has no matching local allocation")
                });
        }
        if let Some((_, row_id)) = self
            .written
            .get(server_id)
            .filter(|(written, _)| *written == table)
        {
            return Ok(Some(row_id.as_ref().to_owned()));
        }
        let Some(local_id) = value::RowId::decode(server_id)
            .map(|id| store.id().local().read(table, id))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        Ok(store
            .remote()
            .doc()
            .read(table, &local_id)?
            .map(|_| local_id))
    }
}

/// docs/spec/errors/redaction.yaml, Redacted
fn described(data: &value::Value) -> Option<(&str, &str)> {
    let value::Value::Object(fields) = data else {
        return None;
    };
    match (fields.get("code"), fields.get("message")) {
        (Some(value::Value::String(code)), Some(value::Value::String(message))) => {
            Some((code.as_str(), message.as_str()))
        }
        _ => None,
    }
}

/// docs/spec/sync/remote.yaml, Settled
fn inserts<'a>(
    envelope: &'a PushEnvelope,
    answer: &RecordAnswer,
) -> RemoteResult<(Vec<storage::RemoteIdMap>, Vec<storage::RemoteRowTarget<'a>>)> {
    let mut allocated = BTreeSet::new();
    for allocation in &envelope.id_allocations {
        if allocation.is_empty() || !allocated.insert(allocation) {
            return Err(RemoteError::protocol(
                "queued push contains an empty or duplicate local ID allocation",
            ));
        }
    }
    let mut mappings = Vec::with_capacity(answer.inserts.len());
    let mut dropped = Vec::new();
    let mut previous = None;
    let mut hosted = BTreeSet::new();
    for settled in &answer.inserts {
        let declared = envelope.inserts.get(settled.ordinal);
        if previous.is_some_and(|previous| settled.ordinal <= previous)
            || declared.is_none_or(|declared| declared.table != settled.table)
            || settled.id.is_empty()
        {
            return Err(RemoteError::protocol(
                "applied push inserts must name declared ordinals in ascending order",
            ));
        }
        if !hosted.insert((&settled.table, &settled.id)) {
            return Err(RemoteError::protocol(
                "applied push contains a duplicate hosted insert ID",
            ));
        }
        let from = previous.map_or_default(|previous| previous + 1);
        dropped.extend(
            envelope
                .inserts
                .iter()
                .take(settled.ordinal)
                .skip(from)
                .map(unmade),
        );
        previous = Some(settled.ordinal);
        mappings.push(storage::RemoteIdMap {
            table: settled.table.clone(),
            server_document_id: settled.id.clone(),
            local_document_id: envelope.id_allocations[settled.ordinal].clone(),
        });
    }
    let from = previous.map_or_default(|previous| previous + 1);
    dropped.extend(envelope.inserts.iter().skip(from).map(unmade));
    Ok((mappings, dropped))
}

/// docs/spec/sync/remote.yaml, Settled
fn unmade(declared: &crate::push::InsertRef) -> storage::RemoteRowTarget<'_> {
    storage::RemoteRowTarget {
        table: &declared.table,
        local_document_id: Cow::Borrowed(&declared.local_id),
        retain: false,
    }
}

/// docs/spec/sync/remote.yaml, Settled
fn schedules(
    envelope: &PushEnvelope,
    answer: &RecordAnswer,
) -> RemoteResult<Vec<storage::RemoteScheduleMap>> {
    in_order(
        envelope.local_schedule_ids.len(),
        answer.schedules.iter().map(|settled| settled.ordinal),
        "schedules",
    )?;
    let mut hosted = BTreeSet::new();
    envelope
        .local_schedule_ids
        .iter()
        .zip(&answer.schedules)
        .map(|(local, settled)| {
            if settled.id.is_empty() || !hosted.insert(&settled.id) {
                return Err(RemoteError::protocol(
                    "applied push contains an empty or duplicate hosted schedule ID",
                ));
            }
            Ok(storage::RemoteScheduleMap {
                local_id: local.clone(),
                server_id: settled.id.clone(),
            })
        })
        .collect()
}

/// docs/spec/sync/peers.yaml, Released
fn framed(envelope: &PushEnvelope) -> Option<crate::link::room::Principal> {
    envelope
        .frames
        .iter()
        .find_map(|frame| crate::link::room::Principal::framed(&frame.room, &frame.header))
}

/// docs/spec/sync/peers.yaml, Released
fn rooms(envelope: &PushEnvelope) -> Vec<String> {
    envelope
        .frames
        .iter()
        .map(|frame| frame.room.clone())
        .collect()
}

fn uploads(envelope: &PushEnvelope, answer: &RecordAnswer) -> RemoteResult<()> {
    in_order(
        envelope.uploads,
        answer.uploads.iter().map(|settled| settled.ordinal),
        "uploads",
    )?;
    let mut urls = BTreeSet::new();
    if answer
        .uploads
        .iter()
        .any(|settled| settled.url.is_empty() || !urls.insert(&settled.url))
    {
        return Err(RemoteError::protocol(
            "applied push contains an empty or duplicate hosted upload URL",
        ));
    }
    Ok(())
}

/// docs/spec/sync/remote.yaml, Settled
fn in_order(
    declared: usize,
    settled: impl ExactSizeIterator<Item = usize>,
    what: &str,
) -> RemoteResult<()> {
    let count = settled.len();
    if count != declared || settled.enumerate().any(|(at, ordinal)| at != ordinal) {
        return Err(RemoteError::Protocol(format!(
            "applied push {what} must be returned once in ordinal order"
        )));
    }
    Ok(())
}
