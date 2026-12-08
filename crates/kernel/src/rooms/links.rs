//! The rooms' links and streams: dials, the streams a link opens, and the bytes each carries.

use super::{
    Audience, BTreeMap, BTreeSet, Carried, CoreEffect, Digest, EmbeddedStore, Era, Listed, Naming,
    Outbox, Reader, Room, Rooms, Seated, StorageError, Stream, VecDeque, Writer,
};

impl Rooms {
    /// Whether a dial of `key` this end's rooms made is out.
    pub(crate) fn dials(&self, key: &[u8; 32]) -> bool {
        self.dialing.contains(key)
    }

    /// A room's dial of `key` ended: a link, whose handshake `linked` reports, or none.
    pub(crate) fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        if link.is_none() {
            self.dialing.remove(key);
        }
    }

    /// docs/spec/sync/keys.yaml, Succeeded: a room's order opened with each root the audience
    /// succeeded that the keys hold, oldest first, its log as they verified it, then the newest
    /// root's `log`, the first at the era it states.
    pub(super) fn logged(
        stream: &mut Stream,
        before: &[Vec<(Digest, Era)>],
        log: &[(Digest, Era)],
    ) {
        for (at, held) in before.iter().map(Vec::as_slice).chain([log]).enumerate() {
            if at == 0 {
                let successions = held.first().map_or_default(|(_, era)| era.successions);
                stream.order().root(successions);
            } else {
                let first = held.first().map_or([0; 32], |(digest, _)| *digest);
                stream.order().succeed(first);
            }
            Self::grow(stream, held);
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log grew past what the room order holds: each
    /// entry's chain digest and era, the frames anchored there placing as it lands.
    pub(super) fn grow(stream: &mut Stream, log: &[(Digest, Era)]) {
        let held = usize::try_from(stream.room().length()).unwrap_or(usize::MAX);
        for (digest, era) in log.iter().skip(held.saturating_add(1)) {
            stream.order().extend(*era, *digest);
        }
    }

    /// Whether a room's members name `key`.
    pub(crate) fn seats(&self, key: &[u8; 32]) -> bool {
        self.held.values().any(|room| {
            room.members
                .iter()
                .any(|member| member.devices.iter().any(|device| device.key == *key))
        })
    }

    /// The rooms whose members name `key` that `link` carries no stream of and asks none for: a
    /// `channel` effect each.
    pub(super) fn open(&mut self, link: u32, key: &[u8; 32]) {
        let carried: BTreeSet<&Audience> = self
            .carried
            .values()
            .filter(|carried| carried.link == link)
            .map(|carried| &carried.audience)
            .chain(self.opening.get(&link).into_iter().flatten())
            .collect();
        let wanted: Vec<Audience> = self
            .held
            .iter()
            .filter(|(audience, room)| {
                !carried.contains(audience)
                    && room
                        .members
                        .iter()
                        .any(|member| member.devices.iter().any(|device| device.key == *key))
            })
            .map(|(audience, _)| audience.clone())
            .collect();
        for audience in wanted {
            self.opening.entry(link).or_default().push_back(audience);
            self.effects.push(CoreEffect::Channel { link });
        }
    }

    /// The endpoint's link to `key` opened: the dialer asks a stream for each room both ends hold.
    pub(crate) fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        self.reported = None;
        self.links.insert(link, (key, dialed));
        self.dialing.remove(&key);
        self.wanted.remove(&key);
        if dialed {
            self.open(link, &key);
        }
    }

    /// A room stream on `link`: one this end's `channel` effect asked (`opened`), which names its
    /// room first, or one the far end opened, which waits for its first bytes to name its room; a
    /// link that took no more stream ends the ask.
    pub(crate) fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
        self.reported = None;
        if !opened {
            if let Some(stream) = stream {
                self.naming.insert((link, stream), Naming::default());
            }
            return;
        }
        let Some(audience) = self.opening.get_mut(&link).and_then(VecDeque::pop_front) else {
            return;
        };
        let (Some(stream), Some((key, _))) = (stream, self.links.get(&link).copied()) else {
            return;
        };
        let mut named = Writer::new();
        named.str(&audience.1);
        self.effects.push(CoreEffect::Transmit {
            link,
            channel: stream,
            bytes: named.finish(),
        });
        self.carry(link, stream, audience, &key);
    }

    pub(super) fn carry(&mut self, link: u32, stream: u32, audience: Audience, key: &[u8; 32]) {
        let Some(room) = self.held.get_mut(&audience) else {
            return;
        };
        let handle = self.next;
        self.next = self.next.wrapping_add(1);
        self.handles.insert((link, stream), handle);
        self.carried.insert(
            handle,
            Carried {
                link,
                stream,
                audience,
            },
        );
        room.stream.linked(handle, key);
    }

    /// What a parked stream holds at most: a message's bound (docs/spec/sync/peers.yaml, Bounded)
    /// and its length's five bytes, past which the far end would be sending what a seated room
    /// reads message by message.
    const PARKED: usize = remote::link::BOUND + 5;

    pub(super) fn park(&mut self, link: u32, stream: u32, name: String, rest: Vec<u8>) {
        let size = 1 + name.len() + rest.len();
        self.parked.insert((link, stream), (name, rest));
        self.charge(link, stream, size);
    }

    /// Charges `link` for `size` more parked bytes of `stream`, which ends the link `limit` past
    /// what it may hold.
    pub(super) fn charge(&mut self, link: u32, stream: u32, size: usize) {
        let held = self.parking.entry(link).or_default();
        *held += size;
        if *held > Self::PARKED {
            self.parked.remove(&(link, stream));
            self.parking.remove(&link);
            self.parked.retain(|(at, _), _| *at != link);
            self.effects.push(CoreEffect::Unlink {
                link,
                refusal: Some("limit".to_owned()),
            });
        }
    }

    pub(super) fn unparked(&mut self, link: u32, stream: u32) -> Option<Vec<u8>> {
        let (name, bytes) = self.parked.remove(&(link, stream))?;
        if let Some(held) = self.parking.get_mut(&link) {
            *held = held.saturating_sub(1 + name.len() + bytes.len());
        }
        Some(bytes)
    }

    /// Bytes of a room stream: the room's id first on a stream the far end opened, then the
    /// room's messages. A stream naming a room this end does not hold is left unread; one whose
    /// name runs past the longest id refuses its link `limit`.
    pub(crate) fn received(&mut self, link: u32, stream: u32, bytes: &[u8]) {
        self.reported = None;
        if let Some(naming) = self.naming.get_mut(&(link, stream)) {
            naming.bytes.extend_from_slice(bytes);
            let mut reader = Reader::new(&naming.bytes);
            // docs/spec/sync/peers.yaml, Bounded: the name's length is held against the longest
            // id as soon as it arrives, never once the bytes it declares have.
            let length = match reader.u64() {
                Ok(length) => usize::try_from(length).unwrap_or(usize::MAX),
                Err(refusal) if refusal.fault == value::Fault::Truncated => return,
                Err(_) => usize::MAX,
            };
            if length > value::Limits::LONGEST_ID {
                self.naming.remove(&(link, stream));
                self.effects.push(CoreEffect::Unlink {
                    link,
                    refusal: Some("limit".to_owned()),
                });
                return;
            }
            let start = reader.at();
            let Some(name) = naming.bytes.get(start..start + length) else {
                return;
            };
            let name = String::from_utf8_lossy(name).into_owned();
            let rest = naming
                .bytes
                .get(start + length..)
                .unwrap_or_default()
                .to_vec();
            self.naming.remove(&(link, stream));
            let audience = self.held.keys().find(|(_, row)| *row == name).cloned();
            let (Some(audience), Some((key, _))) = (audience, self.links.get(&link).copied())
            else {
                self.park(link, stream, name, rest);
                return;
            };
            self.carry(link, stream, audience, &key);
            if rest.is_empty() {
                return;
            }
            return self.received(link, stream, &rest);
        }
        if let Some((_, parked)) = self.parked.get_mut(&(link, stream)) {
            parked.extend_from_slice(bytes);
            self.charge(link, stream, bytes.len());
            return;
        }
        let Some(handle) = self.handles.get(&(link, stream)).copied() else {
            return;
        };
        let Some(carried) = self.carried.get(&handle) else {
            return;
        };
        if let Some(room) = self.held.get_mut(&carried.audience) {
            room.stream.bytes(handle, bytes);
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed: the keys a far end refused are dialed again once the
    /// logs the rooms are seated from move.
    pub(super) fn restand(&mut self, seated: &[Seated]) {
        let standing: Vec<(Audience, usize, usize, usize, usize)> = seated
            .iter()
            .map(|seat| {
                (
                    seat.audience.clone(),
                    seat.members.len(),
                    seat.log.len(),
                    seat.removed.len(),
                    seat.deleted.len(),
                )
            })
            .collect();
        if standing != self.standing {
            self.standing = standing;
            self.refused.clear();
        }
    }

    /// The link ended, `ended` its endpoint's name for why: every room stream on it with it. A
    /// link the far end refused `identity` leaves its key undialed until the logs move.
    pub(crate) fn unlinked(&mut self, link: u32, ended: &str) {
        self.reported = None;
        if let Some((key, _)) = self.links.remove(&link) {
            if ended == "identity" {
                self.refused.insert(key);
            }
            self.redial = true;
        }
        self.opening.remove(&link);
        self.naming.retain(|(at, _), _| *at != link);
        self.parked.retain(|(at, _), _| *at != link);
        self.parking.remove(&link);
        let ended: Vec<(u32, Audience)> = self
            .carried
            .iter()
            .filter(|(_, carried)| carried.link == link)
            .map(|(handle, carried)| (*handle, carried.audience.clone()))
            .collect();
        for (handle, audience) in ended {
            if let Some(carried) = self.carried.remove(&handle) {
                self.handles.remove(&(carried.link, carried.stream));
            }
            if let Some(room) = self.held.get_mut(&audience) {
                room.stream.unlinked(handle);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Homes, Dialed: each key the streams asked dialed that no link
    /// reaches, no dial is out for and the session does not dial itself, at its book addresses,
    /// and through the relay when its home relay is the endpoint's own; one neither reaches
    /// counted unsent until an event moves it.
    pub(super) fn dial(
        &mut self,
        store: &EmbeddedStore,
        relay: Option<&str>,
        principal: &BTreeMap<[u8; 32], Listed>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        let linked: BTreeSet<[u8; 32]> = self.links.values().map(|(key, _)| *key).collect();
        self.wanted.retain(|key| !linked.contains(key));
        for key in &self.wanted {
            if self.dialing.contains(key)
                || principal.contains_key(key)
                || self.refused.contains(key)
            {
                continue;
            }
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
            self.dialing.insert(*key);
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
    ) {
        Self::grow(&mut room.stream, log);
        for root in removed {
            room.stream.removed_root(root);
        }
        for account in withheld {
            room.stream.withhold(*account);
        }
        if let Some(seed) = &self.seed {
            for (root, at) in deleted {
                room.stream
                    .deleted(root, *at, &mut |digest| seed.roomed(digest));
            }
        }
    }
}
