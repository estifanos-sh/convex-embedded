//! docs/spec/fields/disclosure.yaml, Receipt

use std::collections::{BTreeMap, BTreeSet};

use sequence::{Entry, Failure};
use storage::{StorageError, WIRE_ENDPOINT_PULL};

use super::{
    feeds::Feeds,
    session::{contract_failure, Session},
};
use crate::{
    codec::Object,
    fields::Fields,
    protocol,
    push::{count, ReplicaId},
    sync::{FunctionResult, SubscriberId, Timestamp, Value},
    RemoteError, RemoteResult, RemoteTick,
};

struct Wait {
    counter: u64,
    asked: Option<SubscriberId>,
}

/// The device counter of each record the batch Head'ed in place of a merged one, with its refusal.
pub(crate) type Heads = Vec<(u64, Option<Failure>)>;

type Placed = (u64, Heads, Timestamp);

/// A field's reference, and whether it holds the record's write (docs/spec/fields/disclosure.yaml,
/// Follow): otherwise only the record's Head waits there.
type Key = (String, bool);

#[derive(Default)]
pub(crate) struct Receipts {
    restored: Option<(String, ReplicaId)>,
    asking: BTreeMap<Key, Wait>,
    placed: BTreeMap<Key, Placed>,
}

impl Receipts {
    pub(crate) fn wait(
        &mut self,
        session: &mut Session,
        unfollowed: Vec<(String, u64)>,
        headed: Vec<(String, u64)>,
    ) -> RemoteResult<()> {
        self.restore(session)?;
        if !unfollowed.is_empty() {
            let marks = unfollowed
                .iter()
                .map(|(reference, _)| (reference.clone(), true))
                .collect::<Vec<_>>();
            session
                .store
                .write(move |store| Ok(store.fields().placing(&marks)?))?;
        }
        let waits = unfollowed
            .into_iter()
            .map(|(reference, counter)| ((reference, true), counter))
            .chain(
                headed
                    .into_iter()
                    .map(|(reference, counter)| ((reference, false), counter)),
            );
        for (key, counter) in waits {
            self.placed.remove(&key);
            if let Some(Wait {
                asked: Some(subscriber),
                ..
            }) = self.asking.insert(
                key,
                Wait {
                    counter,
                    asked: None,
                },
            ) {
                session.base.unsubscribe(subscriber);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/disclosure.yaml, Follow
    pub(crate) fn headed(&self) -> usize {
        self.asking.keys().filter(|(_, held)| !held).count()
            + self.placed.keys().filter(|(_, held)| !held).count()
    }

    fn restore(&mut self, session: &mut Session) -> RemoteResult<()> {
        let replica = session.replica()?;
        let partition = session.store.read(|store| Ok(store.identity().key()))?;
        if self
            .restored
            .as_ref()
            .is_some_and(|(held, under)| *held == partition && *under == replica)
        {
            return Ok(());
        }
        for wait in std::mem::take(&mut self.asking).into_values() {
            if let Some(subscriber) = wait.asked {
                session.base.unsubscribe(subscriber);
            }
        }
        self.placed.clear();
        self.asking = session
            .store
            .read(|store| Ok(store.fields().receipts()?))?
            .into_iter()
            .map(|(reference, counter, held)| {
                (
                    (reference, held),
                    Wait {
                        counter,
                        asked: None,
                    },
                )
            })
            .collect();
        self.restored = Some((partition, replica));
        Ok(())
    }

    pub(crate) fn take(&mut self, session: &mut Session) -> RemoteResult<()> {
        let Some(at) = session.results_ts else {
            return Ok(());
        };
        if self.asking.values().all(|wait| wait.asked.is_none()) {
            return Ok(());
        }
        let base = session
            .store
            .read(|store| Ok(store.fields().replica()?.base))?;
        let mut answered = Vec::new();
        for (key, wait) in &self.asking {
            let Some(subscriber) = wait.asked else {
                continue;
            };
            let Some(result) = session.base.latest_results().get(&subscriber).cloned() else {
                continue;
            };
            let FunctionResult::Value(value) = result else {
                // docs/spec/sync/replication.yaml, Answers
                if let Some(error) = contract_failure(WIRE_ENDPOINT_PULL, &result) {
                    return Err(error);
                }
                continue;
            };
            match Fields::exact(value, "placed answer", &["placed"])?.required("placed")? {
                Value::Null => session.base.settle(subscriber),
                placed @ Value::Object(_) => {
                    let Value::Array(entries) =
                        Fields::exact(placed, "placement", &["heads"])?.required("heads")?
                    else {
                        return Err(RemoteError::protocol(
                            "embedded:pull receipt's Head entries are not an array",
                        ));
                    };
                    let heads = entries
                        .into_iter()
                        .map(|entry| Self::head(entry, base))
                        .collect::<RemoteResult<Heads>>()?;
                    answered.push((key.clone(), heads));
                }
                Value::String(swept) if swept == "swept" => {
                    answered.push((key.clone(), Vec::new()));
                }
                _ => {
                    return Err(RemoteError::protocol(
                        "embedded:pull answered a receipt that is neither placed nor swept",
                    ))
                }
            }
        }
        for (key, heads) in answered {
            if let Some(wait) = self.asking.remove(&key) {
                if let Some(subscriber) = wait.asked {
                    session.base.unsubscribe(subscriber);
                }
                self.placed.insert(key, (wait.counter, heads, at));
            }
        }
        Ok(())
    }

    /// A Head entry the receipt answered, as the record it was written for: its counter as the
    /// device keeps it, and its refusal.
    fn head(entry: Value, base: u64) -> RemoteResult<(u64, Option<Failure>)> {
        let Value::Bytes(bytes) = entry else {
            return Err(RemoteError::protocol(
                "embedded:pull receipt's Head entry is not bytes",
            ));
        };
        let entry = Entry::decode(&bytes).map_err(|refusal| {
            RemoteError::Protocol(format!("embedded:pull receipt's Head entry: {refusal}"))
        })?;
        let Some((_, counter)) = entry.head_of else {
            return Err(RemoteError::protocol(
                "embedded:pull receipt's Head entry names no record",
            ));
        };
        Ok((counter + base, entry.refused))
    }

    /// A placing record is answered, so its replica cannot rotate (docs/spec/sync/reclaim.yaml,
    /// Rotate) and the base read here is the one its push went under.
    pub(crate) fn ask(&mut self, session: &mut Session) -> RemoteResult<()> {
        if self.asking.values().all(|wait| wait.asked.is_some()) {
            return Ok(());
        }
        let replica = session.replica()?;
        let base = session
            .store
            .read(|store| Ok(store.fields().replica()?.base))?;
        for ((reference, _), wait) in &mut self.asking {
            if wait.asked.is_some() {
                continue;
            }
            let counter = wait.counter.checked_sub(base).ok_or_else(|| {
                StorageError::Invariant(format!(
                    "a placing record of {reference} below its replica's base"
                ))
            })?;
            let args = Object::default()
                .text("kind", "placed")
                .value("runtime", session.config.runtime.value())
                .text("replicaId", replica.as_str())
                .text("field", reference)
                .value("counter", count(counter))
                .request();
            wait.asked = Some(
                session
                    .base
                    .subscribe(protocol::pull_function()?.into_udf_path(), args),
            );
        }
        Ok(())
    }

    pub(crate) fn release(
        &mut self,
        session: &mut Session,
        feeds: &mut Feeds,
        through: Option<Timestamp>,
    ) -> RemoteResult<Option<RemoteTick>> {
        let Some(through) = through else {
            return Ok(None);
        };
        let due = self
            .placed
            .iter()
            .filter(|(_, (_, _, at))| *at <= through)
            .map(|(key, (counter, heads, _))| (key.clone(), *counter, heads.clone()))
            .collect::<Vec<_>>();
        if due.is_empty() {
            return Ok(None);
        }
        for (key, ..) in &due {
            self.placed.remove(key);
        }
        let (due, headed): (Vec<_>, Vec<_>) = due.into_iter().partition(|((_, held), ..)| *held);
        let mut tick = RemoteTick::default();
        let mut drained = BTreeSet::new();
        for ((reference, _), counter, _) in headed {
            let name = reference.clone();
            let placed = session
                .store
                .write(move |store| Ok(store.fields().headed(&name, counter)?))?;
            if let Some(place) = placed {
                tick.fields([place]);
                drained.insert(reference);
            }
        }
        tick.merge(feeds.drain(session, &drained)?);
        let due = due
            .into_iter()
            .map(|((reference, _), counter, heads)| (reference, counter, heads))
            .collect::<Vec<_>>();
        if due.is_empty() {
            return Ok(Some(tick));
        }
        let marks = due
            .iter()
            .map(|(reference, ..)| (reference.clone(), false))
            .collect::<Vec<_>>();
        session
            .store
            .write(move |store| Ok(store.fields().placing(&marks)?))?;
        tick.merge(feeds.let_go(session, due)?);
        Ok(Some(tick))
    }
}
