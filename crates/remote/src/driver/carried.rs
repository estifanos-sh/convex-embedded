//! docs/spec/mutations/admission.yaml, Carried; docs/spec/sync/peers.yaml, Return

use crate::store::Access::Partition;
use std::collections::{BTreeMap, VecDeque};

use storage::QueuedPush;
use storage::push::Push;
use value::Limits;

use super::dispatch::bind;
use super::ops::Waiter;
use super::session::Session;
use crate::fields::Spans;
use crate::json::Json;
use crate::link::wire::Replica;
use crate::push::{Batch, Hosted, PushEnvelope, ReplicaId};
use crate::sync::{FunctionResult, SerializedArgs};
use crate::{RemoteResult, RemoteTick, protocol};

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
    pub replica: [u8; 16],
    pub counter: u64,
    pub through: Option<u64>,
    pub rejected: bool,
}

/// docs/spec/sync/remote.yaml, Relayed
struct Decoded {
    verdicts: Vec<(String, i64)>,
    room: usize,
    trace: Hosted,
}

struct Call {
    author: [u8; 16],
    sent: Vec<Carry>,
}

/// docs/spec/sync/remote.yaml, Relayed
#[derive(Default)]
struct Taken {
    sent: Vec<Carry>,
    args: Option<SerializedArgs>,
    returned: Vec<Carry>,
}

#[derive(Default)]
pub(crate) struct Carries {
    queued: BTreeMap<[u8; 16], VecDeque<Carry>>,
    call: Option<Call>,
    /// docs/spec/sync/remote.yaml, Relayed
    room: Option<usize>,
    answers: Vec<CarriedAnswer>,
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

    /// docs/spec/sync/remote.yaml, Relayed
    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.call.is_some() || !session.open() {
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
                queued
                    .front()
                    .is_some_and(|first| low.is_none_or(|low| low > first.after))
            })
            .map(|(author, _)| *author)
        else {
            return Ok(());
        };
        let most = self
            .room
            .unwrap_or(Limits::ARRAY_ITEMS)
            .clamp(1, Limits::ARRAY_ITEMS);
        let queued = self.queued.entry(author).or_default();
        let taken = Self::take(session, (&epoch, low), queued, most)?;
        self.returned(&taken.returned);
        let Some(args) = taken.args else {
            return Ok(());
        };
        // docs/spec/storage/durability.md, Marker
        match session
            .store
            .step(Partition, |store| Ok(store.replica().arm()?))
        {
            Ok(Some(sends)) => session.effects.push(super::Effect::Mark { sends }),
            Ok(None) => {}
            Err(error) => {
                self.returned(&taken.sent);
                return Err(error);
            }
        }
        let sent = protocol::push_function()
            .and_then(|function| session.mutation_args(Waiter::Carry, function, args));
        if let Err(error) = sent {
            self.returned(&taken.sent);
            return Err(error);
        }
        self.call = Some(Call {
            author,
            sent: taken.sent,
        });
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Relayed
    fn take(
        session: &Session,
        (epoch, low): (&storage::Epoch, Option<i64>),
        queued: &mut VecDeque<Carry>,
        most: usize,
    ) -> RemoteResult<Taken> {
        let mut taken = Taken::default();
        let Some(replica) = queued.front().map(|first| first.replica) else {
            return Ok(taken);
        };
        let (Some(id), Some(origin)) = (
            ReplicaId::decode(replica.id),
            ReplicaId::decode(replica.root),
        ) else {
            taken.returned.extend(queued.drain(..));
            return Ok(taken);
        };
        let partition = session.store.partition()?;
        let runtime = &session.config.runtime;
        let batch = |records| Batch {
            carried: true,
            epoch,
            partition: Some(&partition),
            replica: &id,
            root: &origin,
            runtime,
            acked: None,
            retired: &[],
            held: None,
            asked: None,
            records,
            waited: None,
        };
        let frame = batch(Vec::new()).measure();
        let space = Limits::FUNCTION_ARGUMENT_BYTES.saturating_sub(frame);
        let mut used = 0;
        let mut entries: Vec<String> = Vec::new();
        while entries.len() < most {
            let Some(record) = queued.front().filter(|record| {
                record.replica == replica && low.is_none_or(|low| low > record.after)
            }) else {
                break;
            };
            let bound = session.store.step(Partition, |store| {
                let mut envelope = PushEnvelope::decode(
                    &store.fields(),
                    QueuedPush {
                        push: record.push.clone(),
                        reads: Vec::new(),
                        unfolded: Vec::new(),
                        frames: record.frames.clone(),
                        sealed: Vec::new(),
                    },
                )?;
                let bound = bind(store, &mut envelope)?;
                Ok((envelope, bound))
            });
            let Ok((mut envelope, true)) = bound else {
                taken.returned.extend(queued.drain(..));
                break;
            };
            if envelope.runtime.contract_id != runtime.contract_id {
                taken.returned.extend(queued.drain(..));
                break;
            }
            envelope.runtime.clone_from(runtime);
            let entry = envelope.pushed();
            let bytes = entry.measure();
            if used + bytes > space {
                if entries.is_empty() {
                    taken.returned.extend(queued.drain(..));
                }
                break;
            }
            let mut text = String::with_capacity(entry.size());
            entry.write(&mut text);
            used += bytes;
            entries.push(text);
            taken.sent.extend(queued.pop_front());
        }
        if !entries.is_empty() {
            let records = entries.iter().map(|entry| Json::Raw(entry)).collect();
            taken.args = Some(batch(records).args());
        }
        Ok(taken)
    }

    /// docs/spec/sync/status.yaml, Hosted
    pub(crate) fn answered(&mut self, result: &FunctionResult, tick: &mut RemoteTick) {
        let Some(Call { author, mut sent }) = self.call.take() else {
            return;
        };
        let answered = match result {
            FunctionResult::Value(value) => Self::decode(value.bytes(), &sent).ok(),
            FunctionResult::ErrorMessage(_) | FunctionResult::ConvexError(_) => None,
        };
        let Some(Decoded {
            verdicts,
            room,
            trace,
        }) = answered
        else {
            self.room = None;
            self.returned(&sent);
            return;
        };
        self.room = Some(room);
        tick.hosted.push(trace);
        let rest = sent.split_off(verdicts.len().min(sent.len()));
        for (record, (outcome, ready)) in sent.iter().zip(verdicts) {
            let counter = record.push.counter;
            let through = u64::try_from(ready).ok();
            let admitted = through.is_some_and(|through| through >= counter);
            self.answers.push(CarriedAnswer {
                replica: author,
                counter,
                through,
                rejected: admitted && matches!(outcome.as_str(), "rejected" | "limitExceeded"),
            });
        }
        let queued = self.queued.entry(author).or_default();
        for record in rest.into_iter().rev() {
            queued.push_front(record);
        }
    }

    /// docs/spec/sync/remote.yaml, Relayed
    fn returned(&mut self, records: &[Carry]) {
        self.answers
            .extend(records.iter().map(|record| CarriedAnswer {
                replica: record.replica.id,
                counter: record.push.counter,
                through: None,
                rejected: false,
            }));
    }

    /// docs/spec/sync/push.yaml, Answered
    fn decode(value: &[u8], sent: &[Carry]) -> RemoteResult<Decoded> {
        let batch = Spans::exact(value, "carried answer", &["answers", "room", "trace"])?;
        let room = batch.index("room")?;
        let trace = Hosted::decode(batch.required("trace")?)?;
        let answers = batch
            .array("answers")?
            .zip(sent)
            .map(|(answer, record)| {
                let answer = Spans::exact(
                    answer,
                    "carried record answer",
                    &["outcome", "readyThrough"],
                )?;
                let through = match answer.present("readyThrough") {
                    None => i64::try_from(record.push.counter).unwrap_or(i64::MAX),
                    Some(_) => answer.integer("readyThrough")?,
                };
                Ok((answer.string("outcome")?, through))
            })
            .collect::<RemoteResult<_>>()?;
        Ok(Decoded {
            verdicts: answers,
            room,
            trace,
        })
    }
}
