//! docs/spec/mutations/admission.yaml, Carried; docs/spec/sync/peers.yaml, Return

use crate::store::Access::Partition;
use std::collections::{BTreeMap, VecDeque};

use storage::push::Push;
use value::Limits;

use super::dispatch::{Resolved, bind};
use super::ops::Waiter;
use super::session::Session;
use crate::RemoteResult;
use crate::config::RemoteFunction;
use crate::link::wire::Replica;
use crate::push::{Authored, Filed, PushEnvelope, ReplicaId, Spent, Thrown, Write, Wrote};
use crate::sync::{FunctionResult, SerializedArgs};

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

/// docs/spec/sync/push.yaml, Batch
struct Call {
    author: [u8; 16],
    sent: Carry,
}

/// docs/spec/sync/remote.yaml, Relayed
#[derive(Default)]
struct Taken {
    sent: Option<(Carry, RemoteFunction, SerializedArgs)>,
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

    /// docs/spec/sync/remote.yaml, Relayed
    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.call.is_some() || !session.open() || self.queued.is_empty() {
            return Ok(());
        }
        let Some(epoch) = session.epoch()? else {
            return Ok(());
        };
        let low = session.store.step(Partition, |store| {
            Ok(store.writes().next()?.map(|(seq, _)| seq.cast_signed()))
        })?;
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
        let called = session.mutation_args(Waiter::Carry, function, args);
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
        let bound = session.store.step(Partition, |store| {
            let facts = storage::Facts {
                frames: record.frames.clone(),
                ..storage::Facts::default()
            };
            let mut envelope = PushEnvelope::decode(record.push.clone(), Vec::new(), facts)?;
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
        let write = Write {
            epoch,
            push: Authored::Carried {
                partition: &partition,
                replica: &id,
                root: &origin,
            },
            record: &envelope,
            resealed: &[],
        };
        let args = write.args();
        if args.len() > Limits::FUNCTION_ARGUMENT_BYTES {
            taken.returned.extend(queued.drain(..));
            return Ok(taken);
        }
        let function = write.function()?;
        taken.sent = queued.pop_front().map(|sent| (sent, function, args));
        Ok(taken)
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) fn answered(&mut self, result: &FunctionResult) {
        let Some(Call { author, sent }) = self.call.take() else {
            return;
        };
        let counter = sent.push.counter;
        let (through, rejected) = Self::verdict(result, counter);
        let admitted = through.is_some_and(|through| through >= counter);
        self.answers.push(CarriedAnswer {
            replica: sent.replica.writer(),
            counter,
            through,
            rejected,
        });
        if !admitted || rejected {
            self.release(author);
        }
    }

    /// docs/spec/sync/push.yaml, Answered, Refused
    fn verdict(result: &FunctionResult, counter: u64) -> (Option<u64>, bool) {
        let admitted = |ready: i64| u64::try_from(ready).ok();
        match result {
            FunctionResult::Value(value) => match Wrote::decode(value) {
                Ok(wrote) => (wrote.ready_through.map_or(Some(counter), admitted), false),
                Err(_) => (None, false),
            },
            FunctionResult::ConvexError(thrown) => match Thrown::decode(&thrown.data) {
                Ok(Thrown::Refused { .. }) => (None, true),
                Ok(Thrown::Spent {
                    answer:
                        Spent::Resent {
                            filed: Filed::Applied(_),
                            ..
                        },
                    ready_through,
                }) => (admitted(ready_through), false),
                Ok(Thrown::Spent {
                    answer: Spent::Resent { .. },
                    ready_through,
                }) => (admitted(ready_through), true),
                _ => (None, false),
            },
            FunctionResult::ErrorMessage(_) => (None, false),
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
}
