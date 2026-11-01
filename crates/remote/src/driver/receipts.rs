//! docs/spec/fields/disclosure.yaml, Receipt

use std::collections::BTreeMap;

use sequence::{Entry, Failure};
use storage::{StorageError, WIRE_ENDPOINT_PULL};

use super::{
    feeds::Feeds,
    session::{function_result_error, Session},
};
use crate::{
    codec::Object,
    fields::Fields,
    protocol,
    push::{count, ReplicaId},
    sync::{FunctionResult, SubscriberId, Value},
    RemoteError, RemoteResult, RemoteTick,
};

struct Wait {
    counter: u64,
    asked: Option<SubscriberId>,
}

/// The device counter of each record the batch Head'ed in place of a merged one, with its refusal.
pub(crate) type Heads = Vec<(u64, Option<Failure>)>;

type Placed = (u64, Heads, f64);

#[derive(Default)]
pub(crate) struct Receipts {
    restored: Option<(String, ReplicaId)>,
    asking: BTreeMap<String, Wait>,
    placed: BTreeMap<String, Placed>,
}

impl Receipts {
    pub(crate) fn wait(
        &mut self,
        session: &mut Session,
        unfollowed: Vec<(String, u64)>,
    ) -> RemoteResult<()> {
        self.restore(session)?;
        if unfollowed.is_empty() {
            return Ok(());
        }
        let marks = unfollowed
            .iter()
            .map(|(reference, _)| (reference.clone(), true))
            .collect::<Vec<_>>();
        session
            .store
            .write(move |store| Ok(store.fields().placing(&marks)?))?;
        for (reference, counter) in unfollowed {
            self.placed.remove(&reference);
            if let Some(Wait {
                asked: Some(subscriber),
                ..
            }) = self.asking.insert(
                reference,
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
            .map(|(reference, counter)| {
                (
                    reference,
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
        for (reference, wait) in &self.asking {
            let Some(subscriber) = wait.asked else {
                continue;
            };
            let Some(result) = session.base.latest_results().get(&subscriber).cloned() else {
                continue;
            };
            let FunctionResult::Value(value) = result else {
                return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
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
                    answered.push((reference.clone(), heads));
                }
                Value::String(swept) if swept == "swept" => {
                    answered.push((reference.clone(), Vec::new()));
                }
                _ => {
                    return Err(RemoteError::protocol(
                        "embedded:pull answered a receipt that is neither placed nor swept",
                    ))
                }
            }
        }
        for (reference, heads) in answered {
            if let Some(wait) = self.asking.remove(&reference) {
                if let Some(subscriber) = wait.asked {
                    session.base.unsubscribe(subscriber);
                }
                self.placed.insert(reference, (wait.counter, heads, at));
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
        for (reference, wait) in &mut self.asking {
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
        through: Option<f64>,
    ) -> RemoteResult<Option<RemoteTick>> {
        let Some(through) = through else {
            return Ok(None);
        };
        let due = self
            .placed
            .iter()
            .filter(|(_, (_, _, at))| *at <= through)
            .map(|(reference, (counter, heads, _))| (reference.clone(), *counter, heads.clone()))
            .collect::<Vec<_>>();
        if due.is_empty() {
            return Ok(None);
        }
        for (reference, ..) in &due {
            self.placed.remove(reference);
        }
        let marks = due
            .iter()
            .map(|(reference, ..)| (reference.clone(), false))
            .collect::<Vec<_>>();
        session
            .store
            .write(move |store| Ok(store.fields().placing(&marks)?))?;
        feeds.let_go(session, due).map(Some)
    }
}
