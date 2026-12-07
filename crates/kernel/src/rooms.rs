//! The device's rooms (docs/spec/sync/peers.yaml, Room, Projected, Observed): one session for each
//! audience this device trusts whose verified log admits its account, its members and this device's
//! room author read from the logs its keys verified alone, never from a directory row. A record's
//! room frame is built and signed by the device key in the commit of its write, one for each room
//! the record wrote rows of, carrying nothing of another table or room; a frame crosses to a member
//! only within that member's leases, as its signed header alone otherwise, and never to an account
//! a membership delete this device holds removed. Every frame a room holds is kept in the store
//! before the turn ends and taken again as the room opens (docs/spec/storage/durability.md,
//! Marker), and an ordered `Remove` the logs hold decides the removed account's frames.
//!
//! Each room is a stream of its own on the endpoint's one link between two keys (Room): the
//! link's dialer opens one for each room whose members name the far key and writes the room's id
//! on it first; the acceptor takes a stream whose first bytes name a room it holds, and a stream
//! naming a room past the id bound refuses its link `limit`. A link whose key no principal member
//! but a room member holds is the rooms' alone: the session never takes it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use binding::{CoreEffect, PeersPlace, PeersRemoval, PeersRoute};
use remote::link::lease::Leased;
use remote::link::room::{Author, Lease, Member, Named, Out, Stream};
use storage::push::Push;
use storage::{EmbeddedStore, StorageError};
use value::{Digest, Reader, Value, Writer};

use crate::outbox::Outbox;
use crate::sealer::Seated;

/// An audience row: its table and hosted id.
type Audience = (String, String);

/// Whether a row, given its value where the record holds it, is the audience's.
pub(crate) type Ours<'a> = &'a dyn Fn(&Audience, &str, &str, Option<&Value>) -> bool;

/// docs/spec/sync/peers.yaml, Projected: the leases each member account of one room presented,
/// verified under the deployment's lease key.
struct Covered<'a> {
    leases: Option<&'a BTreeMap<u32, Vec<Leased>>>,
}

impl Lease for Covered<'_> {
    /// A body crosses where each of its writes is an edit to a plain field one of the member's
    /// leases returned its row whole with, unread, and read nowhere else.
    fn covers(&self, account: u32, writes: &[Named]) -> bool {
        let Some(leases) = self.leases.and_then(|leases| leases.get(&account)) else {
            return false;
        };
        !writes.is_empty()
            && writes.iter().all(|write| {
                !write.own
                    && !write.field.is_empty()
                    && leases
                        .iter()
                        .any(|lease| lease.covers(&write.table, &write.row, &write.field))
            })
    }
}

struct Room {
    root: Digest,
    me: Author,
    members: Vec<Member>,
    stream: Stream,
}

/// A room's stream on a link: the link, its stream, and the room.
#[derive(Clone)]
struct Carried {
    link: u32,
    stream: u32,
    audience: Audience,
}

/// A stream the far end opened whose first bytes have not yet named its room.
#[derive(Default)]
struct Naming {
    bytes: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct Rooms {
    held: BTreeMap<Audience, Room>,
    /// Each open link's far key, and whether this end dialed it.
    links: BTreeMap<u32, ([u8; 32], bool)>,
    /// The rooms a `channel` effect asked a stream on each link for, in order.
    opening: BTreeMap<u32, VecDeque<Audience>>,
    /// Each room stream by the handle its room's `Stream` names it as, and the handle of each
    /// `(link, stream)`.
    carried: BTreeMap<u32, Carried>,
    handles: BTreeMap<(u32, u32), u32>,
    next: u32,
    naming: BTreeMap<(u32, u32), Naming>,
    effects: Vec<CoreEffect>,
    /// The leases each room's members presented, by room and account.
    leases: BTreeMap<Audience, BTreeMap<u32, Vec<Leased>>>,
    /// The deployment's lease key, as this device's own answers' leases name it: a member's lease
    /// under any other key is not the deployment's word.
    deployment: Option<[u8; 32]>,
    seed: Option<seal::Seed>,
    /// Messages and dials the streams asked for that no link or book address carries: a member
    /// no principal link reaches and no directory row homes (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) unsent: u64,
}

impl Rooms {
    /// The rooms the keys seat this device `key` in now: each opened with the frames the store
    /// kept of it taken again, its members followed as the logs move them, a delete it holds
    /// withholding at once and each ordered `Remove` deciding its account's frames; a room it is no
    /// longer seated in closed. `secret` is the device's seed, which signs its frames and keys
    /// each room's witness order.
    pub(crate) fn stand(
        &mut self,
        store: &EmbeddedStore,
        seated: Vec<Seated>,
        key: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<(), StorageError> {
        self.seed = seal::Seed::take(secret.to_vec()).filter(|seed| seed.key() == *key);
        let mut kept = BTreeMap::new();
        for seat in seated {
            let mut room = match self.held.remove(&seat.audience) {
                Some(mut room) if room.root == seat.root => {
                    if room.members != seat.members || room.me != seat.me {
                        room.stream.seat(seat.me, &seat.members);
                        room.members = seat.members;
                        room.me = seat.me;
                    }
                    room
                }
                _ => {
                    let mut stream = Stream::new(
                        &seat.audience.1,
                        seat.root,
                        *key,
                        seat.me,
                        secret,
                        &seat.members,
                    );
                    stream.restore(store)?;
                    stream.dial();
                    Room {
                        root: seat.root,
                        me: seat.me,
                        members: seat.members,
                        stream,
                    }
                }
            };
            for root in &seat.removed {
                room.stream.removed_root(root);
            }
            for account in seat.withheld {
                room.stream.withhold(account);
            }
            kept.insert(seat.audience, room);
        }
        self.held = kept;
        let gone: Vec<u32> = self
            .carried
            .iter()
            .filter(|(_, carried)| !self.held.contains_key(&carried.audience))
            .map(|(handle, _)| *handle)
            .collect();
        for handle in gone {
            if let Some(carried) = self.carried.remove(&handle) {
                self.handles.remove(&(carried.link, carried.stream));
            }
        }
        let links: Vec<(u32, [u8; 32])> = self
            .links
            .iter()
            .filter(|(_, (_, dialed))| *dialed)
            .map(|(link, (key, _))| (*link, *key))
            .collect();
        for (link, key) in links {
            self.open(link, &key);
        }
        Ok(())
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
    fn open(&mut self, link: u32, key: &[u8; 32]) {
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
        self.links.insert(link, (key, dialed));
        if dialed {
            self.open(link, &key);
        }
    }

    /// A room stream on `link`: one this end's `channel` effect asked (`opened`), which names its
    /// room first, or one the far end opened, which waits for its first bytes to name its room; a
    /// link that took no more stream ends the ask.
    pub(crate) fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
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

    fn carry(&mut self, link: u32, stream: u32, audience: Audience, key: &[u8; 32]) {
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

    /// Bytes of a room stream: the room's id first on a stream the far end opened, then the
    /// room's messages. A stream naming a room this end does not hold is left unread; one whose
    /// name runs past the longest id refuses its link `limit`.
    pub(crate) fn received(&mut self, link: u32, stream: u32, bytes: &[u8]) {
        if let Some(naming) = self.naming.get_mut(&(link, stream)) {
            naming.bytes.extend_from_slice(bytes);
            let mut reader = Reader::new(&naming.bytes);
            let Ok(length) = reader.count() else {
                return;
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
                return;
            };
            self.carry(link, stream, audience, &key);
            if rest.is_empty() {
                return;
            }
            return self.received(link, stream, &rest);
        }
        let Some(handle) = self.handles.get(&(link, stream)).copied() else {
            return;
        };
        let Some(carried) = self.carried.get(&handle) else {
            return;
        };
        let lease = Covered {
            leases: self.leases.get(&carried.audience),
        };
        if let Some(room) = self.held.get_mut(&carried.audience) {
            room.stream.bytes(handle, bytes, &lease);
        }
    }

    /// The link ended: every room stream on it with it.
    pub(crate) fn unlinked(&mut self, link: u32) {
        self.links.remove(&link);
        self.opening.remove(&link);
        self.naming.retain(|(at, _), _| *at != link);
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

    /// docs/spec/sync/peers.yaml, Ranked: the commit of the record `push` wrote these rows; each
    /// room it wrote rows of frames its projection, signed by the device key in this commit.
    /// `ours` answers whether a row, given its value where the record holds it, is the room's.
    pub(crate) fn committed(&mut self, push: &Push, ours: Ours<'_>) {
        let Some(seed) = &self.seed else {
            return;
        };
        for (audience, room) in &mut self.held {
            let named = room
                .stream
                .project(push, &|table, row, value| ours(audience, table, row, value));
            if named.is_empty() {
                continue;
            }
            let lease = Covered {
                leases: self.leases.get(audience),
            };
            room.stream
                .frame(&named, &mut |digest| seed.roomed(digest), &lease);
        }
    }

    /// docs/spec/sync/peers.yaml, Projected: this device's own leases, as its answers carried
    /// them, presented to every room's links; their key is the deployment's.
    pub(crate) fn present(&mut self, leases: &[Vec<u8>]) {
        if let Some(key) = leases
            .iter()
            .find_map(|lease| Leased::decode(lease).map(|leased| leased.key))
        {
            self.deployment = Some(key);
        }
        for room in self.held.values_mut() {
            room.stream.present(leases.to_vec());
        }
    }

    /// At a turn's end: every frame the rooms took or wrote kept in the store, the store synced
    /// where a stream fenced a burst carrying its own before the bytes queued after the fence
    /// (docs/spec/storage/durability.md, Marker), each message on its room's stream, and the
    /// leases links presented filed under the deployment's key.
    pub(crate) fn drain(
        &mut self,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        for effect in self.effects.drain(..) {
            outbox.effect(&effect);
        }
        for (audience, room) in &mut self.held {
            room.stream.persist(store)?;
            let effects: Vec<Out> = room.stream.effects().collect();
            for effect in effects {
                match effect {
                    Out::Fence => store.replica().fence()?,
                    Out::Send { link, message } => match self.carried.get(&link) {
                        Some(carried) => outbox.effect(&CoreEffect::Transmit {
                            link: carried.link,
                            channel: carried.stream,
                            bytes: room.stream.encode(&message),
                        }),
                        None => self.unsent = self.unsent.saturating_add(1),
                    },
                    Out::Refuse { link } | Out::Fault { link } => {
                        if let Some(carried) = self.carried.get(&link) {
                            outbox.effect(&CoreEffect::Unlink {
                                link: carried.link,
                                refusal: Some("identity".to_owned()),
                            });
                        }
                    }
                    Out::Leased { account, lease } => {
                        if self.deployment == Some(lease.key) {
                            self.leases
                                .entry(audience.clone())
                                .or_default()
                                .entry(account)
                                .or_default()
                                .push(*lease);
                        }
                    }
                    Out::Dial { .. } => self.unsent = self.unsent.saturating_add(1),
                }
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Observed: each room author's route, `held`, `heard` and `via`,
    /// with its room, the audience row's id, and its member, the account and device places.
    pub(crate) fn routes(&self) -> Vec<PeersRoute> {
        self.held
            .iter()
            .flat_map(|((_, row), room)| {
                room.stream
                    .routes()
                    .into_iter()
                    .map(|(author, route)| PeersRoute {
                        author: 0,
                        link: route.via,
                        leaving: false,
                        held: i64::from(route.held),
                        heard: i64::from(route.heard),
                        room: Some(row.clone()),
                        member: Some(PeersPlace {
                            account: author.account,
                            device: author.device,
                        }),
                    })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each membership removal pending at this device, with
    /// the count of the room's member devices whose frames show they hold it.
    pub(crate) fn removals(&self) -> Vec<PeersRemoval> {
        self.held
            .iter()
            .flat_map(|((table, row), room)| {
                room.stream
                    .removals()
                    .into_iter()
                    .map(|(account, holders)| PeersRemoval {
                        table: table.clone(),
                        row: row.clone(),
                        account,
                        holders,
                    })
            })
            .collect()
    }
}
