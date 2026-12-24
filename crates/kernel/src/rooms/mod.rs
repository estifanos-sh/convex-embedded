//! docs/spec/sync/peers.yaml, Room, Projected, Observed; docs/spec/storage/durability.md, Marker

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::broken::{Broken, Took};
use binding::{
    CoreEffect, PeersDevice, PeersLink, PeersPart, PeersPlace, PeersRemoval, PeersRoom, PeersRoute,
    PeersScope, PeersUser,
};
use remote::Home;
use remote::link::fingers::Route;
use remote::link::room::{
    Author, Device, Era, Member, Moved, Out, Principal, Room as Order, Stream, frames, units,
};
use storage::{EmbeddedStore, Owed, StorageError};

use value::{Digest, Hex, Reader, RowId, Value, Writer};

use crate::outbox::Outbox;
use crate::sealer::Seated;

mod account;
#[cfg(feature = "counters")]
mod bench;
mod held;
mod links;
mod placed;
mod places;
mod report;

pub(crate) use self::account::Approval;
#[cfg(feature = "counters")]
pub use self::bench::Bench;
#[cfg(feature = "counters")]
pub use self::placed::{LANDED, VISITED};
pub(crate) use self::places::{Place, Seats};
#[cfg(feature = "counters")]
pub use self::report::REPORTS;

/// docs/spec/sync/peers.yaml, Room
type Audience = (String, String);

/// docs/spec/sync/peers.yaml, Scope
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    Account { root: Digest },
    Audience { audience: Audience },
}

impl Scope {
    fn ordered(&self) -> remote::link::room::Scope {
        match self {
            Self::Account { root } => remote::link::room::Scope::Account { root: *root },
            Self::Audience { audience } => remote::link::room::Scope::Audience {
                audience: audience.1.clone(),
            },
        }
    }
}

/// docs/spec/sync/peers.yaml, Dialed
#[derive(Clone, Copy)]
pub enum Reach<'a> {
    Closed,
    Open(Option<&'a str>),
}

/// docs/spec/sync/peers.yaml, Room
pub(crate) fn stored(
    store: &storage::Step<'_>,
    table: &str,
    row: &str,
) -> Result<Option<Value>, StorageError> {
    match filed(store, table, row)? {
        Some(id) => store.doc().image(table, &id),
        None => Ok(None),
    }
}

/// docs/spec/sync/peers.yaml, Room
fn filed(
    store: &storage::Step<'_>,
    table: &str,
    row: &str,
) -> Result<Option<String>, StorageError> {
    RowId::decode(row)
        .map(|id| {
            store
                .id()
                .resolve(table, id)
                .map(|filing| filing.id().to_owned())
        })
        .transpose()
}

struct Room {
    root: Digest,
    members: Vec<Member>,
    /// docs/spec/sync/peers.yaml, Observed
    users: BTreeMap<Digest, String>,
    stream: Stream,
    /// docs/spec/sync/peers.yaml, Room
    carriers: BTreeSet<u32>,
}

#[must_use]
#[derive(Default)]
pub(crate) struct Delta(Vec<(Scope, remote::link::room::Delta)>);

impl Room {
    /// docs/spec/sync/peers.yaml, Room; docs/spec/principles.yaml, Cost
    fn shared(&self, me: &[u8; 32]) -> bool {
        self.members
            .iter()
            .flat_map(|member| &member.devices)
            .any(|device| device.key != *me)
    }

    fn member(&self, author: Author) -> Option<(&Member, &Device)> {
        self.members.iter().find_map(|member| {
            let device = member
                .devices
                .iter()
                .find(|device| device.author == author)?;
            Some((member, device))
        })
    }

    fn holder(&self, key: &[u8; 32]) -> Option<&Member> {
        self.members
            .iter()
            .find(|member| member.devices.iter().any(|device| device.key == *key))
    }

    /// docs/spec/sync/peers.yaml, Observed
    fn device(&self, author: Author) -> Option<PeersDevice> {
        let (member, device) = self.member(author)?;
        Some(PeersDevice {
            user: self.users.get(&member.root)?.clone(),
            device: Hex::encode(&device.key),
        })
    }

    /// docs/spec/sync/peers.yaml, Room
    fn seats(&self, key: &[u8; 32]) -> bool {
        self.holder(key).is_some()
    }
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone)]
struct Carried {
    link: u32,
    stream: u32,
    scope: Scope,
}

/// docs/spec/sync/peers.yaml, Room
struct Link {
    key: [u8; 32],
    side: Side,
    channels: BTreeMap<u32, Channel>,
    /// docs/spec/sync/peers.yaml, Bounded
    parked: BTreeSet<u32>,
}

/// docs/spec/sync/peers.yaml, Room
enum Side {
    Dialed(VecDeque<Scope>),
    Accepted,
}

/// docs/spec/sync/peers.yaml, Room, Bounded
enum Channel {
    Unnamed(Vec<u8>),
    Parked { name: String, bytes: Vec<u8> },
    Carried(u32),
}

impl Channel {
    fn parked(&self) -> usize {
        match self {
            Self::Parked { name, bytes } => 1 + name.len() + bytes.len(),
            Self::Unnamed(_) | Self::Carried(_) => 0,
        }
    }
}

/// docs/spec/sync/peers.yaml, Dialed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dial {
    Asked,
    Dialed(Option<u32>),
    Unasked(Option<u32>),
    Refused,
}

/// docs/spec/sync/peers.yaml, Dialed
fn unasked(wanted: &mut BTreeMap<[u8; 32], Dial>, asks: &dyn Fn(&[u8; 32]) -> bool) {
    wanted.retain(|key, dial| {
        if asks(key) {
            return true;
        }
        match *dial {
            Dial::Asked | Dial::Refused => false,
            Dial::Dialed(link) | Dial::Unasked(link) => {
                *dial = Dial::Unasked(link);
                true
            }
        }
    });
}

/// docs/spec/sync/peers.yaml, Room
struct Seat {
    me: [u8; 32],
    seed: seal::Seed,
}

impl Seat {
    fn decode((key, secret): (&[u8; 32], &[u8; 32])) -> Option<Self> {
        seal::Seed::take(secret.to_vec())
            .filter(|seed| seed.key() == *key)
            .map(|seed| Self { me: *key, seed })
    }
}

#[derive(Default)]
pub(crate) struct Rooms {
    held: held::Held,
    /// docs/spec/sync/peers.yaml, Room
    places: places::Places,
    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) audiences: Arc<BTreeMap<String, binding::AudienceDef>>,
    links: BTreeMap<u32, Link>,
    /// docs/spec/sync/peers.yaml, Room
    carried: BTreeMap<u32, Carried>,
    next: u32,
    effects: Vec<CoreEffect>,
    /// docs/spec/storage/durability.md, Marker
    fenced: Option<(u32, u64)>,
    seat: Option<Seat>,
    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) unsent: u64,
    /// docs/spec/sync/peers.yaml, Homes
    asks: BTreeMap<String, Vec<[u8; 32]>>,
    unhanded: BTreeSet<String>,
    homes: BTreeMap<[u8; 32], Option<String>>,
    /// docs/spec/sync/peers.yaml, Dialed
    wanted: BTreeMap<[u8; 32], Dial>,
    /// docs/spec/sync/peers.yaml, Dialed
    redial: bool,
    dials_owed: bool,
    /// docs/spec/sync/peers.yaml, Homes
    moved: bool,
    /// docs/spec/sync/peers.yaml, Observed
    reported: report::Reported,
    /// docs/spec/sync/keys.yaml, Leave
    convicts: report::Convicts,
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    told: Option<crate::sealer::Seen>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    untold: BTreeSet<Digest>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) refusal: Option<&'static str>,
    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) principal: Option<String>,
    /// docs/spec/sync/peers.yaml, Carried
    custodied: Option<i64>,
    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/storage/end.md, Failed
    unanswered: Unanswered,
    /// docs/spec/sync/peers.yaml, Committed; docs/spec/storage/end.md, Failed
    unshown: Moved,
    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Owner
    #[cfg(feature = "counters")]
    pub(crate) miswritten: Option<[u8; 32]>,
}

/// docs/spec/sync/peers.yaml, Keyrings
#[derive(Default)]
struct Unanswered {
    tips: VecDeque<(Scope, u32, Vec<remote::link::wire::Tip>, bool)>,
    ranges: VecDeque<(Scope, u32, [u8; 32], Vec<remote::link::senders::Range>)>,
}

impl Rooms {
    pub(crate) fn publish(&mut self, landing: Delta) {
        for (scope, landing) in landing.0 {
            self.held.publish(&scope, landing);
        }
    }

    /// docs/spec/sync/peers.yaml, Lent; docs/spec/principles.yaml, Cost
    fn event<T>(
        &mut self,
        store: &storage::Step<'_>,
        only: Option<&BTreeSet<Scope>>,
        work: impl FnOnce(
            &storage::room::Event<'_, '_>,
            &mut [(Scope, remote::link::room::Draft<'_>)],
            Option<&seal::Seed>,
        ) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut streams: Vec<_> = match only {
            Some(only) => only
                .iter()
                .filter_map(|scope| {
                    let room = self.held.get(scope)?;
                    Some((scope.clone(), room.stream.reading()))
                })
                .collect(),
            None => self
                .held
                .iter()
                .map(|(scope, room)| (scope.clone(), room.stream.reading()))
                .collect(),
        };
        let result = store.rooms().event(|event| {
            work(
                event,
                &mut streams,
                self.seat.as_ref().map(|seat| &seat.seed),
            )
        })?;
        let landing = Delta(
            streams
                .into_iter()
                .map(|(scope, reading)| (scope, reading.finish()))
                .collect(),
        );
        self.publish(landing);
        Ok(result)
    }

    pub(crate) fn drive(
        &mut self,
        store: &EmbeddedStore,
        covers: Option<&dyn storage::room::Covers>,
        broken: &mut Broken,
    ) {
        for scope in self.held.due() {
            let Some(room) = self.held.visit(&scope) else {
                continue;
            };
            let pending: Vec<_> = room.stream.pending().collect();
            for link in pending {
                let Some(owed) = room.stream.incoming(link) else {
                    continue;
                };
                match broken.step(store, owed, &mut &room.stream, |input, stream, _| {
                    stream.read_incoming(link, input, covers)
                }) {
                    Took::Landed(input, (moved, landing)) => {
                        room.stream.returned_incoming(link, Owed::Fresh(input));
                        room.stream.publish(landing);
                        self.unshown.join(moved);
                    }
                    Took::Owed(owed) | Took::Refused { owed, .. } => {
                        room.stream.returned_incoming(link, owed);
                        return;
                    }
                    Took::Answer(_) | Took::Broke => return,
                }
            }
            self.held.settle(&scope);
        }
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn framing(&self) -> bool {
        self.seat.is_some() && !self.held.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn stand(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        seats: Seats,
        stood: Option<(&[u8; 32], &[u8; 32])>,
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<Moved, StorageError> {
        self.seat = stood.and_then(Seat::decode);
        self.restand();
        let mut asked = BTreeSet::new();
        let mut opened = false;
        for (place, seat) in self.places.moved(seats) {
            let (Some(mut seat), Some(stood)) = (seat, stood) else {
                self.places.place(place, None);
                continue;
            };
            if self
                .held
                .get(&seat.scope)
                .is_none_or(|room| room.root != seat.root)
            {
                self.enter((store, step), &mut seat, stood, covers)?;
                opened = true;
            }
            let Some(room) = self.held.lend(&seat.scope) else {
                continue;
            };
            if room.members != seat.members || room.stream.me() != Some(seat.me) {
                // docs/spec/sync/peers.yaml, Dialed
                let seated: BTreeSet<&[u8; 32]> = room
                    .members
                    .iter()
                    .flat_map(|member| &member.devices)
                    .map(|device| &device.key)
                    .collect();
                self.redial |= seat
                    .members
                    .iter()
                    .flat_map(|member| &member.devices)
                    .any(|device| !seated.contains(&device.key));
                self.unshown
                    .join(room.stream.seat(seat.me, &seat.members, covers)?);
                let moved = self.places.seat(&seat.scope, &room.members, &seat.members);
                room.members = seat.members;
                if let Some(gone) = moved {
                    for key in &gone {
                        self.homes.remove(key);
                    }
                    self.moved = true;
                }
            }
            room.users = seat.users;
            self.unshown.join(Self::follow(
                (self.seat.as_ref().map(|seat| &seat.seed), covers),
                room,
                &seat.log,
                &seat.removed,
                &seat.withheld,
                &seat.deleted,
                seat.read,
            )?);
            self.places.place(place, Some(&seat.scope));
            asked.insert(seat.scope);
        }
        while let Some(scope) = self.places.vacated() {
            asked.remove(&scope);
            self.leave(step, &scope)?;
        }
        self.ask(&asked);
        let roots = asked
            .iter()
            .filter_map(|scope| self.held.get(scope))
            .map(|room| Hex::encode(&room.root))
            .collect();
        for (key, home) in self.housed(step, &roots)? {
            if self.homes.get(&key) != Some(&home) {
                self.homes.insert(key, home);
                self.redial = true;
            }
        }
        let moved = self.unpark(&asked);
        self.unshown.join(moved);
        if opened && covers.is_none() {
            let moved = self.down(step)?;
            self.unshown.join(moved);
        }
        Ok(std::mem::take(&mut self.unshown))
    }

    /// docs/spec/sync/peers.yaml, Room
    fn enter(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        seat: &mut Seated,
        stood: (&[u8; 32], &[u8; 32]),
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(), StorageError> {
        let (stream, shown) = self.opened(store, seat, stood, covers)?;
        self.unshown.join(shown);
        if let Some(old) = self.held.lend(&seat.scope) {
            Self::release(
                step,
                &mut old.stream,
                &self.carried,
                (&mut self.effects, &mut self.fenced),
                &mut self.unsent,
            )?;
        }
        self.untold.insert(seat.root);
        let old = self.held.get(&seat.scope);
        self.places
            .rooted(&seat.scope, old.map(|room| room.root), Some(seat.root));
        if let Some(old) = old {
            Self::unask((&mut self.asks, &mut self.unhanded), &old.root);
        }
        let seated = self.places.seat(
            &seat.scope,
            old.map_or_default(|room| room.members.as_slice()),
            &seat.members,
        );
        let carriers = old.map_or_default(|room| room.carriers.clone());
        self.unhome(seated);
        self.held.insert(
            seat.scope.clone(),
            Room {
                root: seat.root,
                members: seat.members.clone(),
                users: seat.users.clone(),
                stream,
                carriers,
            },
        );
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Overlaid
    fn leave(&mut self, step: &storage::Step<'_>, scope: &Scope) -> Result<(), StorageError> {
        let moved = self.unseat(step, scope)?;
        self.unshown.join(moved);
        self.unreport(scope);
        if let Some(room) = self.held.remove(scope) {
            self.places.rooted(scope, Some(room.root), None);
            Self::unask((&mut self.asks, &mut self.unhanded), &room.root);
            let seated = self.places.seat(scope, &room.members, &[]);
            self.unhome(seated);
            for handle in room.carriers {
                self.uncarry(handle);
            }
        }
        self.places.left(scope);
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room
    fn opened(
        &self,
        store: &Arc<EmbeddedStore>,
        seat: &mut Seated,
        (key, secret): (&[u8; 32], &[u8; 32]),
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(Stream, Moved), StorageError> {
        let mut stream = Stream::new(
            (Arc::clone(store), seat.scope.ordered()),
            seat.root,
            *key,
            seat.me,
            secret,
            &seat.members,
            (
                std::mem::take(&mut seat.tables),
                std::rc::Rc::clone(&seat.rule),
            ),
        );
        let mut moved = Self::logged(&mut stream, &seat.before, &seat.log, covers)?;
        moved.join(stream.restore(covers)?.1);
        let held = self.held.get(&seat.scope);
        for handle in held.into_iter().flat_map(|room| &room.carriers) {
            if let Some(link) =
                (self.carried.get(handle)).and_then(|carried| self.links.get(&carried.link))
            {
                stream.join(*handle, &link.key);
            }
        }
        stream.dial();
        Ok((stream, moved))
    }

    /// docs/spec/sync/peers.yaml, Room, Overlaid
    fn unseat(&mut self, store: &storage::Step<'_>, scope: &Scope) -> Result<Moved, StorageError> {
        let Some(room) = self.held.lend(scope) else {
            return Ok(Moved::default());
        };
        Self::release(
            store,
            &mut room.stream,
            &self.carried,
            (&mut self.effects, &mut self.fenced),
            &mut self.unsent,
        )?;
        if self.seat.is_none() {
            return Ok(Moved::default());
        }
        let only = BTreeSet::from([scope.clone()]);
        self.event(store, Some(&only), |event, streams, _| {
            let Some((_, reading)) = streams.iter_mut().find(|(at, _)| at == scope) else {
                return Ok(Moved::default());
            };
            let name = reading.name().to_owned();
            let ((again, me), mut moved) =
                reading.lend_in(event, |_, order| (order.met(), order.room.me()))?;
            moved.join(reading.unseat_in(event)?);
            let again: Vec<(String, String)> = again.into_iter().collect();
            moved.unprinted.extend(event.clear(&name, me, &again)?);
            Ok(moved)
        })
    }

    /// docs/spec/storage/durability.md, Marker, Savepoint
    fn release(
        store: &storage::Step<'_>,
        stream: &mut Stream,
        carried: &BTreeMap<u32, Carried>,
        (effects, fenced): (&mut Vec<CoreEffect>, &mut Option<(u32, u64)>),
        unsent: &mut u64,
    ) -> Result<Vec<[u8; 32]>, StorageError> {
        let mut dials = Vec::new();
        if stream.fencing() {
            let fence = store.wal().fence_after()?;
            *fenced = Some((store.replica().sends()?, fence));
        }
        let outs: Vec<Out> = stream.effects().collect();
        for out in outs {
            let refusal = out.refusal().map(str::to_owned);
            match out {
                Out::Fence => {}
                Out::Send { link, message } => match carried.get(&link) {
                    Some(carried) => effects.push(CoreEffect::Transmit {
                        link: carried.link,
                        channel: carried.stream,
                        bytes: stream.encode(&message),
                    }),
                    None => *unsent = unsent.saturating_add(1),
                },
                Out::Refuse { link } | Out::Fault { link } | Out::Undecoded { link } => {
                    if let Some(carried) = carried.get(&link) {
                        effects.push(CoreEffect::Unlink {
                            link: carried.link,
                            refusal,
                        });
                    }
                }
                Out::Dial { key } => dials.push(key),
            }
        }
        Ok(dials)
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/sync/peers.yaml, Forked
    pub(crate) fn clear(&mut self) -> Vec<(String, Author)> {
        let anchors = self
            .held
            .values()
            .filter_map(|room| Some((room.stream.name().to_owned(), room.stream.me()?)))
            .collect();
        for (at, link) in &mut self.links {
            let opened = matches!(&link.side, Side::Dialed(opening) if !opening.is_empty());
            if opened || !link.channels.is_empty() {
                self.effects.push(CoreEffect::Unlink {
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
        self.carried.clear();
        let cleared: Vec<Scope> = self.held.keys().cloned().collect();
        self.held.clear();
        self.unhanded
            .extend(std::mem::take(&mut self.asks).into_keys());
        self.dials_owed = false;
        self.unshown = Moved::default();
        unasked(&mut self.wanted, &|_| false);
        self.told = None;
        self.untold.clear();
        self.places = places::Places::default();
        for scope in cleared {
            self.unreport(&scope);
        }
        anchors
    }

    /// docs/spec/sync/peers.yaml, Homes
    fn unhome(&mut self, seated: Option<BTreeSet<[u8; 32]>>) {
        let Some(gone) = seated else {
            return;
        };
        for key in &gone {
            self.homes.remove(key);
        }
        self.moved = true;
    }

    /// docs/spec/sync/peers.yaml, Homes
    fn unask(
        (asks, unhanded): (&mut BTreeMap<String, Vec<[u8; 32]>>, &mut BTreeSet<String>),
        root: &Digest,
    ) {
        let root = Hex::encode(root);
        if asks.remove(&root).is_some() {
            unhanded.insert(root);
        }
    }

    /// docs/spec/sync/peers.yaml, Homes
    fn ask(&mut self, scopes: &BTreeSet<Scope>) {
        let me = self.seat.as_ref().map(|seat| seat.me);
        for scope in scopes {
            let (Scope::Audience { .. }, Some(room)) = (scope, self.held.get(scope)) else {
                continue;
            };
            let own = me.and_then(|me| room.holder(&me)).map(|member| member.root);
            let mut keys: Vec<[u8; 32]> = room
                .members
                .iter()
                .filter(|member| Some(member.root) != own)
                .flat_map(|member| member.devices.iter().map(|device| device.key))
                .collect();
            keys.sort_unstable();
            keys.dedup();
            if keys.is_empty() {
                Self::unask((&mut self.asks, &mut self.unhanded), &room.root);
                continue;
            }
            let ring = Hex::encode(&room.root);
            if self.asks.get(&ring) != Some(&keys) {
                self.unhanded.insert(ring.clone());
                self.asks.insert(ring, keys);
            }
        }
        let places = &self.places;
        unasked(&mut self.wanted, &|key| places.holding(key).is_some());
    }

    /// docs/spec/sync/peers.yaml, Released, Unsigned
    pub(crate) fn settled(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
        (mutation_id, rejected): (&str, bool),
        framed: Option<&[(String, Vec<u32>)]>,
    ) -> Result<Moved, StorageError> {
        self.decided(store, principal, Some((mutation_id, rejected)), framed)
    }

    /// docs/spec/sync/peers.yaml, Unproved, Carried
    pub(crate) fn refused(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
    ) -> Result<Moved, StorageError> {
        self.decided(store, principal, None, None)
    }

    fn decided(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
        settlement: Option<(&str, bool)>,
        framed: Option<&[(String, Vec<u32>)]>,
    ) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let framed: Option<BTreeMap<Scope, &[u32]>> = framed.map(|rooms| {
            let named = rooms
                .iter()
                .filter_map(|(room, units)| Some((self.held.named(room)?.0, units)));
            named
                .map(|(scope, units)| (scope.clone(), units.as_slice()))
                .collect()
        });
        let only = framed.as_ref().map(|rooms| rooms.keys().cloned().collect());
        self.event(store, only.as_ref(), |event, streams, seed| {
            let mut moved = Moved::default();
            for (scope, stream) in streams {
                let units = framed.as_ref().and_then(|rooms| rooms.get(scope).copied());
                let units = units.unwrap_or_default();
                moved.join(
                    stream
                        .lend_in(event, |stream, order| {
                            if let Some((mutation, rejected)) = settlement {
                                order.room.claims_mut().settle(mutation, rejected);
                                if units.is_empty() {
                                    order.room.answered(&principal.writer, principal.counter);
                                    return;
                                }
                            }
                            let Some(seed) = seed else {
                                return;
                            };
                            let sign = &mut |said: &[u8]| seed.said(said);
                            if settlement.is_some() {
                                stream.settled(order, principal, units, sign);
                            } else {
                                stream.refused(order, principal, sign);
                            }
                        })?
                        .1,
                );
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Room
    fn unpark(&mut self, seated: &BTreeSet<Scope>) -> Moved {
        let dialed: Vec<(u32, Vec<Scope>)> = self
            .links
            .iter()
            .filter(|(_, link)| matches!(link.side, Side::Dialed(_)))
            .filter_map(|(at, link)| Some((*at, self.places.holding(&link.key)?)))
            .map(|(at, holding)| (at, seated.intersection(holding).cloned().collect()))
            .collect();
        for (link, scopes) in dialed {
            self.open(link, scopes);
        }
        let seated: Vec<(u32, u32, Scope)> = self
            .links
            .iter()
            .flat_map(|(at, link)| {
                link.parked
                    .iter()
                    .filter_map(|stream| link.channels.get_key_value(stream))
                    .map(move |(stream, channel)| (*at, *stream, link.key, channel))
            })
            .filter_map(|(link, stream, key, channel)| {
                let Channel::Parked { name, .. } = channel else {
                    return None;
                };
                let (scope, room) = self.held.named(name)?;
                room.seats(&key).then(|| (link, stream, scope.clone()))
            })
            .collect();
        let mut moved = Moved::default();
        for (link, stream, scope) in seated {
            if let Some(bytes) = self.unparked(link, stream) {
                moved.join(self.carry(link, stream, scope));
                if !bytes.is_empty() {
                    moved.join(self.received(link, stream, &bytes));
                }
            }
        }
        moved
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) fn asks(&mut self) -> Vec<Home> {
        std::mem::take(&mut self.unhanded)
            .into_iter()
            .map(|root| Home {
                keys: self.asks.get(&root).cloned().unwrap_or_default(),
                root,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) fn unhanded(&mut self) {
        self.unhanded.extend(self.asks.keys().cloned());
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) const fn moved(&mut self) -> bool {
        std::mem::replace(&mut self.moved, false)
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) fn keys(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        self.places
            .devices()
            .copied()
            .filter(|device| self.seat.as_ref().is_none_or(|seat| seat.me != *device))
    }

    /// docs/spec/sync/peers.yaml, Scope, Observed
    pub(crate) fn accounted(&self) -> u32 {
        let links: BTreeSet<u32> = self
            .held
            .accounts()
            .flat_map(|(_, room)| &room.carriers)
            .filter_map(|handle| Some(self.carried.get(handle)?.link))
            .collect();
        u32::try_from(links.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) fn devices(&self) -> Vec<([u8; 32], Option<String>, Option<PeersLink>)> {
        self.held
            .accounts()
            .flat_map(|(_, room)| room.members.iter())
            .flat_map(|member| member.devices.iter().map(|device| device.key))
            .filter(|device| self.seat.as_ref().is_none_or(|seat| seat.me != *device))
            .map(|device| {
                let link = self
                    .links
                    .iter()
                    .find(|(_, link)| link.key == device)
                    .map(|(at, link)| Self::lived(*at, link));
                (device, self.homes.get(&device).cloned().flatten(), link)
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) fn strangers(&self) -> Vec<PeersLink> {
        self.links
            .iter()
            .filter(|(_, link)| !self.seats(&link.key))
            .map(|(at, link)| Self::lived(*at, link))
            .collect()
    }

    fn lived(at: u32, link: &Link) -> PeersLink {
        PeersLink {
            link: at,
            key: link.key.to_vec(),
            dialed: matches!(link.side, Side::Dialed(_)),
            state: if link
                .channels
                .values()
                .any(|channel| matches!(channel, Channel::Carried(_)))
            {
                "opened"
            } else {
                "linked"
            }
            .to_owned(),
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) const fn reach(&mut self) {
        self.redial = true;
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) fn rehome(&mut self, store: &storage::Step<'_>) -> Result<(), StorageError> {
        let roots = self.asks.keys().cloned().collect();
        let homes = self.housed(store, &roots)?;
        if homes != self.homes {
            self.homes = homes;
            self.redial = true;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Homes; docs/spec/principles.yaml, Cost
    fn housed(
        &self,
        store: &storage::Step<'_>,
        roots: &BTreeSet<String>,
    ) -> Result<BTreeMap<[u8; 32], Option<String>>, StorageError> {
        let mut homes = BTreeMap::new();
        for root in roots {
            if self.asks.contains_key(root) {
                homes.extend(store.book().homes(root)?);
            }
        }
        if let Some(principal) = &self.principal
            && self
                .held
                .keys()
                .next()
                .is_some_and(|scope| matches!(scope, Scope::Account { .. }))
        {
            homes.extend(
                store
                    .book()
                    .wanted(principal)?
                    .into_iter()
                    .map(|(key, member)| (key, member.relay)),
            );
        }
        Ok(homes)
    }
}
