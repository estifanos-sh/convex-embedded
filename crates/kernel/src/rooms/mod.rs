//! The device's rooms (docs/spec/sync/peers.yaml, Room, Projected, Observed): one session for each
//! audience this device trusts whose verified log admits its account, its members and this device's
//! room author read from the logs its keys verified alone, never from a directory row. A record's
//! room frame is built and signed by the device key in the commit of its write, one for each room
//! the record wrote rows of, carrying nothing of another table or room; a frame crosses whole to
//! every member, for the room is the boundary of what crosses between them, and never to an account
//! a membership delete this device holds removed. Every frame a room holds is kept in the store
//! in the transaction of the event that takes or writes it, an own frame in the commit of its
//! write, and taken again as the room opens (docs/spec/storage/durability.md, Marker), and an
//! ordered `Remove` the logs hold decides the removed account's frames.
//!
//! Each room is a stream of its own on the endpoint's one link between two keys (Room): the
//! link's dialer opens one for each room whose members name the far key and writes the room's id
//! on it first; the acceptor takes a stream whose first bytes name a room it holds, and a stream
//! naming a room past the id bound refuses its link `limit`. A link whose key no principal member
//! but a room member holds is the rooms' alone: the session never takes it.
//!
//! A room member of another principal is dialed by the book as a principal member is: its home
//! relay is the one the directory answered this room's ask with (Homes), and the core dials it on
//! the events that can make it reachable (Dialed).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use binding::{
    CoreEffect, PeersDevice, PeersLink, PeersPlace, PeersRemoval, PeersRoom, PeersRoute, PeersUser,
};
use remote::Home;
use remote::link::fingers::Route;
use remote::link::room::{
    Author, Device, Era, Member, Out, Principal, Room as Order, Stream, frames, units,
};
use storage::{EmbeddedStore, StorageError};

use value::{Digest, Hex, Reader, RowId, Value, Writer};

use crate::outbox::Outbox;
use crate::sealer::Seated;

mod account;
#[cfg(feature = "counters")]
mod bench;
mod links;
mod marker;
mod placed;
mod report;

pub(crate) use self::account::Approval;
#[cfg(feature = "counters")]
pub use self::bench::Bench;
#[cfg(feature = "counters")]
pub use self::report::REPORTS;

/// An audience row: its table and hosted id.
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

/// The endpoint as the rooms' dials see it: closed, or open at its relay where it has one.
#[derive(Clone, Copy)]
pub enum Reach<'a> {
    Closed,
    Open(Option<&'a str>),
}

/// What the store holds of a row by its table and hosted id: its value, none while it holds none.
pub(crate) type Image<'a> = &'a dyn Fn(&str, &str) -> Result<Option<Value>, StorageError>;

/// [`Image`] over the store: the row's id resolved to the one the store files it under.
pub(crate) fn stored(
    store: &EmbeddedStore,
    table: &str,
    row: &str,
) -> Result<Option<Value>, StorageError> {
    match filed(store, table, row) {
        Some(id) => store.doc().image(table, &id),
        None => Ok(None),
    }
}

/// The id the store files the row `row` of `table` under, by whichever id names it.
fn filed(store: &EmbeddedStore, table: &str, row: &str) -> Option<String> {
    RowId::decode(row)
        .and_then(|id| store.id().resolve(table, id).ok())
        .map(|filing| filing.id().to_owned())
}

struct Room {
    root: Digest,
    members: Vec<Member>,
    /// The user each member account's verified log roots, by its root.
    users: BTreeMap<Digest, String>,
    stream: Stream,
}

impl Room {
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

    /// docs/spec/sync/peers.yaml, Observed: the room author `author` as the report names a device,
    /// its user and its key, where the logs seat it.
    fn device(&self, author: Author) -> Option<PeersDevice> {
        let (member, device) = self.member(author)?;
        Some(PeersDevice {
            user: self.users.get(&member.root)?.clone(),
            device: Hex::encode(&device.key),
        })
    }

    /// Whether its members name the device `key`.
    fn seats(&self, key: &[u8; 32]) -> bool {
        self.holder(key).is_some()
    }
}

/// A room's stream on a link: the link, its stream, and the room.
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

/// docs/spec/sync/peers.yaml, Dialed: a dial out holds the link the endpoint began for it, none
/// until the endpoint's `Dialed` names one; that link's open or end ends the dial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dial {
    Asked,
    Dialed(Option<u32>),
    Unasked(Option<u32>),
}

/// docs/spec/sync/peers.yaml, Dialed
fn unasked(wanted: &mut BTreeMap<[u8; 32], Dial>, asks: &dyn Fn(&[u8; 32]) -> bool) {
    wanted.retain(|key, dial| {
        if asks(key) {
            return true;
        }
        match *dial {
            Dial::Asked => false,
            Dial::Dialed(link) | Dial::Unasked(link) => {
                *dial = Dial::Unasked(link);
                true
            }
        }
    });
}

#[derive(Default)]
pub(crate) struct Rooms {
    held: BTreeMap<Scope, Room>,
    links: BTreeMap<u32, Link>,
    /// Each room stream by the handle its room's `Stream` names it as.
    carried: BTreeMap<u32, Carried>,
    next: u32,
    effects: Vec<CoreEffect>,
    marker: marker::Marker,
    seed: Option<seal::Seed>,
    /// Messages and dials the streams asked for that no link or book address carries: a member
    /// no principal link reaches and no directory row homes (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) unsent: u64,
    /// docs/spec/sync/peers.yaml, Homes: each held room's ask of its co-members' home relays, and
    /// the relays the book holds for them.
    asks: Vec<Home>,
    homes: BTreeMap<[u8; 32], Option<String>>,
    /// docs/spec/sync/peers.yaml, Dialed
    wanted: BTreeMap<[u8; 32], Dial>,
    /// docs/spec/sync/peers.yaml, Dialed: the keys whose end refused this device's link
    /// `identity`, its logs not seating this device, and what the rooms' logs held then: such a
    /// key is dialed again once they move, never on the link's end alone, which would dial it
    /// again at once.
    refused: BTreeSet<[u8; 32]>,
    standing: Vec<(Scope, usize, usize, usize, usize)>,
    /// An event that can make a member reachable came since the streams last asked their dials
    /// (docs/spec/sync/peers.yaml, Dialed).
    redial: bool,
    /// The rooms' members moved since the wanted keys were last browsed for.
    moved: bool,
    /// docs/spec/sync/peers.yaml, Released: whether the lane was down at the last render. A row
    /// whose answer landed since shows this device's own writes alone over that answer until the
    /// device is offline again, which its projection record keeps (`storage::types::Standing`):
    /// the first render of a process finds the lane down since its last, so every row a crash
    /// left so shows its frames again once the device is offline.
    offline: bool,
    /// The rows an own record's room rank moved since the last render, which the watches reading
    /// them run again over (docs/spec/sync/peers.yaml, Ranked).
    ranked: Vec<(String, String)>,
    /// docs/spec/sync/peers.yaml, Released, Ranked: the room records the renders placed in held
    /// fields and those they saw leave since the driver last took them.
    pending: Vec<storage::PlacedHeld>,
    left: Vec<storage::LeftHeld>,
    /// docs/spec/sync/peers.yaml, Observed: the report as the rooms stood when it was last built,
    /// none once an input moved them since.
    reported: Option<report::Reported>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings: the sealer's keeps the streams were last told
    /// the tips of, none since a stream opened.
    told: Option<u64>,
    /// The device key the rooms were last seated at.
    me: [u8; 32],
    /// docs/spec/sync/peers.yaml, Observed: why the latest link was refused, until an account
    /// scope's stream opens.
    pub(crate) refusal: Option<&'static str>,
    /// The principal the device's directory row lists it under, whose rows home the account
    /// scope's devices (docs/spec/sync/peers.yaml, Homes).
    pub(crate) principal: Option<String>,
    /// docs/spec/sync/peers.yaml, Carried: the last queued push custody handed, by its commit
    /// sequence and mutation id.
    custodied: Option<(i64, String)>,
}

impl Rooms {
    /// Whether a room is held, so a commit has a room to frame its record in.
    pub(crate) fn framing(&self) -> bool {
        self.seed.is_some() && !self.held.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn owes(&self) -> bool {
        !self.ranked.is_empty() || self.held.values().any(|room| room.stream.owes())
    }

    /// The rooms the keys seat this device `key` in now: each opened with the frames the store
    /// kept of it taken again, its members followed as the logs move them, a delete it holds
    /// withholding at once and each ordered `Remove` deciding its account's frames; a room it is no
    /// longer seated in closed. A room opened again on a successor root takes the streams its
    /// links already carry, so a succession keeps every live link (docs/spec/sync/peers.yaml, Room). `secret` is the device's seed, which signs its frames and keys
    /// each room's witness order.
    pub(crate) fn stand(
        &mut self,
        store: &Arc<EmbeddedStore>,
        seated: Vec<Seated>,
        key: &[u8; 32],
        secret: &[u8; 32],
        marker: Option<String>,
    ) -> Result<(), StorageError> {
        self.reported = None;
        self.seed = seal::Seed::take(secret.to_vec()).filter(|seed| seed.key() == *key);
        self.marker.name(marker);
        self.restand(&seated);
        let mut kept = BTreeMap::new();
        for mut seat in seated {
            let mut room = match self.held.remove(&seat.scope) {
                Some(mut room) if room.root == seat.root => {
                    if room.members != seat.members || room.stream.me() != Some(seat.me) {
                        room.stream.seat(seat.me, &seat.members);
                        room.members = seat.members;
                    }
                    room.users = seat.users;
                    room
                }
                replaced => {
                    // docs/spec/sync/peers.yaml, Forked, Released: the stream on the old root keeps
                    // what it took and sends what it queued, its own turns and verdicts among them,
                    // before its successor opens from the store.
                    if let Some(mut old) = replaced {
                        old.stream.fault()?;
                        Self::release(
                            store,
                            &mut old.stream,
                            &self.carried,
                            (&mut self.effects, &mut self.marker),
                            &mut self.unsent,
                        )?;
                    }
                    self.told = None;
                    let stream = self.opened(store, &mut seat, (key, secret))?;
                    Room {
                        root: seat.root,
                        members: seat.members,
                        users: seat.users,
                        stream,
                    }
                }
            };
            self.follow(
                &mut room,
                &seat.log,
                &seat.removed,
                &seat.withheld,
                &seat.deleted,
            );
            room.stream.order(|order, _| order.answer(seat.read));
            kept.insert(seat.scope, room);
        }
        for mut room in std::mem::replace(&mut self.held, kept).into_values() {
            self.unseat(store, &mut room)?;
        }
        self.ask(key);
        self.moved = true;
        self.rehome(store)?;
        let gone: Vec<u32> = self
            .carried
            .iter()
            .filter(|(_, carried)| !self.held.contains_key(&carried.scope))
            .map(|(handle, _)| *handle)
            .collect();
        for handle in gone {
            self.uncarry(handle);
        }
        self.unpark();
        Ok(())
    }

    /// The stream of the room `seat` opens at the device `key`, whose seed is `secret`: what the
    /// store kept of it and the claims the queued pushes carry taken again in one event, and the
    /// streams its links already carry.
    fn opened(
        &self,
        store: &Arc<EmbeddedStore>,
        seat: &mut Seated,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<Stream, StorageError> {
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
        Self::logged(&mut stream, &seat.before, &seat.log);
        stream.restore()?;
        for (handle, carried) in &self.carried {
            if carried.scope == seat.scope
                && let Some(link) = self.links.get(&carried.link)
            {
                stream.linked(*handle, &link.key);
            }
        }
        stream.dial();
        Ok(stream)
    }

    /// docs/spec/sync/peers.yaml, Room, Released: a room the logs no longer seat this device in
    /// closes: its stream keeps what it took and sends what it queued; then, where the device's
    /// key stands, every row it met renders as the deployment's copy under this device's own
    /// writes (a switched row's render, the room's writes held by no row) and the store lets go of
    /// all it kept of the room but this device's own last header, so a later seat resumes its
    /// chain.
    fn unseat(&mut self, store: &EmbeddedStore, room: &mut Room) -> Result<(), StorageError> {
        Self::release(
            store,
            &mut room.stream,
            &self.carried,
            (&mut self.effects, &mut self.marker),
            &mut self.unsent,
        )?;
        if self.seed.is_none() {
            return Ok(());
        }
        let held = &mut self.held;
        store.rooms().event(|event| {
            let (again, me) = room
                .stream
                .lend_in(event, |_, order| (order.met(), order.room.me()))?;
            room.stream.unseat_in(event)?;
            let mut claimed = BTreeSet::new();
            if !again.is_empty() {
                for other in held.values_mut() {
                    claimed.extend(other.stream.lend_in(event, |_, order| order.met())?);
                }
            }
            let unclaimed: Vec<(String, String)> = again.difference(&claimed).cloned().collect();
            event.clear(room.stream.name(), me, &unclaimed)
        })?;
        room.stream.fault()?;
        let (rows, rendered) = room.stream.rendered();
        self.pending.extend(rendered.placed);
        self.left.extend(rendered.left);
        self.ranked.extend(rows);
        Ok(())
    }

    /// docs/spec/storage/durability.md, Marker, Savepoint: the failure of an event of `stream`
    /// answered, the store synced where it fenced a burst carrying its own before the bytes queued
    /// after the fence, and each message it asked put on its room's stream on its link
    /// (`carried`); answers the dials it asked.
    fn release(
        store: &EmbeddedStore,
        stream: &mut Stream,
        carried: &BTreeMap<u32, Carried>,
        (effects, marker): (&mut Vec<CoreEffect>, &mut marker::Marker),
        unsent: &mut u64,
    ) -> Result<Vec<[u8; 32]>, StorageError> {
        stream.fault()?;
        let mut dials = Vec::new();
        let outs: Vec<Out> = stream.effects().collect();
        for out in outs {
            match out {
                Out::Fence => {
                    store.replica().fence()?;
                    marker.fenced(store, effects)?;
                }
                Out::Send { link, message } => match carried.get(&link) {
                    Some(carried) => effects.push(CoreEffect::Transmit {
                        link: carried.link,
                        channel: carried.stream,
                        bytes: stream.encode(&message),
                    }),
                    None => *unsent = unsent.saturating_add(1),
                },
                Out::Refuse { link } | Out::Fault { link } => {
                    if let Some(carried) = carried.get(&link) {
                        effects.push(CoreEffect::Unlink {
                            link: carried.link,
                            refusal: Some("identity".to_owned()),
                        });
                    }
                }
                Out::Dial { key } => dials.push(key),
            }
        }
        Ok(dials)
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/sync/peers.yaml, Forked: the store
    /// is about to let go of the partition, so every room closes without keeping what it holds,
    /// answering each room and this device's room author there, whose frame records the clear
    /// reads from the store and keeps, so the own chain resumes past its last as the logs seat the
    /// device again, whether or not a failed event left the room's order dropped. Every link a room stream rode ends, so a room seated
    /// again opens fresh streams rather than one its far end holds mid-message.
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
            if let Side::Dialed(opening) = &mut link.side {
                opening.clear();
            }
        }
        self.carried.clear();
        self.held.clear();
        self.asks.clear();
        unasked(&mut self.wanted, &|_| false);
        self.ranked.clear();
        self.pending.clear();
        self.left.clear();
        self.told = None;
        self.reported = None;
        anchors
    }

    /// docs/spec/sync/peers.yaml, Homes: each held audience room's ask of its co-members' home
    /// relays, this device `key` left out, and the wanted keys no held room names any more let go.
    /// The account scope asks none: its devices' homes are the principal's own directory rows.
    fn ask(&mut self, key: &[u8; 32]) {
        self.asks = self
            .held
            .iter()
            .filter(|(scope, _)| matches!(scope, Scope::Audience { .. }))
            .filter_map(|(_, room)| {
                let mut keys: Vec<[u8; 32]> = room
                    .members
                    .iter()
                    .flat_map(|member| member.devices.iter().map(|device| device.key))
                    .filter(|device| device != key)
                    .collect();
                keys.sort_unstable();
                keys.dedup();
                (!keys.is_empty()).then(|| Home {
                    root: Hex::encode(&room.root),
                    keys,
                })
            })
            .collect();
        self.me = *key;
        let held = &self.held;
        unasked(&mut self.wanted, &|key| {
            held.values().any(|room| room.seats(key))
        });
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment decided this device's record
    /// `mutation_id`; rejected, each room's frame of it leaves the room's order in this turn, its
    /// rows rendering back over the deployment's last answer, the verdict kept beside the frame
    /// and, signed by the device key, sent round the room.
    pub(crate) fn settled(&mut self, principal: Principal, mutation_id: &str, rejected: bool) {
        self.reported = None;
        for room in self.held.values_mut() {
            room.stream.answered(principal);
            room.stream.settled(mutation_id, rejected);
        }
        if rejected {
            self.refused(principal);
        }
    }

    /// docs/spec/sync/peers.yaml, Released, Carried: the deployment answered the record
    /// `principal` rejected, this device's own or one of its account's it carried: each room's
    /// frame of it leaves the room's order in this turn, the device key signing the verdict.
    pub(crate) fn refused(&mut self, principal: Principal) {
        self.reported = None;
        let Some(seed) = &self.seed else {
            return;
        };
        for room in self.held.values_mut() {
            room.stream
                .rejected(principal, &mut |statement| seed.said(statement));
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the streams the rooms seated now want on each link this
    /// end dialed, asked; and each parked stream whose room the logs now seat, the far key among
    /// its members, taken with the bytes it held.
    fn unpark(&mut self) {
        let dialed: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, link)| matches!(link.side, Side::Dialed(_)))
            .map(|(at, _)| *at)
            .collect();
        for link in dialed {
            self.open(link);
        }
        let seated: Vec<(u32, u32, Scope)> = self
            .links
            .iter()
            .flat_map(|(at, link)| {
                link.channels
                    .iter()
                    .map(move |(stream, channel)| (*at, *stream, link.key, channel))
            })
            .filter_map(|(link, stream, key, channel)| {
                let Channel::Parked { name, .. } = channel else {
                    return None;
                };
                let (scope, room) = self
                    .held
                    .iter()
                    .find(|(_, room)| room.stream.name() == name)?;
                room.seats(&key).then(|| (link, stream, scope.clone()))
            })
            .collect();
        for (link, stream, scope) in seated {
            if let Some(bytes) = self.unparked(link, stream) {
                self.carry(link, stream, scope);
                if !bytes.is_empty() {
                    self.received(link, stream, &bytes);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Homes: each held room's ask, which the driver subscribes to
    /// while the endpoint is open.
    pub(crate) fn asks(&self) -> &[Home] {
        &self.asks
    }

    /// Whether the rooms' members moved since this was last asked.
    pub(crate) const fn moved(&mut self) -> bool {
        std::mem::replace(&mut self.moved, false)
    }

    /// Every key the rooms' members name but this device's, which the book browses for.
    pub(crate) fn keys(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        let keys: BTreeSet<[u8; 32]> = self
            .held
            .values()
            .flat_map(|room| room.members.iter())
            .flat_map(|member| member.devices.iter().map(|device| device.key))
            .filter(|device| *device != self.me)
            .collect();
        keys.into_iter()
    }

    /// docs/spec/sync/peers.yaml, Scope, Observed: the links that carry the account scope's
    /// stream, each to one of this account's devices.
    pub(crate) fn accounted(&self) -> u32 {
        let links: BTreeSet<u32> = self
            .carried
            .values()
            .filter(|carried| matches!(carried.scope, Scope::Account { .. }))
            .map(|carried| carried.link)
            .collect();
        u32::try_from(links.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/peers.yaml, Observed: each device of the account scope but this one, its
    /// home relay, and its link where one is open.
    pub(crate) fn devices(&self) -> Vec<([u8; 32], Option<String>, Option<PeersLink>)> {
        self.held
            .iter()
            .filter(|(scope, _)| matches!(scope, Scope::Account { .. }))
            .flat_map(|(_, room)| room.members.iter())
            .flat_map(|member| member.devices.iter().map(|device| device.key))
            .filter(|device| *device != self.me)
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

    /// docs/spec/sync/peers.yaml, Observed: the links to a key no seated scope names.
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

    /// An event that can make a member reachable: the endpoint opened, the book found it, or a
    /// link ended (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) const fn reach(&mut self) {
        self.redial = true;
    }

    /// docs/spec/sync/peers.yaml, Homes: the book's homes for the rooms held, and for the account
    /// scope's devices the principal's own directory rows, read again when a directory answer moved
    /// them; a move is an event a dial may now reach.
    pub(crate) fn rehome(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let mut homes = BTreeMap::new();
        for ask in &self.asks {
            homes.extend(store.book().homes(&ask.root)?);
        }
        if let Some(principal) = &self.principal
            && self
                .held
                .keys()
                .any(|scope| matches!(scope, Scope::Account { .. }))
        {
            homes.extend(
                store
                    .book()
                    .wanted(principal)?
                    .into_iter()
                    .map(|(key, member)| (key, member.relay)),
            );
        }
        if homes != self.homes {
            self.homes = homes;
            self.redial = true;
        }
        Ok(())
    }
}
