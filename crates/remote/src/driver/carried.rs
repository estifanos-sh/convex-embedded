//! docs/spec/mutations/admission.yaml, Carried; docs/spec/sync/peers.yaml, Return

use crate::store::Access::Partition;
use std::collections::{BTreeMap, VecDeque};

use storage::QueuedPush;
use storage::push::Push;
use value::Limits;

use super::dispatch::{Resolved, answered, bind};
use super::ops::Waiter;
use super::session::Session;
use crate::fields::Spans;
use crate::json::Json;
use crate::link::wire::Replica;
use crate::push::{Hosted, PushCall, PushEnvelope, ReplicaId};
use crate::sync::{FunctionResult, Returned, SerializedArgs};
use crate::{RemoteError, RemoteResult, RemoteTick, protocol};

/// docs/spec/sync/peers.yaml, Carried
#[derive(Clone, Debug, PartialEq)]
pub struct Carry {
    pub replica: Replica,
    pub push: Push,
    pub frames: Vec<storage::room::Pushed>,
    pub after: i64,
}

/// docs/spec/mutations/admission.yaml, Resend
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarriedAnswer {
    pub replica: storage::Replica,
    pub counter: u64,
    pub through: Option<u64>,
    pub rejected: bool,
}

/// docs/spec/sync/remote.yaml, Relayed
struct Decoded {
    verdict: Option<(String, i64)>,
    trace: Hosted,
}

/// docs/spec/sync/push.yaml, Batch
struct Call {
    author: [u8; 16],
    sent: Carry,
}

/// docs/spec/sync/remote.yaml, Relayed
#[derive(Default)]
struct Taken {
    sent: Option<(Carry, String, SerializedArgs)>,
    returned: Vec<Carry>,
}

#[derive(Default)]
pub(crate) struct Carries {
    queued: BTreeMap<[u8; 16], VecDeque<Carry>>,
    call: Option<Call>,
    answers: Vec<CarriedAnswer>,
    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    visited: usize,
}

impl Carries {
    /// docs/spec/sync/remote.yaml, Relayed
    pub(crate) fn carry(&mut self, records: Vec<Carry>) -> bool {
        let moved = !records.is_empty();
        for record in records {
            self.queued
                .entry(record.replica.id)
                .or_default()
                .push_back(record);
        }
        moved
    }

    /// docs/spec/sync/remote.yaml, Relayed
    pub(crate) fn answers(&mut self) -> Vec<CarriedAnswer> {
        std::mem::take(&mut self.answers)
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) const fn visited(&self) -> usize {
        self.visited
    }

    /// docs/spec/sync/remote.yaml, Relayed
    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.call.is_some() || !session.open() || self.queued.is_empty() {
            return Ok(());
        }
        let Some(epoch) = session.epoch()? else {
            return Ok(());
        };
        let (low, _) = session
            .store
            .step(Partition, |store| Ok(store.remote().envelope().span()?))?;
        let Some(author) = self
            .queued
            .iter()
            .find(|(_, queued)| {
                #[cfg(feature = "counters")]
                {
                    self.visited += 1;
                }
                queued
                    .front()
                    .is_some_and(|first| low.is_none_or(|low| low > first.after))
            })
            .map(|(author, _)| *author)
        else {
            return Ok(());
        };
        let queued = self.queued.entry(author).or_default();
        let taken = Self::take(session, (&epoch, low), queued);
        if queued.is_empty() {
            self.queued.remove(&author);
        }
        let taken = taken?;
        self.returned(&taken.returned);
        let Some((sent, function, args)) = taken.sent else {
            return Ok(());
        };
        // docs/spec/storage/durability.md, Marker
        match session.store.step(Partition, |store| {
            let armed = store.replica().arm()?;
            if armed.is_some() {
                store.replica().fence()?;
            }
            Ok(armed)
        }) {
            Ok(Some(sends)) => session.effects.push(super::Effect::Mark { sends }),
            Ok(None) => {}
            Err(error) => {
                self.returned(std::slice::from_ref(&sent));
                return Err(error);
            }
        }
        // docs/spec/mutations/replay.yaml, Transport
        let called = protocol::run_function(&function)
            .and_then(|function| session.mutation_args(Waiter::Carry, function, args));
        if let Err(error) = called {
            self.returned(std::slice::from_ref(&sent));
            return Err(error);
        }
        self.call = Some(Call { author, sent });
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Relayed; docs/spec/sync/push.yaml, Batch
    fn take(
        session: &Session,
        (epoch, low): (&storage::Epoch, Option<i64>),
        queued: &mut VecDeque<Carry>,
    ) -> RemoteResult<Taken> {
        let mut taken = Taken::default();
        let Some(record) = queued
            .front()
            .filter(|record| low.is_none_or(|low| low > record.after))
        else {
            return Ok(taken);
        };
        let replica = record.replica;
        let (Some(id), Some(origin)) = (
            ReplicaId::decode(storage::Replica {
                id: replica.id,
                key: replica.key,
            }),
            ReplicaId::bare(replica.root),
        ) else {
            taken.returned.extend(queued.drain(..));
            return Ok(taken);
        };
        let partition = session.store.partition()?;
        let runtime = &session.config.runtime;
        let call = |records| PushCall {
            carried: true,
            epoch,
            partition: Some(&partition),
            replica: &id,
            root: &origin,
            runtime,
            acked: None,
            retired: &[],
            moved: None,
            held: None,
            asked: None,
            records,
            replayed: false,
        };
        let bound = session.store.step(Partition, |store| {
            let mut envelope = PushEnvelope::decode(
                &store.fields(),
                QueuedPush {
                    push: record.push.clone(),
                    reads: Vec::new(),
                    shown: Vec::new(),
                    unfolded: Vec::new(),
                    frames: record.frames.clone(),
                    sealed: Vec::new(),
                },
            )?;
            let bound = bind(&mut Resolved::new(store), &mut envelope)?;
            Ok((envelope, bound))
        });
        let Ok((mut envelope, true)) = bound else {
            taken.returned.extend(queued.drain(..));
            return Ok(taken);
        };
        if envelope.runtime.contract_id != runtime.contract_id {
            taken.returned.extend(queued.drain(..));
            return Ok(taken);
        }
        envelope.runtime.clone_from(runtime);
        let entry = envelope.pushed();
        let measured = entry.measure();
        let mut text = String::with_capacity(entry.size());
        entry.write(&mut text);
        let raw = || Json::Raw {
            text: &text,
            measured,
        };
        if call(vec![raw()]).measure() > Limits::FUNCTION_ARGUMENT_BYTES {
            taken.returned.extend(queued.drain(..));
            return Ok(taken);
        }
        let args = call(vec![raw()]).args();
        let function = envelope.function;
        taken.sent = queued.pop_front().map(|sent| (sent, function, args));
        Ok(taken)
    }

    /// docs/spec/sync/status.yaml, Hosted; docs/spec/sync/peers.yaml, Carried
    pub(crate) fn answered(&mut self, result: &FunctionResult, tick: &mut RemoteTick) {
        let Some(Call { author, sent }) = self.call.take() else {
            return;
        };
        let decoded = match result {
            FunctionResult::Value(value) => Self::decode(value.bytes(), &sent).ok(),
            // docs/spec/sync/push.yaml, Answered
            FunctionResult::ConvexError(thrown) => answered(thrown)
                .and_then(|answer| Self::decode(Returned::written(answer).bytes(), &sent).ok()),
            FunctionResult::ErrorMessage(_) => None,
        };
        let Some(Decoded { verdict, trace }) = decoded else {
            // docs/spec/sync/push.yaml, Refused
            let refused = matches!(
                result,
                FunctionResult::ConvexError(thrown) if thrown.data.get("embeddedFailed").is_some()
            );
            self.answers.push(CarriedAnswer {
                replica: sent.replica.writer(),
                counter: sent.push.counter,
                through: None,
                rejected: refused,
            });
            self.release(author);
            return;
        };
        tick.hosted.push(trace);
        let Some((outcome, ready)) = verdict else {
            self.queued.entry(author).or_default().push_front(sent);
            return;
        };
        let counter = sent.push.counter;
        let through = u64::try_from(ready).ok();
        let admitted = through.is_some_and(|through| through >= counter);
        self.answers.push(CarriedAnswer {
            replica: sent.replica.writer(),
            counter,
            through,
            rejected: admitted && matches!(outcome.as_str(), "rejected" | "limitExceeded"),
        });
        if !(admitted && matches!(outcome.as_str(), "merge" | "head" | "none")) {
            self.release(author);
        }
    }

    /// docs/spec/sync/peers.yaml, Carried
    fn release(&mut self, author: [u8; 16]) {
        if let Some(mut queued) = self.queued.remove(&author) {
            self.returned(queued.make_contiguous());
        }
    }

    /// docs/spec/sync/remote.yaml, Relayed
    fn returned(&mut self, records: &[Carry]) {
        self.answers
            .extend(records.iter().map(|record| CarriedAnswer {
                replica: record.replica.writer(),
                counter: record.push.counter,
                through: None,
                rejected: false,
            }));
    }

    /// docs/spec/sync/push.yaml, Answered, Batch
    fn decode(value: &[u8], sent: &Carry) -> RemoteResult<Decoded> {
        let push = Spans::exact(value, "carried answer", &["answers", "trace"])?;
        let trace = Hosted::decode(push.required("trace")?)?;
        let mut answers = push.array("answers")?;
        let verdict = answers
            .next()
            .map(|answer| {
                let answer = Spans::exact(
                    answer,
                    "carried record answer",
                    &["outcome", "readyThrough"],
                )?;
                let through = match answer.present("readyThrough") {
                    None => i64::try_from(sent.push.counter).unwrap_or(i64::MAX),
                    Some(_) => answer.integer("readyThrough")?,
                };
                Ok::<_, RemoteError>((answer.string("outcome")?, through))
            })
            .transpose()?;
        if answers.next().is_some() {
            return Err(RemoteError::protocol(
                "embedded:push answered more records than its carried call carried",
            ));
        }
        Ok(Decoded { verdict, trace })
    }
}
