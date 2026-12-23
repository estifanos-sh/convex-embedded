//! docs/spec/sync/peers.yaml, Room, Dialed

use super::{
    BTreeMap, BTreeSet, Carried, Channel, CoreEffect, Dial, Digest, Era, Link, Moved, Outbox,
    Reader, Room, Rooms, Scope, Side, StorageError, Stream, VecDeque, Writer, unasked,
};

impl Rooms {
    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn dials(&self, key: &[u8; 32]) -> bool {
        matches!(
            self.wanted.get(key),
            Some(Dial::Dialed(_) | Dial::Unasked(_))
        )
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        match (self.wanted.get_mut(key), link) {
            (Some(dial @ Dial::Dialed(_)), Some(_)) => *dial = Dial::Dialed(link),
            (Some(dial @ Dial::Unasked(_)), Some(_)) => *dial = Dial::Unasked(link),
            (Some(dial @ Dial::Dialed(_)), None) => *dial = Dial::Asked,
            (Some(Dial::Unasked(_)), None) => {
                self.wanted.remove(key);
            }
            (Some(Dial::Asked | Dial::Refused) | None, _) => {}
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed
    fn undialed(&mut self, link: u32, ended: &str) {
        let Some((key, dial)) = self.wanted.iter().find_map(|(key, dial)| match dial {
            Dial::Dialed(Some(at)) | Dial::Unasked(Some(at)) if *at == link => Some((*key, *dial)),
            Dial::Asked | Dial::Dialed(_) | Dial::Unasked(_) | Dial::Refused => None,
        }) else {
            return;
        };
        if ended == "identity" {
            self.wanted.insert(key, Dial::Refused);
        } else if matches!(dial, Dial::Dialed(_)) {
            self.wanted.insert(key, Dial::Asked);
        } else {
            self.wanted.remove(&key);
        }
        self.redial = true;
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn logged(
        stream: &mut Stream,
        before: &[Vec<(Digest, Era)>],
        log: &[(Digest, Era)],
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<Moved, StorageError> {
        let mut moved = Moved::default();
        for (at, held) in before.iter().map(Vec::as_slice).chain([log]).enumerate() {
            if at == 0 {
                let successions = held.first().map_or_default(|(_, era)| era.successions);
                moved.join(stream.order(covers, |room, _| room.root(successions))?.1);
            } else {
                let first = held.first().map_or([0; 32], |(digest, _)| *digest);
                moved.join(
                    stream
                        .order(covers, |room, landings| room.succeed(first, landings))?
                        .1,
                );
            }
            moved.join(Self::grow(stream, held, covers)?);
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn grow(
        stream: &mut Stream,
        log: &[(Digest, Era)],
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<Moved, StorageError> {
        let past =
            |length: u32| usize::try_from(length).map_or(log.len(), |held| held.saturating_add(1));
        let grown = match stream.room(super::Order::length) {
            Some(length) => past(length) < log.len(),
            None => true,
        };
        if !grown {
            return Ok(Moved::default());
        }
        Ok(stream
            .order(covers, |room, landings| {
                for (digest, era) in log.iter().skip(past(room.length())) {
                    room.extend(*era, *digest, landings);
                }
            })?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn seats(&self, key: &[u8; 32]) -> bool {
        self.places.holding(key).is_some()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn open(&mut self, link: u32, scopes: Vec<Scope>) {
        let Some(Link {
            side: Side::Dialed(opening),
            ..
        }) = self.links.get_mut(&link)
        else {
            return;
        };
        let wanted: Vec<Scope> = scopes
            .into_iter()
            .filter(|scope| {
                !opening.contains(scope)
                    && !self.held.get(scope).is_some_and(|room| {
                        room.carriers
                            .iter()
                            .filter_map(|handle| self.carried.get(handle))
                            .any(|carried| carried.link == link)
                    })
            })
            .collect();
        for scope in wanted {
            opening.push_back(scope);
            self.effects.push(CoreEffect::Channel { link });
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed, Room
    pub(crate) fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        if !self.seats(&key) {
            self.effects.push(CoreEffect::Unlink {
                link,
                refusal: Some("identity".to_owned()),
            });
            return;
        }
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
                parked: BTreeSet::new(),
            },
        );
        self.wanted.remove(&key);
        let scopes = self.places.holding(&key).into_iter().flatten().cloned();
        self.open(link, scopes.collect());
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) -> Moved {
        let Some(at) = self.links.get_mut(&link) else {
            return Moved::default();
        };
        if !opened {
            if let Some(stream) = stream {
                at.channels.insert(stream, Channel::Unnamed(Vec::new()));
            }
            return Moved::default();
        }
        let Side::Dialed(opening) = &mut at.side else {
            return Moved::default();
        };
        let (Some(scope), Some(stream)) = (opening.pop_front(), stream) else {
            return Moved::default();
        };
        let Some(room) = self.held.get(&scope) else {
            return Moved::default();
        };
        let mut named = Writer::new();
        named.str(room.stream.name());
        self.effects.push(CoreEffect::Transmit {
            link,
            channel: stream,
            bytes: named.finish(),
        });
        self.carry(link, stream, scope)
    }

    pub(super) fn carry(&mut self, link: u32, stream: u32, scope: Scope) -> Moved {
        let (Some(room), Some(at)) = (self.held.lend(&scope), self.links.get_mut(&link)) else {
            return Moved::default();
        };
        let handle = self.next;
        self.next = self.next.wrapping_add(1);
        at.channels.insert(stream, Channel::Carried(handle));
        if matches!(scope, Scope::Account { .. }) {
            self.refusal = None;
        }
        room.stream.join(handle, &at.key);
        room.carriers.insert(handle);
        self.carried.insert(
            handle,
            Carried {
                link,
                stream,
                scope,
            },
        );
        Moved::default()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn uncarry(&mut self, handle: u32) {
        if let Some(carried) = self.carried.remove(&handle)
            && let Some(link) = self.links.get_mut(&carried.link)
        {
            link.channels.remove(&carried.stream);
        }
    }

    /// docs/spec/sync/peers.yaml, Bounded
    const PARKED: usize = remote::link::BOUND + 5;

    /// docs/spec/sync/peers.yaml, Bounded
    fn charge(&mut self, link: u32) {
        let Some(at) = self.links.get_mut(&link) else {
            return;
        };
        let parked = at
            .parked
            .iter()
            .filter_map(|stream| at.channels.get(stream));
        if parked.map(Channel::parked).sum::<usize>() > Self::PARKED {
            at.parked.clear();
            at.channels
                .retain(|_, channel| !matches!(channel, Channel::Parked { .. }));
            self.effects.push(CoreEffect::Unlink {
                link,
                refusal: Some("limit".to_owned()),
            });
        }
    }

    pub(super) fn unparked(&mut self, link: u32, stream: u32) -> Option<Vec<u8>> {
        let at = self.links.get_mut(&link)?;
        if !at.parked.remove(&stream) {
            return None;
        }
        match at.channels.remove(&stream)? {
            Channel::Parked { bytes, .. } => Some(bytes),
            Channel::Unnamed(_) | Channel::Carried(_) => None,
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Bounded
    pub(crate) fn received(&mut self, link: u32, stream: u32, bytes: &[u8]) -> Moved {
        let Some(channel) = self
            .links
            .get_mut(&link)
            .and_then(|at| at.channels.get_mut(&stream))
        else {
            return Moved::default();
        };
        let naming = match channel {
            Channel::Unnamed(naming) => naming,
            Channel::Parked { bytes: parked, .. } => {
                parked.extend_from_slice(bytes);
                self.charge(link);
                return Moved::default();
            }
            Channel::Carried(handle) => {
                let handle = *handle;
                if let Some(carried) = self.carried.get(&handle)
                    && let Some(room) = self.held.lend(&carried.scope)
                {
                    room.stream.append(handle, bytes);
                }
                return Moved::default();
            }
        };
        naming.extend_from_slice(bytes);
        let mut reader = Reader::new(naming);
        // docs/spec/sync/peers.yaml, Bounded
        let length = match reader.u64() {
            Ok(length) => usize::try_from(length).unwrap_or(usize::MAX),
            Err(refusal) if refusal.fault == value::Fault::Truncated => return Moved::default(),
            Err(_) => usize::MAX,
        };
        if length > remote::link::room::NAMED {
            if let Some(at) = self.links.get_mut(&link) {
                at.channels.remove(&stream);
            }
            self.effects.push(CoreEffect::Unlink {
                link,
                refusal: Some("limit".to_owned()),
            });
            return Moved::default();
        }
        let start = reader.at();
        let Some(name) = naming.get(start..start + length) else {
            return Moved::default();
        };
        let name = String::from_utf8_lossy(name).into_owned();
        let rest = naming.get(start + length..).unwrap_or_default().to_vec();
        let Some(scope) = self.held.named(&name).map(|(scope, _)| scope.clone()) else {
            *channel = Channel::Parked { name, bytes: rest };
            if let Some(at) = self.links.get_mut(&link) {
                at.parked.insert(stream);
            }
            self.charge(link);
            return Moved::default();
        };
        let mut moved = self.carry(link, stream, scope);
        if !rest.is_empty() {
            moved.join(self.received(link, stream, &rest));
        }
        moved
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(super) fn restand(&mut self) {
        let refused = self.wanted.len();
        self.wanted.retain(|_, dial| *dial != Dial::Refused);
        if self.wanted.len() != refused {
            self.redial = true;
        }
    }

    /// docs/spec/sync/peers.yaml, Connection
    pub(crate) fn closed(&mut self) {
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.unlinked(link, "closed");
        }
        // docs/spec/sync/peers.yaml, Connection
        self.wanted.retain(|_, dial| match *dial {
            Dial::Dialed(_) => {
                *dial = Dial::Asked;
                true
            }
            Dial::Unasked(_) => false,
            Dial::Asked | Dial::Refused => true,
        });
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn unlinked(&mut self, link: u32, ended: &str) {
        let Some(at) = self.links.remove(&link) else {
            self.undialed(link, ended);
            return;
        };
        if ended == "identity" {
            self.wanted.insert(at.key, Dial::Refused);
        }
        self.redial = true;
        for channel in at.channels.into_values() {
            if let Channel::Carried(handle) = channel
                && let Some(carried) = self.carried.remove(&handle)
                && let Some(room) = self.held.lend(&carried.scope)
            {
                room.carriers.remove(&handle);
                room.stream.unlinked(handle);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Homes, Dialed
    pub(super) fn dial(
        &mut self,
        store: &storage::Step<'_>,
        relay: Option<&str>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let linked: BTreeSet<[u8; 32]> = self.links.values().map(|link| link.key).collect();
        unasked(&mut self.wanted, &|key| !linked.contains(key));
        let asked: Vec<[u8; 32]> = self
            .wanted
            .iter()
            .filter(|(_, dial)| **dial == Dial::Asked)
            .map(|(key, _)| *key)
            .collect();
        for key in &asked {
            let addresses = store.book().read(key)?;
            let relayed = relay.is_some()
                && self
                    .homes
                    .get(key)
                    .is_some_and(|home| home.as_deref() == relay);
            if addresses.is_empty() && !relayed {
                self.unsent = self.unsent.saturating_add(1);
                continue;
            }
            self.wanted.insert(*key, Dial::Dialed(None));
            outbox.effect(&CoreEffect::Dial {
                key: key.to_vec(),
                addresses: storage::Addresses::encode(&addresses),
                relay: relayed,
            });
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn follow(
        (seed, covers): (Option<&seal::Seed>, Option<&dyn storage::room::Covers>),
        room: &mut Room,
        log: &[(Digest, Era)],
        removed: &[Digest],
        withheld: &[u32],
        deleted: &[(Digest, u32)],
        read: bool,
    ) -> Result<Moved, StorageError> {
        let mut moved = Self::grow(&mut room.stream, log, covers)?;
        for root in removed {
            if let Some(removed) = room.stream.removed_root(root)? {
                moved.join(removed);
            }
        }
        room.stream.withhold(withheld);
        if let Some(seed) = seed {
            for (root, at) in deleted {
                moved.join(
                    room.stream
                        .deleted(root, *at, &mut |digest| seed.roomed(digest))?,
                );
            }
        }
        moved.join(room.stream.order(covers, |order, _| order.answer(read))?.1);
        Ok(moved)
    }
}
