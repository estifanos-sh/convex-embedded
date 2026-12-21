//! docs/spec/sync/peers.yaml, Members, Homes

use crate::store::Access::Partition;
use std::collections::BTreeMap;

use storage::{Member, WIRE_ENDPOINT_PUSH};
use value::Hex;

use crate::codec::Object;
use crate::sync::{FunctionResult, SubscriberId, Value};
use crate::tick::RemoteTick;
use crate::{RemoteResult, protocol};

use super::ops::Waiter;
use super::session::{Session, function_result_error};

/// docs/spec/sync/remote.yaml, Listed
#[derive(Clone, PartialEq, Eq)]
pub struct Card {
    pub principal: String,
    pub key: [u8; 32],
    pub proof: [u8; 64],
    pub relay: Option<String>,
    /// docs/spec/sync/seal.yaml, Published
    pub published: Box<[u8]>,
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
    watch: Watch,
}

#[derive(Default)]
pub(crate) struct Directory {
    listing: Option<Card>,
    watch: Option<Watch>,
    /// docs/spec/sync/remote.yaml, Listed
    asked: Vec<Home>,
    homes: BTreeMap<String, Housed>,
    publish: Publish,
    /// docs/spec/sync/remote.yaml, Listed
    moved: bool,
}

/// docs/spec/sync/remote.yaml, Listed
#[derive(Default)]
enum Publish {
    #[default]
    Idle,
    Sent(Card),
    Refused,
}

struct Watch {
    id: SubscriberId,
    /// docs/spec/sync/remote.yaml, Listed
    taken: Option<u64>,
}

impl Directory {
    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) fn list(&mut self, listing: Option<&Card>) -> bool {
        if self.listing.as_ref() == listing {
            return false;
        }
        self.listing = listing.cloned();
        if matches!(self.publish, Publish::Refused) {
            self.publish = Publish::Idle;
        }
        if let Some(watch) = &mut self.watch {
            watch.taken = None;
        }
        true
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) fn home(&mut self, asked: &[Home]) -> bool {
        if self.asked == asked {
            return false;
        }
        asked.clone_into(&mut self.asked);
        true
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) const fn moved(&mut self) -> bool {
        std::mem::replace(&mut self.moved, false)
    }

    pub(crate) fn turn(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.housed(session)?;
        let Some(listing) = &self.listing else {
            if let Some(watch) = self.watch.take() {
                session.base.unsubscribe(watch.id);
            }
            return Ok(());
        };
        let Some(watch) = &mut self.watch else {
            let id = session.pull(Object::default().text("kind", "directory").request())?;
            self.watch = Some(Watch { id, taken: None });
            return session.need();
        };
        let stamp = session.base.latest_results().stamp(&watch.id);
        if stamp.is_none() || stamp == watch.taken {
            return Ok(());
        }
        watch.taken = stamp;
        let Some((principal, members, relays)) =
            Self::answer(session.base.latest_results().get(&watch.id))
        else {
            return Ok(());
        };
        self.moved |= session
            .store
            .step(Partition, |store| Ok(store.book().relayed(&relays)?))?;
        let Some(principal) = principal else {
            return Ok(());
        };
        self.moved |= session.store.step(Partition, |store| {
            Ok(store.book().members(&principal, &members)?)
        })?;
        let listed = members
            .iter()
            .any(|(key, member)| *key == listing.key && member.relay == listing.relay);
        if listed || !matches!(self.publish, Publish::Idle) || principal != listing.principal {
            return Ok(());
        }
        let mut row = Object::default()
            .text("kind", "directory")
            .text("contract", &session.config.runtime.contract_id)
            .text("replicaId", session.replica()?.as_str())
            .value("key", Value::Bytes(listing.key.to_vec()))
            .value("proof", Value::Bytes(listing.proof.to_vec()))
            .value("published", Value::Bytes(listing.published.to_vec()));
        if let Some(relay) = &listing.relay {
            row = row.text("relay", relay);
        }
        session.mutation(Waiter::Directory, protocol::push_function()?, row.request())?;
        self.publish = Publish::Sent(listing.clone());
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Homes
    fn housed(&mut self, session: &mut Session) -> RemoteResult<()> {
        let asked = if self.listing.is_some() {
            std::mem::take(&mut self.asked)
        } else {
            Vec::new()
        };
        let result = self.house(session, &asked);
        if self.listing.is_some() {
            self.asked = asked;
        }
        result
    }

    fn house(&mut self, session: &mut Session, asked: &[Home]) -> RemoteResult<()> {
        let stale: Vec<String> = self
            .homes
            .iter()
            .filter(|(root, housed)| {
                !asked
                    .iter()
                    .any(|home| home.root == **root && home.keys == housed.keys)
            })
            .map(|(root, _)| root.clone())
            .collect();
        for root in stale {
            if let Some(housed) = self.homes.remove(&root) {
                session.base.unsubscribe(housed.watch.id);
            }
            if !asked.iter().any(|home| home.root == root) {
                self.moved |= session
                    .store
                    .step(Partition, |store| Ok(store.book().homed(&root, &[])?))?;
            }
        }
        for home in asked {
            if self.homes.contains_key(&home.root) {
                continue;
            }
            let keys = home
                .keys
                .iter()
                .map(|key| Value::String(Hex::encode(key)))
                .collect();
            let id = session.pull(
                Object::default()
                    .text("kind", "homes")
                    .text("root", &home.root)
                    .value("keys", Value::Array(keys))
                    .request(),
            )?;
            self.homes.insert(
                home.root.clone(),
                Housed {
                    keys: home.keys.clone(),
                    watch: Watch { id, taken: None },
                },
            );
            session.need()?;
        }
        for (root, housed) in &mut self.homes {
            let stamp = session.base.latest_results().stamp(&housed.watch.id);
            if stamp.is_none() || stamp == housed.watch.taken {
                continue;
            }
            housed.watch.taken = stamp;
            let Some(homes) = Self::homes(session.base.latest_results().get(&housed.watch.id))
            else {
                continue;
            };
            let homes: Vec<([u8; 32], Option<String>)> = homes
                .into_iter()
                .filter(|(key, _)| housed.keys.binary_search(key).is_ok())
                .collect();
            self.moved |= session
                .store
                .step(Partition, |store| Ok(store.book().homed(root, &homes)?))?;
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Listed
    fn homes(result: Option<&FunctionResult>) -> Option<Vec<([u8; 32], Option<String>)>> {
        let Some(FunctionResult::Value(answer)) = result else {
            return None;
        };
        let Ok(Value::Object(answer)) = answer.value() else {
            return None;
        };
        let Value::Array(rows) = answer.get("homes")? else {
            return None;
        };
        rows.iter()
            .map(|row| {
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
                Some((Hex::array::<32>(key)?, relay))
            })
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Listed
    pub(crate) fn answered(&mut self, result: &FunctionResult, tick: &mut RemoteTick) {
        let sent = match std::mem::take(&mut self.publish) {
            Publish::Sent(card) => Some(card),
            Publish::Idle | Publish::Refused => None,
        };
        if matches!(result, FunctionResult::Value(_)) {
            return;
        }
        tick.notice(function_result_error(WIRE_ENDPOINT_PUSH, result).cause());
        if sent == self.listing {
            self.publish = Publish::Refused;
        } else if let Some(watch) = &mut self.watch {
            watch.taken = None;
        }
    }

    /// docs/spec/sync/remote.yaml, Listed
    #[expect(
        clippy::type_complexity,
        reason = "the answer's two parts, read in one place"
    )]
    fn answer(
        result: Option<&FunctionResult>,
    ) -> Option<(Option<String>, Vec<([u8; 32], Member)>, Vec<String>)> {
        let Some(FunctionResult::Value(answer)) = result else {
            return None;
        };
        let Ok(Value::Object(answer)) = answer.value() else {
            return None;
        };
        let principal = match answer.get("principal")? {
            Value::String(principal) => Some(principal.clone()),
            Value::Null => None,
            _ => return None,
        };
        let Value::Array(rows) = answer.get("directory")? else {
            return None;
        };
        let members = rows
            .iter()
            .map(|row| {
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
                let Value::Int64(index) = row.get("index")? else {
                    return None;
                };
                let index = u32::try_from(*index).ok()?;
                Some((Hex::array::<32>(key)?, Member { relay, index }))
            })
            .collect::<Option<Vec<_>>>()?;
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
        Some((principal, members, relays))
    }
}
