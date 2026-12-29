//! docs/spec/sync/push.yaml, Answered, Refused, Resent

use std::rc::Rc;

use crate::store::Access::Partition;
use storage::surface::{Changed as _, ChangedRow as _};

use storage::{
    Answered, CommitSeq, Failure, Record, Rejection, Unreleased, WIRE_ENDPOINT_PUSH, WriteOutcome,
};
use value::{QueryKey, Version};

use super::{Call, Flown, Lane, On, Pushes, Stop, Why, ids::filed, limit_or};
use crate::{
    RemoteError, RemoteMutationCause, RemoteMutationOutcome, RemoteMutationSettlement,
    RemoteResult, RemoteTick,
    driver::{
        dispatch::told, fielded::Verdicts, identity::function_result_error, link::Session,
        ops::Retry, reads::Reads,
    },
    held::{Answer, Code, Verdict},
    link::room::Principal,
    protocol,
    push::{Asked, Filed, RejectionCode, Spent, Thrown, Wrote},
    sync::{FunctionResult, Timestamp},
    tick::{ChangedRow, TickEvent},
};

/// docs/spec/sync/link.yaml, Ticked
struct About {
    ended: Vec<(String, String)>,
    framed: Option<Principal>,
}

impl About {
    fn read(store: &storage::Step<'_>, record: &Record) -> RemoteResult<Self> {
        let mut ended = Vec::with_capacity(record.push.after_images.len());
        for image in &record.push.after_images {
            let (table, row_id) = match image {
                storage::push::Image::Value { table, row_id, .. }
                | storage::push::Image::Deleted { table, row_id } => (table, row_id),
            };
            ended.push((table.clone(), filed(store, table, row_id)?));
        }
        let frames = store.writes().facts(record)?.frames;
        Ok(Self {
            ended,
            framed: frames
                .iter()
                .find_map(|frame| Principal::framed(&frame.room, &frame.header)),
        })
    }
}

struct End {
    committed_at: Option<i64>,
    refused: Option<(RejectionCode, RemoteMutationCause)>,
    mapped: Vec<Option<String>>,
}

impl Pushes {
    /// docs/spec/sync/push.yaml, Lost
    pub(crate) fn settle(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        let _dispatch = storage::Phase::enter("dispatch");
        let Lane::Sent { call, flown, .. } = &self.lane else {
            return Ok(());
        };
        let (call, flown) = (*call, Rc::clone(flown));
        let Some((result, at)) = flown.reply.get() else {
            return Ok(());
        };
        let reply = (result, *at);
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(flown.sent_at);
        tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
        self.lane = match call {
            Call::Write(seq) => self.wrote(session, reads, tick, (seq, &flown), reply),
            Call::Ask(why) => self.inquired(session, reads, tick, (why, &flown), reply),
        }?;
        Ok(())
    }

    /// docs/spec/sync/push.yaml, Answered
    fn wrote(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        (result, at): (&FunctionResult, Option<Timestamp>),
    ) -> RemoteResult<Lane> {
        self.retry = Retry::Clear;
        match result {
            FunctionResult::Value(value) => {
                let Wrote {
                    receipt,
                    seat,
                    landed,
                    ..
                } = Wrote::decode(value)?;
                let at = at.ok_or_else(|| {
                    RemoteError::protocol("a write's answer names no commit timestamp")
                })?;
                self.committed_at = Some(at);
                self.seat = seat.or_else(|| self.seat.take());
                let outcome = flown.applied(at, receipt);
                let landed = flown.localized(landed);
                self.settled(session, reads, tick, (seq, flown), outcome, &landed)?;
                Ok(Lane::Idle)
            }
            FunctionResult::ConvexError(thrown) if thrown.data.get("kind").is_some() => {
                let thrown = Thrown::decode(&thrown.data)?;
                self.thrown(session, reads, tick, (seq, flown), thrown)
            }
            failed => {
                self.untyped(session, tick, (seq, flown), failed)?;
                Ok(Lane::Idle)
            }
        }
    }

    /// docs/spec/sync/push.yaml, Refused, Resent
    fn thrown(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        thrown: Thrown,
    ) -> RemoteResult<Lane> {
        let next = match thrown {
            Thrown::Refused { failure } => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.refuse(session, seq, failure)?;
                Lane::Idle
            }
            Thrown::Spent {
                answer,
                ready_through,
            } => {
                self.spent(session, reads, tick, (seq, flown), (answer, ready_through))?;
                Lane::Idle
            }
            Thrown::Filed => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.suspect = None;
                self.reasked = Some(flown.counter);
                Lane::Idle
            }
            Thrown::Clock { clock } => {
                let counter = flown.counter;
                session.store.step(Partition, move |store| {
                    Ok(store.held().reclock(counter, clock)?)
                })?;
                self.not_run(session, tick, flown)?;
                Lane::Idle
            }
            Thrown::Reseal { reseal } => {
                let on = On::Reseal {
                    mutation: front_mutation(session)?,
                    named: reseal,
                };
                self.stand_down(session, tick, flown, (seq, on))?
            }
            Thrown::Rekey { removals } if removals.is_empty() => {
                self.unheard(session, tick, flown, Answer::Rekeyed)?;
                Lane::Idle
            }
            // docs/spec/sync/keys.yaml, Told
            Thrown::Rekey { removals } => {
                let mutation = front_mutation(session)?;
                let on = On::Told { mutation, removals };
                self.stand_down(session, tick, flown, (seq, on))?
            }
            Thrown::Moved => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.suspect = None;
                Lane::Stopped(Stop::Moved)
            }
            Thrown::Unbound => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.unbound(flown)
            }
        };
        Ok(next)
    }

    /// docs/spec/sync/link.yaml, Called
    fn stand_down(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        flown: &Flown,
        (seq, on): (CommitSeq, On),
    ) -> RemoteResult<Lane> {
        self.not_run(session, tick, flown)?;
        self.suspect = None;
        Ok(Lane::Waits { seq, on })
    }

    /// docs/spec/sync/link.yaml, Called
    fn not_run(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        flown: &Flown,
    ) -> RemoteResult<()> {
        let verdicts = vec![Verdict::NotRun; flown.held.unwrap_or(0)];
        let carried = flown.held.is_some();
        self.ran(session, tick, carried, self.ts(), verdicts, &[])
    }

    /// docs/spec/mutations/admission.yaml, Unbound
    fn unbound(&mut self, flown: &Flown) -> Lane {
        if flown.seated {
            self.seat = None;
            Lane::Idle
        } else {
            Lane::Stopped(Stop::Unbound)
        }
    }

    /// docs/spec/sync/push.yaml, Untyped, Resent, Refused
    fn untyped(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        failed: &FunctionResult,
    ) -> RemoteResult<()> {
        self.unheard(session, tick, flown, Answer::Kept)?;
        let message = match failed {
            FunctionResult::ErrorMessage(message) => message.clone(),
            thrown => {
                let error = function_result_error(WIRE_ENDPOINT_PUSH, thrown);
                if !matches!(error, RemoteError::Protocol(_)) {
                    return Err(error);
                }
                stated(thrown, &error)
            }
        };
        let reason = crate::tick::bounded_cause(&message);
        tick.push_error(format!("{WIRE_ENDPOINT_PUSH} failed: {reason}"));
        if self.suspect == Some(seq) {
            self.refuse(session, seq, limit_or(Rejection::Rejected, &reason))?;
        }
        self.suspect = Some(seq);
        Ok(())
    }

    /// docs/spec/mutations/admission.yaml, Resend, Asked
    fn spent(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        (answer, ready_through): (Spent, i64),
    ) -> RemoteResult<()> {
        match answer {
            Spent::Resent { at, filed } => {
                let outcome = match filed {
                    Filed::Applied(receipt) => flown.applied(at, *receipt),
                    Filed::Refused(failure) => WriteOutcome::Refused(failure),
                };
                self.settled(session, reads, tick, (seq, flown), outcome, &[])
            }
            // docs/spec/sync/reclaim.yaml, Reclaimed
            Spent::Acked | Spent::Reclaimed => {
                let outcome = WriteOutcome::Refused(limit_or(
                    Rejection::Reclaimed,
                    RejectionCode::Reclaimed.text(),
                ));
                self.settled(session, reads, tick, (seq, flown), outcome, &[])?;
                let through = u64::try_from(ready_through).unwrap_or(0);
                session.store.step(Partition, move |store| {
                    Ok(store.held().reclaimed(through)?)
                })
            }
            // docs/spec/mutations/admission.yaml, Gap
            Spent::Behind => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                if i64::try_from(flown.counter)
                    .is_ok_and(|counter| counter > ready_through.saturating_add(1))
                {
                    return Err(RemoteError::Epoch);
                }
                Ok(())
            }
            // docs/spec/sync/reclaim.yaml, Taken
            Spent::Taken => {
                self.unheard(session, tick, flown, Answer::Kept)?;
                self.taken = Some(self.taken.map_or(flown.counter, |at| at.min(flown.counter)));
                Ok(())
            }
        }
    }

    /// docs/spec/mutations/admission.yaml, Asked
    fn inquired(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (why, flown): (Why, &Flown),
        (result, at): (&FunctionResult, Option<Timestamp>),
    ) -> RemoteResult<Lane> {
        let value = match result {
            FunctionResult::Value(value) => value,
            failed => {
                return match why {
                    // docs/spec/sync/push.yaml, Untyped
                    Why::Seal => {
                        let error = function_result_error(protocol::ASK, failed);
                        tick.push_error(crate::tick::bounded_cause(&error.to_string()));
                        self.retry = Retry::Backoff;
                        Ok(Lane::Idle)
                    }
                    // docs/spec/sync/push.yaml, Resent
                    Why::File(seq) if self.suspect == Some(seq) => {
                        self.unheard(session, tick, flown, Answer::Kept)?;
                        Err(fatal(failed))
                    }
                    Why::File(seq) | Why::Receipt(seq) => {
                        self.untyped(session, tick, (seq, flown), failed)?;
                        Ok(Lane::Idle)
                    }
                };
            }
        };
        self.retry = Retry::Clear;
        self.committed_at = at.or(self.committed_at);
        let asked = Asked::decode(value)?;
        if asked.unbound {
            self.unheard(session, tick, flown, Answer::Kept)?;
            return Ok(self.unbound(flown));
        }
        Self::sealed(session, &flown.sealing)?;
        self.seat = asked.seat.or_else(|| self.seat.take());
        let (Why::File(seq) | Why::Receipt(seq)) = why else {
            return Ok(Lane::Idle);
        };
        let Some((answer, ready_through)) = asked.answers.into_iter().next() else {
            return Err(RemoteError::protocol("an ask answers none of its counters"));
        };
        self.reasked = None;
        if matches!(why, Why::Receipt(_)) && matches!(answer, Spent::Behind) {
            self.unasked = Some(flown.counter);
        }
        self.spent(session, reads, tick, (seq, flown), (answer, ready_through))?;
        if !asked.landed.is_empty() {
            let landed = flown.localized(asked.landed);
            self.ran(session, tick, true, self.ts(), Vec::new(), &landed)?;
        }
        Ok(Lane::Idle)
    }

    fn ts(&self) -> u64 {
        self.committed_at
            .map_or_default(|at| u64::try_from(at.nanos()).unwrap_or(0))
    }

    /// docs/spec/mutations/settlement.yaml, Atomic; docs/spec/sync/link.yaml, Ticked
    fn settled(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        outcome: WriteOutcome,
        landed: &[(String, value::Shared)],
    ) -> RemoteResult<()> {
        #[cfg(feature = "counters")]
        let _settle = storage::Phase::enter("settle");
        let committed = match flown.committed.get() {
            Some(&ts) => Some(ts),
            None => self.commit(session, reads, tick, (seq, flown), outcome)?,
        };
        let Some(ts) = committed else {
            return Ok(());
        };
        Self::sealed(session, &flown.sealing)?;
        if flown.held.is_some() {
            self.ran(session, tick, true, ts, Vec::new(), landed)?;
        } else {
            told(tick, self.held_heard(session)?);
        }
        #[cfg(feature = "counters")]
        crate::keyless(false);
        Ok(())
    }

    /// docs/spec/mutations/settlement.yaml, Atomic; docs/spec/sync/link.yaml, Ticked
    fn commit(
        &mut self,
        session: &mut Session,
        reads: &Reads,
        tick: &mut RemoteTick,
        (seq, flown): (CommitSeq, &Flown),
        outcome: WriteOutcome,
    ) -> RemoteResult<Option<u64>> {
        let mut data = None;
        let end = match &outcome {
            WriteOutcome::Applied { at, receipt } => End {
                committed_at: Some(at.nanos()),
                refused: None,
                mapped: receipt.ids.clone(),
            },
            WriteOutcome::Heard(failure) | WriteOutcome::Refused(failure) => {
                let code = match failure.rejection {
                    Rejection::Rejected => RejectionCode::Rejected,
                    Rejection::Inadmissible(refusal) => RejectionCode::Inadmissible(refusal),
                    Rejection::Reclaimed => RejectionCode::Reclaimed,
                };
                data = failure.data.clone().map(std::sync::Arc::new);
                End {
                    committed_at: self.committed_at.map(Timestamp::nanos),
                    refused: Some((code, cause(code, failure))),
                    mapped: Vec::new(),
                }
            }
        };
        let through = session
            .results_ts
            .filter(|_| !reads.holding())
            .map(|ts| Version::new(ts.nanos()));
        let fences = session.store.step(Partition, |store| {
            let fences = store.lifecycle().fences()?;
            Ok((fences.done, fences.begun))
        })?;
        let verdict = end.refused.as_ref().map_or(Verdict::Applied, |(code, _)| {
            Verdict::Refused(Code::decode(code.as_str()).unwrap_or(Code::Rejected))
        });
        let ts = end
            .committed_at
            .map_or_default(|at| u64::try_from(at).unwrap_or(0));
        let mut verdicts = self.verdicts(flown.held, ts, verdict, data);
        let now = session.clock;
        let settling = session.store.step(Partition, |store| {
            let writes = store.writes();
            let Some((front, Unreleased::Queued(record) | Unreleased::Refused { record, .. })) =
                writes.next()?
            else {
                return Ok(None);
            };
            if front != seq {
                return Ok(None);
            }
            let about = About::read(store, &record)?;
            let live = |query: QueryKey| reads.live(&session.base, query);
            let refused = |query: QueryKey| reads.refused(&session.base, query);
            let answered = through.map(|through| Answered {
                through,
                live: &live,
                refused: &refused,
                switches: &|_| false,
            });
            let (settled, written) = match verdicts.as_mut() {
                Some(verdicts) => writes.answer(seq, outcome, verdicts, answered.as_ref(), now)?,
                None => (
                    writes.settle(seq, outcome, answered.as_ref(), now)?,
                    storage::Written::default(),
                ),
            };
            Ok(Some((record, about, settled, written)))
        })?;
        let (verdicted, decided) = verdicts.map_or_default(Verdicts::taken);
        let Some((record, about, mut settled, written)) = settling else {
            self.unheard(session, tick, flown, Answer::Kept)?;
            return Ok(None);
        };
        self.concluded = Some(seq);
        if !flown.retired {
            self.answers.settled(fences, flown.counter);
        }
        self.resealed = None;
        self.reasked = None;
        self.decided(decided, std::mem::take(&mut settled.unkeyed));
        self.hidden.append(&mut settled.released.hidden);
        told(tick, (verdicted, written));
        let hosted_ms = session.clock.monotonic_ms().saturating_sub(flown.sent_at);
        report(
            session,
            tick,
            (seq, *record, about, settled),
            end,
            hosted_ms,
        );
        Ok(Some(*flown.committed.get_or_init(|| ts)))
    }
}

fn front_mutation(session: &Session) -> RemoteResult<String> {
    session.store.step(Partition, |store| {
        Ok(match store.writes().next()? {
            Some((_, Unreleased::Queued(record) | Unreleased::Refused { record, .. })) => {
                record.push.mutation_id.clone()
            }
            _ => String::new(),
        })
    })
}

/// docs/spec/sync/link.yaml, Ticked; docs/spec/sync/push.yaml, Settles
fn report(
    session: &mut Session,
    tick: &mut RemoteTick,
    (seq, record, about, settled): (CommitSeq, Record, About, storage::Settled),
    end: End,
    hosted_ms: u64,
) {
    // docs/spec/queries/watches.yaml, Stood
    if !settled.released.writes.is_empty() {
        session
            .out
            .push(crate::driver::Output::Landed(storage::page::Landed {
                released: settled.released.clone(),
                ..storage::page::Landed::default()
            }));
    }
    tick.rows_applied += settled.released.committed.len();
    for commit in &settled.released.committed {
        tick.committed(commit);
    }
    tick.events.extend(
        settled
            .landed
            .into_iter()
            .map(|(table, document_id)| TickEvent::Landed(storage::RowKey { table, document_id })),
    );
    for row in settled.changed.rows() {
        let (table, id) = row.name();
        tick.row(ChangedRow {
            table: table.to_owned(),
            id: id.to_owned(),
            fields: Vec::new(),
            deleted: row.op() == storage::RowChangeOp::Delete,
        });
    }
    // docs/spec/storage/ids.md, First
    for (table, id) in about.ended {
        tick.ended(&table, id);
    }
    for rejection in &settled.refused {
        tick.push_failed += 1;
        tick.push_error(Code::rejecting(*rejection).stated().to_owned());
    }
    let (outcome, cause) = match end.refused {
        None => {
            tick.push_accepted += 1;
            tick.pushed += 1;
            (RemoteMutationOutcome::Applied, None)
        }
        Some((code, cause)) => {
            tick.push_failed += 1;
            (RemoteMutationOutcome::Rejected(code), Some(cause))
        }
    };
    tick.revisions(settled.kept.iter().cloned(), crate::Retained::Archive);
    tick.revisions(settled.flipped.iter().cloned(), crate::Retained::Flip);
    let mut retained_revisions = settled.kept;
    retained_revisions.extend(settled.flipped);
    let rows = record.docs.len();
    let mapped = record
        .push
        .inserts
        .into_iter()
        .zip(end.mapped)
        .filter_map(|(insert, hosted)| Some((insert.table, insert.local_id, hosted?)))
        .collect();
    tick.settlement(RemoteMutationSettlement {
        mutation_id: record.push.mutation_id,
        committed_at: end.committed_at,
        commit_seq: seq.cast_signed(),
        function: record.push.function_name,
        outcome,
        cause,
        retained_revisions,
        hosted_ms,
        rows,
        mapped,
        framed: about.framed,
        rooms: settled.framed,
    });
}

/// docs/spec/errors/redaction.yaml, Redacted
fn cause(code: RejectionCode, failure: &Failure) -> RemoteMutationCause {
    let described = failure.data.as_ref().and_then(|data| {
        let value::Value::Object(fields) = data else {
            return None;
        };
        match (fields.get("code"), fields.get("message")) {
            (Some(value::Value::String(code)), Some(value::Value::String(message))) => {
                Some((code.as_str(), message.as_str()))
            }
            _ => None,
        }
    });
    match (&failure.reason, described) {
        (Some(_), Some((inner, message))) => RemoteMutationCause::new(Some(inner), message),
        (Some(reason), None) => RemoteMutationCause::new(Some(code.as_str()), reason),
        (None, _) => RemoteMutationCause::new(Some(code.as_str()), code.text()),
    }
}

/// docs/spec/sync/push.yaml, Untyped
fn stated(thrown: &FunctionResult, error: &RemoteError) -> String {
    let FunctionResult::ConvexError(thrown) = thrown else {
        return error.to_string();
    };
    let named = |field: &str| thrown.data.get(field).and_then(value::Value::as_str);
    match (named("code"), named("message")) {
        (Some(code), Some(message)) => format!("{code}: {message}"),
        (Some(text), None) | (None, Some(text)) => text.to_owned(),
        (None, None) => thrown.message.clone(),
    }
}

/// docs/spec/sync/push.yaml, Untyped
#[cold]
#[optimize(size)]
#[inline(never)]
fn fatal(failed: &FunctionResult) -> RemoteError {
    match function_result_error(WIRE_ENDPOINT_PUSH, failed) {
        RemoteError::Protocol(message) => RemoteError::fault(message),
        error => error,
    }
}
