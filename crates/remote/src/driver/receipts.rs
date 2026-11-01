//! docs/spec/fields/disclosure.yaml, Receipt

use std::collections::BTreeMap;

use sequence::{Entry, Failure};
use storage::WIRE_ENDPOINT_PULL;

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

#[derive(Clone)]
pub(crate) struct Headed(pub Option<Failure>);

type Placed = (u64, Option<Headed>, f64);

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
                placement @ Value::Object(_) => {
                    let mut placement = Fields::exact(placement, "placement", &["seq", "head"])?;
                    placement.count("seq")?;
                    let head = match placement.present("head") {
                        None => None,
                        Some(Value::Bytes(bytes)) => Some(Headed(
                            Entry::decode(&bytes)
                                .map_err(|refusal| {
                                    RemoteError::Protocol(format!(
                                        "embedded:pull receipt's Head entry: {refusal}"
                                    ))
                                })?
                                .refused,
                        )),
                        Some(_) => {
                            return Err(RemoteError::protocol(
                                "embedded:pull receipt's Head entry is not bytes",
                            ))
                        }
                    };
                    answered.push((reference.clone(), head));
                }
                Value::String(swept) if swept == "swept" => {
                    answered.push((reference.clone(), None));
                }
                _ => {
                    return Err(RemoteError::protocol(
                        "embedded:pull answered a receipt that is neither a seq nor swept",
                    ))
                }
            }
        }
        for (reference, head) in answered {
            if let Some(wait) = self.asking.remove(&reference) {
                if let Some(subscriber) = wait.asked {
                    session.base.unsubscribe(subscriber);
                }
                self.placed.insert(reference, (wait.counter, head, at));
            }
        }
        Ok(())
    }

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
            let args = Object::default()
                .text("kind", "placed")
                .value("runtime", session.config.runtime.value())
                .text("replicaId", replica.as_str())
                .text("field", reference)
                .value("counter", count(wait.counter.saturating_sub(base)))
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
            .map(|(reference, (counter, head, _))| (reference.clone(), *counter, head.clone()))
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
