//! docs/spec/sync/peers.yaml, Room, Dialed, Bounded

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::CoreEffect;
use value::{Reader, Writer};

use super::devices::Refusal;
use super::held::Carrier;
use super::{Rooms, Scope};
use crate::outbox::Outbox;

pub(super) struct Link {
    pub(super) key: [u8; 32],
    pub(super) side: Side,
    pub(super) channels: BTreeMap<u32, Channel>,
    /// docs/spec/sync/peers.yaml, Bounded
    parked: BTreeMap<u32, Parked>,
}

/// docs/spec/sync/peers.yaml, Room
pub(super) enum Side {
    Dialed(VecDeque<Scope>),
    Accepted,
}

/// docs/spec/sync/peers.yaml, Room
pub(super) enum Channel {
    Unnamed(Vec<u8>),
    Carried { handle: u32, scope: Scope },
}

struct Parked {
    name: String,
    bytes: Vec<u8>,
}

/// docs/spec/sync/peers.yaml, Bounded
const PARKED: usize = remote::link::BOUND + 5;

impl Rooms {
    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn seats(&self, key: &[u8; 32]) -> bool {
        self.devices.holding(key).is_some()
    }

    fn unlink(&mut self, link: u32, refusal: Option<Refusal>) {
        self.outbound.push(CoreEffect::Unlink {
            link,
            refusal: refusal.map(|refusal| refusal.code().to_owned()),
        });
    }

    fn open(&mut self, link: u32, scopes: impl IntoIterator<Item = Scope>) {
        let Some(Link {
            side: Side::Dialed(opening),
            channels,
            ..
        }) = self.links.get_mut(&link)
        else {
            return;
        };
        let carried = channels.values().filter_map(|channel| match channel {
            Channel::Carried { scope, .. } => Some(scope),
            Channel::Unnamed(_) => None,
        });
        let busy: BTreeSet<&Scope> = opening.iter().chain(carried).collect();
        let wanted: Vec<Scope> = scopes
            .into_iter()
            .filter(|scope| !busy.contains(scope))
            .collect();
        for scope in wanted {
            opening.push_back(scope);
            self.outbound.push(CoreEffect::Channel { link });
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed, Room
    pub(crate) fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        let Some(scopes) = self.devices.holding(&key).cloned() else {
            self.unlink(link, Some(Refusal::Identity));
            return;
        };
        let side = if dialed {
            Side::Dialed(VecDeque::new())
        } else {
            Side::Accepted
        };
        self.links.insert(
            link,
            Link {
                key,
                side,
                channels: BTreeMap::new(),
                parked: BTreeMap::new(),
            },
        );
        self.devices.linked(&key);
        self.open(link, scopes);
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
        let Some(at) = self.links.get_mut(&link) else {
            return;
        };
        if !opened {
            if let Some(stream) = stream {
                at.parked.remove(&stream);
                at.channels.insert(stream, Channel::Unnamed(Vec::new()));
            }
            return;
        }
        let Side::Dialed(opening) = &mut at.side else {
            return;
        };
        let (Some(scope), Some(stream)) = (opening.pop_front(), stream) else {
            return;
        };
        let Some(room) = self.held.get(&scope) else {
            return;
        };
        let mut named = Writer::new();
        named.str(room.stream.name());
        self.outbound.push(CoreEffect::Transmit {
            link,
            channel: stream,
            bytes: named.finish(),
        });
        self.carry(link, stream, scope);
    }

    fn carry(&mut self, link: u32, stream: u32, scope: Scope) {
        let (Some(room), Some(at)) = (self.held.lend(&scope), self.links.get_mut(&link)) else {
            return;
        };
        let handle = self.next;
        self.next = self.next.wrapping_add(1);
        if matches!(scope, Scope::Account { .. }) {
            self.refusal = None;
        }
        room.stream.join(handle, &at.key);
        room.carriers.insert(handle, Carrier { link, stream });
        at.channels
            .insert(stream, Channel::Carried { handle, scope });
    }

    /// docs/spec/sync/peers.yaml, Bounded
    fn charge(&mut self, link: u32) {
        let Some(at) = self.links.get_mut(&link) else {
            return;
        };
        let held: usize = at
            .parked
            .values()
            .map(|parked| 1 + parked.name.len() + parked.bytes.len())
            .sum();
        if held > PARKED {
            at.parked.clear();
            self.unlink(link, Some(Refusal::Limit));
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Bounded
    pub(crate) fn received(&mut self, link: u32, stream: u32, bytes: &[u8]) {
        let Some(at) = self.links.get_mut(&link) else {
            return;
        };
        if let Some(parked) = at.parked.get_mut(&stream) {
            parked.bytes.extend_from_slice(bytes);
            self.charge(link);
            return;
        }
        let naming = match at.channels.get_mut(&stream) {
            None => return,
            Some(Channel::Carried { handle, scope }) => {
                if let Some(room) = self.held.lend(scope) {
                    room.stream.append(*handle, bytes);
                }
                return;
            }
            Some(Channel::Unnamed(naming)) => naming,
        };
        naming.extend_from_slice(bytes);
        let mut reader = Reader::new(naming);
        let length = match reader.u64() {
            Ok(length) => usize::try_from(length).unwrap_or(usize::MAX),
            Err(refusal) if refusal.fault == value::Fault::Truncated => return,
            Err(_) => usize::MAX,
        };
        // docs/spec/sync/peers.yaml, Bounded
        if length > remote::link::room::NAMED {
            at.channels.remove(&stream);
            self.unlink(link, Some(Refusal::Limit));
            return;
        }
        let start = reader.at();
        let Some(name) = naming.get(start..start + length) else {
            return;
        };
        let name = String::from_utf8_lossy(name).into_owned();
        let rest = naming.get(start + length..).unwrap_or_default().to_vec();
        let Some(scope) = self.held.named(&name).map(|(scope, _)| scope.clone()) else {
            at.channels.remove(&stream);
            at.parked.insert(stream, Parked { name, bytes: rest });
            self.charge(link);
            return;
        };
        self.carry(link, stream, scope);
        if !rest.is_empty() {
            self.received(link, stream, &rest);
        }
    }

    pub(super) fn unpark(&mut self, seated: &BTreeSet<Scope>) {
        let dialed: Vec<(u32, Vec<Scope>)> = self
            .links
            .iter()
            .filter(|(_, link)| matches!(link.side, Side::Dialed(_)))
            .filter_map(|(at, link)| {
                let holding = self.devices.holding(&link.key)?;
                Some((*at, seated.intersection(holding).cloned().collect()))
            })
            .collect();
        for (link, scopes) in dialed {
            self.open(link, scopes);
        }
        let mut ready = Vec::new();
        for (at, link) in &self.links {
            for (stream, parked) in &link.parked {
                if let Some((scope, room)) = self.held.named(&parked.name)
                    && room.holder(&link.key).is_some()
                {
                    ready.push((*at, *stream, scope.clone()));
                }
            }
        }
        for (link, stream, scope) in ready {
            let parked = self
                .links
                .get_mut(&link)
                .and_then(|at| at.parked.remove(&stream));
            if let Some(parked) = parked {
                self.carry(link, stream, scope);
                if !parked.bytes.is_empty() {
                    self.received(link, stream, &parked.bytes);
                }
            }
        }
    }

    pub(super) fn cut(&mut self) {
        for (at, link) in &mut self.links {
            let awaits = matches!(&link.side, Side::Dialed(opening) if !opening.is_empty());
            if awaits || !link.channels.is_empty() || !link.parked.is_empty() {
                self.outbound.push(CoreEffect::Unlink {
                    link: *at,
                    refusal: None,
                });
            }
            link.channels.clear();
            link.parked.clear();
            if let Side::Dialed(opening) = &mut link.side {
                opening.clear();
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn unlinked(&mut self, link: u32, ended: &str) {
        let Some(at) = self.links.remove(&link) else {
            self.redial |= self.devices.undialed(link, ended);
            return;
        };
        if ended == "identity" {
            self.devices.refuse(at.key, Refusal::Identity);
        }
        self.redial = true;
        for channel in at.channels.into_values() {
            if let Channel::Carried { handle, scope } = channel
                && let Some(room) = self.held.lend(&scope)
            {
                room.carriers.remove(&handle);
                room.stream.unlinked(handle);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Connection
    pub(crate) fn closed(&mut self) {
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.unlinked(link, "closed");
        }
        self.devices.closed();
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        self.devices.dialed(key, link);
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) const fn reach(&mut self) {
        self.redial = true;
    }

    /// docs/spec/sync/peers.yaml, Homes, Dialed
    pub(super) fn dial(
        &mut self,
        store: &storage::Step<'_>,
        relay: Option<&str>,
        outbox: &mut Outbox,
    ) -> Result<(), storage::StorageError> {
        for link in self.links.values() {
            self.devices.unask(&link.key);
        }
        for key in self.devices.asked() {
            let addresses = store.rooms().addresses(&key)?;
            let relayed = relay.is_some() && self.devices.home(&key) == relay;
            if addresses.is_empty() && !relayed {
                continue;
            }
            self.devices.dialing(&key);
            outbox.effect(&CoreEffect::Dial {
                key: key.to_vec(),
                addresses: storage::Addresses::encode(&addresses),
                relay: relayed,
            });
        }
        Ok(())
    }
}
