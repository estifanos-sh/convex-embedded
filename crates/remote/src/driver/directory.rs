//! docs/spec/sync/peers.yaml, Members, Homes

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet};

use storage::{Member, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};
use value::{Digest, Hex};

use crate::codec::Object;
use crate::sync::{FunctionResult, QueryId, SubscriberId, Value};
use crate::tick::RemoteTick;
use crate::{RemoteError, RemoteResult, protocol};

use super::ops::Waiter;
use super::session::{Session, function_result_error};

/// docs/spec/sync/remote.yaml, Listed
#[derive(Clone, PartialEq, Eq)]
pub struct Card {
    pub principal: String,
    pub key: [u8; 32],
    pub proof: [u8; 64],
    /// docs/spec/sync/seal.yaml, Published
    pub published: Box<[u8]>,
    /// docs/spec/sync/peers.yaml, Admitted
    pub added: Option<Digest>,
}

/// docs/spec/sync/peers.yaml, Homes
#[derive(Clone, PartialEq, Eq)]
pub struct Home {
    pub root: String,
    pub keys: Vec<[u8; 32]>,
}

/// docs/spec/sync/remote.yaml, Listed
struct Housed {
    keys: Vec<[u8; 32]>,
    id: SubscriberId,
}

#[derive(Default)]
pub(crate) struct Directory {
    listing: Option<Card>,
    watch: Option<Watch>,
    /// docs/spec/sync/remote.yaml, Listed
    asked: BTreeMap<String, Vec<[u8; 32]>>,
    unhoused: BTreeSet<String>,
    homes: BTreeMap<String, Housed>,
    /// docs/spec/sync/link.yaml, Results
    queries: BTreeMap<QueryId, String>,
    seen: u64,
    again: BTreeSet<String>,
    publish: Publish,
    /// docs/spec/sync/remote.yaml, Listed
    home: Option<String>,
    /// docs/spec/sync/remote.yaml, Listed
    moved: bool,
}

/// docs/spec/sync/remote.yaml, Listed
#[derive(Default)]
enum Publish {
    #[default]
    Idle,
    Sent {
        card: Card,
        home: Option<String>,
    },
    Refused {
        home: Option<String>,
    },
}

impl Directory {
    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) fn list(&mut self, listing: Option<&Card>) -> bool {
        if self.listing.as_ref() == listing {
            return false;
        }
        if self.listing.is_some() != listing.is_some() {
            self.unhoused.extend(self.asked.keys().cloned());
        }
        self.listing = listing.cloned();
        if matches!(self.publish, Publish::Refused { .. }) {
            self.publish = Publish::Idle;
        }
        if let Some(watch) = &mut self.watch {
            watch.taken = None;
        }
        true
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) fn home(&mut self, asked: Vec<Home>) -> bool {
        let mut moved = false;
        for Home { root, keys } in asked {
            let held = if keys.is_empty() {
                self.asked.remove(&root)
            } else {
                self.asked.insert(root.clone(), keys)
            };
            if held.as_ref() != self.asked.get(&root) {
                self.unhoused.insert(root);
                moved = true;
            }
        }
        moved
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) const fn moved(&mut self) -> bool {
        std::mem::replace(&mut self.moved, false)
    }

    pub(crate) fn turn(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        self.house(session)?;
        let Some(listing) = &self.listing else {
            if let Some(watch) = self.watch.take() {
                session.base.unsubscribe(watch.id);
            }
            return Ok(());
        };
        let Some(watch) = &mut self.watch else {
            self.watch = Some(Watch::asked(session, Reach::Fresh)?);
            return session.need();
        };
        let stamp = session.base.latest_results().stamp(&watch.id);
        if stamp.is_none() || stamp == watch.taken {
            return Ok(());
        }
        watch.taken = stamp;
        let answer = match session.base.latest_results().get(&watch.id) {
            None => return Ok(()),
            Some(result @ FunctionResult::Value(_)) => Answer::decode(Some(result)),
            Some(failed) => {
                tick.notice(function_result_error(WIRE_ENDPOINT_PULL, failed).cause());
                return Ok(());
            }
        };
        let Some(answer) = answer else {
            tick.notice(RemoteError::protocol("a directory answer the device cannot read").cause());
            return Ok(());
        };
        let asked = watch.reach.through();
        if let Some(Named { principal, .. }) = &answer.named
            && watch
                .reach
                .principal()
                .is_some_and(|reached| reached != principal)
        {
            // docs/spec/sync/peers.yaml, Members
            session.base.unsubscribe(watch.id);
            self.watch = Some(Watch::asked(session, Reach::Fresh)?);
            return session.need();
        }
        if !answer.reaches(asked) {
            // docs/spec/sync/peers.yaml, Members
            tick.notice(RemoteError::protocol("a directory page that reaches no change").cause());
            return Ok(());
        }
        self.moved |= session.store.step(Partition, |store| {
            Ok(store.book().relayed(&answer.relays)?)
        })?;
        let Some(Named {
            principal,
            through,
            done,
        }) = answer.named.clone()
        else {
            return Ok(());
        };
        let (reach, moved) = std::mem::replace(&mut watch.reach, Reach::Fresh).fold(
            session,
            &principal,
            (through, done),
            &answer,
        )?;
        self.moved |= moved;
        let synced = done && matches!(reach, Reach::Synced { .. });
        if asked == Some(through) {
            watch.reach = reach;
        } else {
            session.base.unsubscribe(watch.id);
            self.watch = Some(Watch::asked(session, reach)?);
            session.need()?;
        }
        self.home = answer.relays.first().cloned();
        let home = self.home.as_ref();
        if matches!(&self.publish, Publish::Refused { home: refused } if refused.as_ref() != home) {
            self.publish = Publish::Idle;
        }
        if !synced || !matches!(self.publish, Publish::Idle) || principal != listing.principal {
            return Ok(());
        }
        let listed = session.store.step(Partition, |store| {
            Ok(store.book().member(&principal, &listing.key)?)
        })?;
        if listed.is_some_and(|member| member.relay.as_ref() == home) {
            return Ok(());
        }
        let mut row = Object::default()
            .text("kind", "directory")
            .text("contract", &session.config.runtime.contract_id)
            .text("replicaId", session.replica()?.as_str())
            .value("key", Value::Bytes(listing.key.to_vec()))
            .value("proof", Value::Bytes(listing.proof.to_vec()))
            .value("published", Value::Bytes(listing.published.to_vec()));
        if let Some(relay) = home {
            row = row.text("relay", relay);
        }
        session.mutation(Waiter::Directory, protocol::push_function()?, row.request())?;
        self.publish = Publish::Sent {
            card: listing.clone(),
            home: home.cloned(),
        };
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Homes
    fn house(&mut self, session: &mut Session) -> RemoteResult<()> {
        while let Some(root) = self.unhoused.pop_first() {
            let keys = self.asked.get(&root).filter(|_| self.listing.is_some());
            if self.homes.get(&root).map(|housed| &housed.keys) == keys {
                continue;
            }
            if let Some(housed) = self.homes.remove(&root) {
                self.queries.remove(&housed.id.query());
                session.base.unsubscribe(housed.id);
            }
            let Some(keys) = keys else {
                self.moved |= session
                    .store
                    .step(Partition, |store| Ok(store.book().homed(&root, &[])?))?;
                continue;
            };
            let named = keys
                .iter()
                .map(|key| Value::String(Hex::encode(key)))
                .collect();
            let id = session.pull(
                Object::default()
                    .text("kind", "homes")
                    .text("root", &root)
                    .value("keys", Value::Array(named))
                    .request(),
            )?;
            if session.base.latest_results().stamp(&id).is_some() {
                self.again.insert(root.clone());
            }
            self.queries.insert(id.query(), root.clone());
            let keys = keys.clone();
            self.homes.insert(root, Housed { keys, id });
            session.need()?;
        }
        let results = session.base.latest_results();
        let mut answered = std::mem::take(&mut self.again);
        answered.extend(
            results
                .since(self.seen)
                .filter_map(|query| self.queries.get(&query).cloned()),
        );
        self.seen = results.latest();
        for root in answered {
            let Some(housed) = self.homes.get(&root) else {
                continue;
            };
            let Some(homes) = Self::homes(session.base.latest_results().get(&housed.id)) else {
                continue;
            };
            let homes: Vec<([u8; 32], Option<String>)> = homes
                .into_iter()
                .filter(|(key, _)| housed.keys.binary_search(key).is_ok())
                .collect();
            self.moved |= session
                .store
                .step(Partition, |store| Ok(store.book().homed(&root, &homes)?))?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Listed
    fn keyed(row: &Value) -> Option<(&value::Object, [u8; 32], Option<String>)> {
        let Value::Object(row) = row else {
            return None;
        };
        let Value::String(key) = row.get("key")? else {
            return None;
        };
        let relay = match row.get("relay") {
            None => None,
            Some(Value::String(relay)) => Some(relay.clone()),
            Some(_) => return None,
        };
        Some((row, Hex::array::<32>(key)?, relay))
    }

    /// docs/spec/sync/peers.yaml, Members
    fn opened(result: Option<&FunctionResult>, field: &str) -> Option<(value::Object, Vec<Value>)> {
        let Some(FunctionResult::Value(answer)) = result else {
            return None;
        };
        let Ok(Value::Object(mut answer)) = answer.value() else {
            return None;
        };
        let Value::Array(rows) = answer.remove(field)? else {
            return None;
        };
        Some((answer, rows))
    }

    /// docs/spec/sync/remote.yaml, Listed
    fn homes(result: Option<&FunctionResult>) -> Option<Vec<([u8; 32], Option<String>)>> {
        let (_, rows) = Self::opened(result, "homes")?;
        rows.iter()
            .map(|row| Self::keyed(row).map(|(_, key, relay)| (key, relay)))
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) fn answered(&mut self, result: &FunctionResult, tick: &mut RemoteTick) {
        let sent = match std::mem::take(&mut self.publish) {
            Publish::Sent { card, home } => Some((card, home)),
            Publish::Idle | Publish::Refused { .. } => None,
        };
        if matches!(result, FunctionResult::Value(_)) {
            if let Some((card, home)) = sent
                && (Some(&card) != self.listing.as_ref() || home != self.home)
                && let Some(watch) = &mut self.watch
            {
                watch.taken = None;
            }
            return;
        }
        tick.notice(function_result_error(WIRE_ENDPOINT_PUSH, result).cause());
        if let Some((card, home)) = sent
            && Some(&card) == self.listing.as_ref()
        {
            self.publish = Publish::Refused { home };
        }
        if let Some(watch) = &mut self.watch {
            watch.taken = None;
        }
    }
}

/// docs/spec/sync/remote.yaml, Listed
struct Watch {
    id: SubscriberId,
    /// docs/spec/sync/remote.yaml, Listed
    taken: Option<u64>,
    reach: Reach,
}

/// docs/spec/sync/peers.yaml, Members
enum Reach {
    Fresh,
    Gathered {
        principal: String,
        through: i64,
        members: BTreeMap<[u8; 32], Member>,
    },
    Synced {
        principal: String,
        through: i64,
    },
}

impl Reach {
    fn principal(&self) -> Option<&str> {
        match self {
            Self::Fresh => None,
            Self::Gathered { principal, .. } | Self::Synced { principal, .. } => Some(principal),
        }
    }

    /// docs/spec/sync/peers.yaml, Members
    fn fold(
        self,
        session: &mut Session,
        principal: &str,
        (through, done): (i64, bool),
        answer: &Answer,
    ) -> RemoteResult<(Self, bool)> {
        let mut moved = false;
        let reach = match self {
            Reach::Fresh if done => {
                moved |= session.store.step(Partition, |store| {
                    Ok(store.book().members(principal, &answer.members)?)
                })?;
                Reach::Synced {
                    principal: principal.to_owned(),
                    through,
                }
            }
            Reach::Fresh => Reach::Gathered {
                principal: principal.to_owned(),
                through,
                members: answer.members.iter().cloned().collect(),
            },
            Reach::Gathered { mut members, .. } => {
                members.extend(answer.members.iter().cloned());
                for key in &answer.gone {
                    members.remove(key);
                }
                if done {
                    let members: Vec<_> = members.into_iter().collect();
                    moved |= session.store.step(Partition, |store| {
                        Ok(store.book().members(principal, &members)?)
                    })?;
                    Reach::Synced {
                        principal: principal.to_owned(),
                        through,
                    }
                } else {
                    Reach::Gathered {
                        principal: principal.to_owned(),
                        through,
                        members,
                    }
                }
            }
            Reach::Synced { .. } => {
                moved |= session.store.step(Partition, |store| {
                    Ok(store
                        .book()
                        .moved(principal, &answer.members, &answer.gone)?)
                })?;
                Reach::Synced {
                    principal: principal.to_owned(),
                    through,
                }
            }
        };
        Ok((reach, moved))
    }

    const fn through(&self) -> Option<i64> {
        match self {
            Self::Fresh => None,
            Self::Gathered { through, .. } | Self::Synced { through, .. } => Some(*through),
        }
    }
}

impl Watch {
    fn asked(session: &mut Session, reach: Reach) -> RemoteResult<Self> {
        let mut ask = Object::default().text("kind", "directory");
        if let Some(through) = reach.through() {
            ask = ask.value("after", Value::Int64(through));
        }
        let id = session.pull(ask.request())?;
        Ok(Self {
            id,
            taken: None,
            reach,
        })
    }
}

/// docs/spec/sync/peers.yaml, Members
#[derive(Clone)]
struct Named {
    principal: String,
    through: i64,
    done: bool,
}

/// docs/spec/sync/peers.yaml, Members
struct Answer {
    named: Option<Named>,
    members: Vec<([u8; 32], Member)>,
    gone: Vec<[u8; 32]>,
    relays: Vec<String>,
}

impl Answer {
    /// docs/spec/sync/peers.yaml, Members
    fn reaches(&self, asked: Option<i64>) -> bool {
        let Some(Named { through, done, .. }) = self.named else {
            return true;
        };
        if self.members.is_empty() && self.gone.is_empty() {
            done && asked.is_none_or(|asked| through == asked)
        } else {
            asked.is_none_or(|asked| through > asked)
        }
    }

    fn decode(result: Option<&FunctionResult>) -> Option<Self> {
        let (answer, rows) = Directory::opened(result, "directory")?;
        let members = rows
            .iter()
            .map(|row| {
                let (row, key, relay) = Directory::keyed(row)?;
                let Value::Int64(index) = row.get("index")? else {
                    return None;
                };
                let index = u32::try_from(*index).ok()?;
                Some((key, Member { relay, index }))
            })
            .collect::<Option<Vec<_>>>()?;
        let gone = match answer.get("gone") {
            None => Vec::new(),
            Some(Value::Array(gone)) => gone
                .iter()
                .map(|key| match key {
                    Value::String(key) => Hex::array::<32>(key),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?,
            Some(_) => return None,
        };
        let named = match answer.get("principal")? {
            Value::String(principal) => match (answer.get("through")?, answer.get("done")?) {
                (Value::Int64(through), Value::Boolean(done)) => Some(Named {
                    principal: principal.clone(),
                    through: *through,
                    done: *done,
                }),
                _ => return None,
            },
            Value::Null if answer.get("through").is_none() && answer.get("done").is_none() => None,
            _ => return None,
        };
        let Value::Array(relays) = answer.get("relays")? else {
            return None;
        };
        let relays = relays
            .iter()
            .map(|relay| match relay {
                Value::String(relay) => Some(relay.clone()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            named,
            members,
            gone,
            relays,
        })
    }
}
