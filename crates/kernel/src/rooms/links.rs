//! The rooms' links and streams: dials, the streams a link opens, and the bytes each carries.

use super::{
    BTreeMap, BTreeSet, Carried, Channel, CoreEffect, Dial, Digest, EmbeddedStore, Era, Link,
    Moved, Outbox, Reader, Room, Rooms, Scope, Side, StorageError, Stream, VecDeque, Writer,
    unasked,
};

impl Rooms {
    /// Whether a dial of `key` this end's rooms made is out.
    pub(crate) fn dials(&self, key: &[u8; 32]) -> bool {
        matches!(
            self.wanted.get(key),
            Some(Dial::Dialed(_) | Dial::Unasked(_))
        )
    }

    /// A room's dial of `key` ended: a link, whose open `linked` reports or whose end before it
    /// `unlinked` does, or none.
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

    /// docs/spec/sync/peers.yaml, Dialed: the link a room's dial began ended before it opened, so
    /// the dial is over and its key is asked again, as a dial that began none; a key whose end
    /// refused it `identity` waits for the logs to move, as a refused link's does.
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

    /// docs/spec/sync/keys.yaml, Succeeded: a room's order opened with each root the audience
    /// succeeded that the keys hold, oldest first, its log as they verified it, then the newest
    /// root's `log`, the first at the era it states.
    pub(super) fn logged(
        stream: &mut Stream,
        before: &[Vec<(Digest, Era)>],
        log: &[(Digest, Era)],
    ) -> Moved {
        let mut moved = Moved::default();
        for (at, held) in before.iter().map(Vec::as_slice).chain([log]).enumerate() {
            if at == 0 {
                let successions = held.first().map_or_default(|(_, era)| era.successions);
                moved.join(stream.order(|room, _| room.root(successions)).1);
            } else {
                let first = held.first().map_or([0; 32], |(digest, _)| *digest);
                moved.join(
                    stream
                        .order(|room, landings| room.succeed(first, landings))
                        .1,
                );
            }
            moved.join(Self::grow(stream, held));
        }
        moved
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log grew past what the room order holds: each
    /// entry's chain digest and era, the frames anchored there placing as it lands.
    pub(super) fn grow(stream: &mut Stream, log: &[(Digest, Era)]) -> Moved {
        let past =
            |length: u32| usize::try_from(length).map_or(log.len(), |held| held.saturating_add(1));
        let grown = match stream.room(super::Order::length) {
            Some(length) => past(length) < log.len(),
            None => true,
        };
        if !grown {
            return Moved::default();
        }
        stream
            .order(|room, landings| {
                for (digest, era) in log.iter().skip(past(room.length())) {
                    room.extend(*era, *digest, landings);
                }
            })
            .1
    }

    /// Whether a room's members name `key`.
    pub(crate) fn seats(&self, key: &[u8; 32]) -> bool {
        self.held.values().any(|room| room.seats(key))
    }

    /// The rooms whose members name the far key of `link`, which this end dialed, that it carries
    /// no stream of and asks none for: a `channel` effect each.
    pub(super) fn open(&mut self, link: u32) {
        let Some(Link {
            key,
            side: Side::Dialed(opening),
            ..
        }) = self.links.get_mut(&link)
        else {
            return;
        };
        let wanted: Vec<Scope> = self
            .held
            .iter()
            .filter(|(scope, room)| {
                room.seats(key)
                    && !opening.contains(scope)
                    && !self
                        .carried
                        .values()
                        .any(|carried| carried.link == link && carried.scope == **scope)
            })
            .map(|(scope, _)| scope.clone())
            .collect();
        for scope in wanted {
            opening.push_back(scope);
            self.effects.push(CoreEffect::Channel { link });
        }
    }

    /// The endpoint's link to `key` opened: the dialer asks a stream for each room both ends hold.
    /// One to a key no held room seats is refused `identity` (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        self.reported = None;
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
            },
        );
        self.wanted.remove(&key);
        self.open(link);
    }

    /// A room stream on `link`: one this end's `channel` effect asked (`opened`), which names its
    /// room first, or one the far end opened, which waits for its first bytes to name its room; a
    /// link that took no more stream ends the ask.
    pub(crate) fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) -> Moved {
        self.reported = None;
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
        let (Some(room), Some(at)) = (self.held.get_mut(&scope), self.links.get_mut(&link)) else {
            return Moved::default();
        };
        let handle = self.next;
        self.next = self.next.wrapping_add(1);
        at.channels.insert(stream, Channel::Carried(handle));
        if matches!(scope, Scope::Account { .. }) {
            self.refusal = None;
        }
        let moved = room.stream.linked(handle, &at.key);
        self.carried.insert(
            handle,
            Carried {
                link,
                stream,
                scope,
            },
        );
        moved
    }

    /// The room stream `handle` let go, its stream left unread on its link.
    pub(super) fn uncarry(&mut self, handle: u32) {
        if let Some(carried) = self.carried.remove(&handle)
            && let Some(link) = self.links.get_mut(&carried.link)
        {
            link.channels.remove(&carried.stream);
        }
    }

    /// What a parked stream holds at most: a message's bound (docs/spec/sync/peers.yaml, Bounded)
    /// and its length's five bytes, past which the far end would be sending what a seated room
    /// reads message by message.
    const PARKED: usize = remote::link::BOUND + 5;

    /// docs/spec/sync/peers.yaml, Bounded: `link`'s parked streams let go and the link ended
    /// `limit` once they hold more than [`Self::PARKED`].
    fn charge(&mut self, link: u32) {
        let Some(at) = self.links.get_mut(&link) else {
            return;
        };
        if at.channels.values().map(Channel::parked).sum::<usize>() > Self::PARKED {
            at.channels
                .retain(|_, channel| !matches!(channel, Channel::Parked { .. }));
            self.effects.push(CoreEffect::Unlink {
                link,
                refusal: Some("limit".to_owned()),
            });
        }
    }

    pub(super) fn unparked(&mut self, link: u32, stream: u32) -> Option<Vec<u8>> {
        let channels = &mut self.links.get_mut(&link)?.channels;
        match channels.remove(&stream)? {
            Channel::Parked { bytes, .. } => Some(bytes),
            other => {
                channels.insert(stream, other);
                None
            }
        }
    }

    /// Bytes of a room stream: the room's id first on a stream the far end opened, then the
    /// room's messages. A stream naming a room this end does not hold is left unread; one whose
    /// name runs past the longest scope id refuses its link `limit`.
    pub(crate) fn received(&mut self, link: u32, stream: u32, bytes: &[u8]) -> Moved {
        self.reported = None;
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
                    && let Some(room) = self.held.get_mut(&carried.scope)
                {
                    return room.stream.bytes(handle, bytes);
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
        let Some(scope) = self
            .held
            .iter()
            .find(|(_, room)| room.stream.name() == name)
            .map(|(scope, _)| scope.clone())
        else {
            *channel = Channel::Parked { name, bytes: rest };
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

    /// The link ended, `ended` its endpoint's name for why: every room stream on it with it. A
    /// link the far end refused `identity` leaves its key undialed until the logs move.
    pub(crate) fn unlinked(&mut self, link: u32, ended: &str) {
        self.reported = None;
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
                && let Some(room) = self.held.get_mut(&carried.scope)
            {
                room.stream.unlinked(handle);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Homes, Dialed: each key the streams asked dialed that no link
    /// reaches and no dial is out for, at its book addresses,
    /// and through the relay when its home relay is the endpoint's own; one neither reaches
    /// counted unsent until an event moves it.
    pub(super) fn dial(
        &mut self,
        store: &EmbeddedStore,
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

    /// The room `room` follows its seat as the logs now name it: its log grown to `log`, each
    /// `Remove` ordered of the roots `removed` deciding its account's frames, the accounts
    /// `withheld` withholding, and each delete of its own run, `deleted`, kept.
    pub(super) fn follow(
        &self,
        room: &mut Room,
        log: &[(Digest, Era)],
        removed: &[Digest],
        withheld: &[u32],
        deleted: &[(Digest, u32)],
    ) -> Moved {
        let mut moved = Self::grow(&mut room.stream, log);
        for root in removed {
            if let Some(removed) = room.stream.removed_root(root) {
                moved.join(removed);
            }
        }
        room.stream.withhold(withheld);
        if let Some(seed) = &self.seed {
            for (root, at) in deleted {
                moved.join(
                    room.stream
                        .deleted(root, *at, &mut |digest| seed.roomed(digest)),
                );
            }
        }
        moved
    }
}
