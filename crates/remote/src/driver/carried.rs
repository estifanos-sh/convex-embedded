//! docs/spec/mutations/admission.yaml, Carried: the records of another replica of this device's
//! principal that the core's session released to push (docs/spec/sync/peers.yaml, Return), sent
//! as carried batches under this device's partition. One call is on the wire at a time; the
//! records released while it is take the next, each author's in counter order, so a carried run
//! goes in the plain path's batches. Each wait ends on the call's answer, which the base client
//! sends again over a reconnect as it does any mutation.

use std::collections::{BTreeMap, VecDeque};

use storage::push::Push;
use storage::{QueuedPush, Turn};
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

/// A record the session released to push for its author, `author`'s record `push` framed as
/// `frame`, as the replica `replica`, with the room frames its author signed in its commit as the
/// rooms hold them (docs/spec/sync/peers.yaml, Carried).
#[derive(Clone, Debug, PartialEq)]
pub struct Carry {
    pub author: u32,
    pub frame: Turn,
    pub replica: Replica,
    pub push: Push,
    pub frames: Vec<storage::room::Pushed>,
}

impl Carry {
    /// docs/spec/sync/peers.yaml, Stamp: the frame its replica's record `counter` took, which
    /// counts past this record's frame as the replica's counters count past its push.
    fn framed(&self, counter: u64) -> Turn {
        Turn::new(
            self.frame.draw,
            self.frame
                .counter
                .saturating_sub(self.push.counter)
                .saturating_add(counter),
        )
    }
}

/// How the deployment answered one carried record, `counter` its frame: `through` the frame
/// its replica is admitted through when it answered one, the record `rejected` when its verdict
/// spent the counter without its writes. One its author already pushed is answered from its receipt
/// (docs/spec/mutations/admission.yaml, Resend), or `acked` or `reclaimed` once that receipt is
/// retired or the claim is another's, and is admitted, writing nothing. A record admitted through
/// nothing at or past its dot is returned, its author pushing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarriedAnswer {
    pub author: u32,
    pub counter: Turn,
    pub through: Option<Turn>,
    pub rejected: bool,
}

/// A carried batch's answer, decoded: each record's outcome and `readyThrough`, the room its
/// transaction held past them, and its trace.
struct Decoded {
    verdicts: Vec<(String, i64)>,
    room: usize,
    trace: Hosted,
}

struct Call {
    author: u32,
    sent: Vec<Carry>,
}

/// What one turn took off an author's queue: the records sent, the call's arguments
/// and those returned unpushed.
#[derive(Default)]
struct Taken {
    sent: Vec<Carry>,
    args: Option<SerializedArgs>,
    returned: Vec<Carry>,
}

#[derive(Default)]
pub(crate) struct Carries {
    queued: BTreeMap<u32, VecDeque<Carry>>,
    call: Option<Call>,
    /// The records the last answer's transaction had room for past it.
    room: Option<usize>,
    answers: Vec<CarriedAnswer>,
}

impl Carries {
    /// Takes the records the session released since the last turn; answers whether any came.
    pub(crate) fn carry(&mut self, records: Vec<Carry>) -> bool {
        let moved = !records.is_empty();
        for record in records {
            self.queued
                .entry(record.author)
                .or_default()
                .push_back(record);
        }
        moved
    }

    /// Every answer since the core last took them.
    pub(crate) fn answers(&mut self) -> Vec<CarriedAnswer> {
        std::mem::take(&mut self.answers)
    }

    /// Sends the next author's queued records as one carried batch, once no call is on the wire
    /// and the session knows the epoch its store replicated.
    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.call.is_some() || !session.open() {
            return Ok(());
        }
        let Some(epoch) = session.epoch()? else {
            return Ok(());
        };
        let Some(author) = self
            .queued
            .iter()
            .find(|(_, queued)| !queued.is_empty())
            .map(|(author, _)| *author)
        else {
            return Ok(());
        };
        let most = self
            .room
            .unwrap_or(Limits::ARRAY_ITEMS)
            .clamp(1, Limits::ARRAY_ITEMS);
        let queued = self.queued.entry(author).or_default();
        let taken = Self::take(session, &epoch, queued, most)?;
        self.returned(&taken.returned);
        let Some(args) = taken.args else {
            return Ok(());
        };
        // docs/spec/storage/durability.md, Marker
        if let Err(error) = session.store.read(|store| Ok(store.replica().arm()?)) {
            self.returned(&taken.sent);
            return Err(error);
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

    /// The front of one author's queue as a carried batch of at most `most` records within the
    /// argument limit, in counter order: the first record the store cannot bind, or that names
    /// another contract, goes back with every one behind it, which would answer out of order.
    fn take(
        session: &Session,
        epoch: &storage::Epoch,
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
            low: None,
            from: None,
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
            let Some(record) = queued.front().filter(|record| record.replica == replica) else {
                break;
            };
            let bound = session.store.read(|store| {
                let mut envelope = PushEnvelope::decode(
                    &store.fields(),
                    QueuedPush {
                        push: record.push.clone(),
                        reads: Vec::new(),
                        unfolded: Vec::new(),
                        frames: record.frames.clone(),
                        swaps: Vec::new(),
                    },
                )?;
                let bound = bind(store, &mut envelope)?;
                envelope.chain = store.session().chain(record.author, record.frame)?;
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

    /// The deployment answered the call on the wire: each record it answered is admitted through
    /// its `readyThrough` or returned, and those its transaction had no room for go first in the
    /// next call, its trace told to `tick` (docs/spec/sync/status.yaml, Hosted). A call it failed
    /// returns every record.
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
            let counter = record.frame;
            let through = u64::try_from(ready).ok().map(|ready| record.framed(ready));
            let admitted = through.is_some_and(|through| through >= counter);
            self.answers.push(CarriedAnswer {
                author,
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

    /// Each record of `records` returned to its author unpushed.
    fn returned(&mut self, records: &[Carry]) {
        self.answers
            .extend(records.iter().map(|record| CarriedAnswer {
                author: record.author,
                counter: record.frame,
                through: None,
                rejected: false,
            }));
    }

    /// A carried batch's answer: each record of `sent`'s outcome and `readyThrough`, absent where
    /// it is the record's own counter (docs/spec/sync/push.yaml, Answered), the room its
    /// transaction held past them, and its trace.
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
