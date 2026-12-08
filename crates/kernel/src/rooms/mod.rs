//! The device's rooms (docs/spec/sync/peers.yaml, Room, Projected, Observed): one session for each
//! audience this device trusts whose verified log admits its account, its members and this device's
//! room author read from the logs its keys verified alone, never from a directory row. A record's
//! room frame is built and signed by the device key in the commit of its write, one for each room
//! the record wrote rows of, carrying nothing of another table or room; a frame crosses whole to
//! every member, for the room is the boundary of what crosses between them, and never to an account
//! a membership delete this device holds removed. Every frame a room holds is kept in the store
//! before the turn ends and taken again as the room opens (docs/spec/storage/durability.md,
//! Marker), and an ordered `Remove` the logs hold decides the removed account's frames.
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

use binding::{
    CoreEffect, PeersDevice, PeersPlace, PeersRemoval, PeersRoom, PeersRoute, PeersUser,
};
use remote::Home;
use remote::link::fingers::Route;
use remote::link::room::{
    Author, Era, Member, Out, Principal, Stream, Unit, frames, projected, units,
};
use storage::push::Push;
use storage::{EmbeddedStore, Member as Listed, StorageError};

use value::{Digest, Hex, Reader, RowId, Value, Writer};

use crate::outbox::Outbox;
use crate::sealer::Seated;

#[cfg(feature = "counters")]
mod bench;
mod links;
mod placed;
mod report;

#[cfg(feature = "counters")]
pub use self::bench::Bench;
#[cfg(feature = "counters")]
pub use self::report::REPORTS;

/// An audience row: its table and hosted id.
type Audience = (String, String);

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

/// Whether a row, given its value where the record holds it, is the audience's.
pub(crate) type Ours<'a> = &'a dyn Fn(&Audience, &str, &str, Option<&Value>) -> bool;

struct Room {
    root: Digest,
    me: Author,
    members: Vec<Member>,
    /// Each member device by its room author: its account's root and its key.
    devices: BTreeMap<Author, (Digest, [u8; 32])>,
    /// The user each member account's verified log roots, by its root.
    users: BTreeMap<Digest, String>,
    stream: Stream,
}

impl Room {
    /// docs/spec/sync/peers.yaml, Observed: the room author `author` as the report names a device,
    /// its user and its key, where the logs seat it.
    fn device(&self, author: Author) -> Option<PeersDevice> {
        let (root, key) = self.devices.get(&author)?;
        Some(PeersDevice {
            user: self.users.get(root)?.clone(),
            device: Hex::encode(key),
        })
    }

    /// Whether its members name the device `key`.
    fn seats(&self, key: &[u8; 32]) -> bool {
        self.devices.values().any(|(_, device)| device == key)
    }

    /// `members`' devices by their room authors.
    fn devices(members: &[Member]) -> BTreeMap<Author, (Digest, [u8; 32])> {
        members
            .iter()
            .flat_map(|member| {
                member
                    .devices
                    .iter()
                    .map(|device| (device.author, (member.root, device.key)))
            })
            .collect()
    }
}

/// A room's stream on a link: the link, its stream, and the room.
#[derive(Clone)]
struct Carried {
    link: u32,
    stream: u32,
    audience: Audience,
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
    /// The bytes of each stream the far end opened whose first bytes have not yet named its room.
    naming: BTreeMap<(u32, u32), Vec<u8>>,
    /// Streams the far end named a room this end holds no seat in yet, by link and stream: the
    /// room's id and the bytes past it, left unread until the logs seat the room here, which
    /// takes them, or the link ends (docs/spec/sync/peers.yaml, Room). What a link's parked streams
    /// hold, names and bytes, is at most a message's bound and its length.
    parked: BTreeMap<(u32, u32), (String, Vec<u8>)>,
    /// What each link's parked streams hold, a byte for each stream and its name's and bytes'.
    parking: BTreeMap<u32, usize>,
    effects: Vec<CoreEffect>,
    seed: Option<seal::Seed>,
    /// Messages and dials the streams asked for that no link or book address carries: a member
    /// no principal link reaches and no directory row homes (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) unsent: u64,
    /// docs/spec/sync/peers.yaml, Homes: each held room's ask of its co-members' home relays, and
    /// the relays the book holds for them.
    asks: Vec<Home>,
    homes: BTreeMap<[u8; 32], Option<String>>,
    /// The keys the streams asked dialed that no link reaches yet, and those a dial is out for.
    wanted: BTreeSet<[u8; 32]>,
    dialing: BTreeSet<[u8; 32]>,
    /// docs/spec/sync/peers.yaml, Dialed: the keys whose end refused this device's link
    /// `identity`, its logs not seating this device, and what the rooms' logs held then: such a
    /// key is dialed again once they move, never on the link's end alone, which would dial it
    /// again at once.
    refused: BTreeSet<[u8; 32]>,
    standing: Vec<(Audience, usize, usize, usize, usize)>,
    /// An event that can make a member reachable came since the streams last asked their dials
    /// (docs/spec/sync/peers.yaml, Dialed).
    redial: bool,
    /// The rooms' members moved since the wanted keys were last browsed for.
    moved: bool,
    /// docs/spec/sync/peers.yaml, Ranked: the units answers carried for rows no held room took
    /// yet, by row and unit name, each the latest answer's.
    unlanded: BTreeMap<(String, String), BTreeMap<String, Unit>>,
    /// docs/spec/sync/peers.yaml, Released: whether the lane was down at the last render. A row
    /// whose answer landed since shows this device's own writes alone over that answer until the
    /// device is offline again, which its projection record keeps (`storage::types::Standing`):
    /// the first render of a process finds the lane down since its last, so every row a crash
    /// left so shows its frames again once the device is offline.
    offline: bool,
    /// The rows that render again over their landed copy at the next render: those a landing wrote
    /// the deployment's copy of since the last (docs/spec/sync/peers.yaml, Released).
    landing: BTreeSet<(String, String)>,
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
    /// docs/spec/sync/peers.yaml, Released: the principal record each queued push that carries a
    /// room frame projects, by its mutation id, until the deployment decides it; none before the
    /// first room stands, which reads the queue, then kept as each commit frames a record.
    pushing: Option<BTreeMap<String, Principal>>,
}

impl Rooms {
    /// Whether a room is held, so a commit has a room to frame its record in.
    pub(crate) fn framing(&self) -> bool {
        self.seed.is_some() && !self.held.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Released: whether an input after the turn's last render (a
    /// landing, an ordered `Remove`) moved a cell, so the render is owed in the turn this one owes.
    pub(crate) fn owes(&self) -> bool {
        !self.ranked.is_empty() || self.held.values().any(|room| room.stream.room().owes())
    }

    /// The rooms the keys seat this device `key` in now: each opened with the frames the store
    /// kept of it taken again, its members followed as the logs move them, a delete it holds
    /// withholding at once and each ordered `Remove` deciding its account's frames; a room it is no
    /// longer seated in closed. A room opened again on a successor root takes the streams its
    /// links already carry, so a succession keeps every live link (docs/spec/sync/peers.yaml, Room). `secret` is the device's seed, which signs its frames and keys
    /// each room's witness order.
    pub(crate) fn stand(
        &mut self,
        store: &EmbeddedStore,
        seated: Vec<Seated>,
        key: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<(), StorageError> {
        self.reported = None;
        self.seed = seal::Seed::take(secret.to_vec()).filter(|seed| seed.key() == *key);
        self.restand(&seated);
        let mut queued = None;
        if self.pushing.is_none() && !seated.is_empty() {
            let pushes = store.rooms().pushes()?;
            self.pushing = Some(Self::queue(&pushes));
            queued = Some(pushes);
        }
        let mut kept = BTreeMap::new();
        for mut seat in seated {
            let mut room = match self.held.remove(&seat.audience) {
                Some(mut room) if room.root == seat.root => {
                    if room.members != seat.members || room.me != seat.me {
                        room.stream.seat(seat.me, &seat.members);
                        room.devices = Room::devices(&seat.members);
                        room.members = seat.members;
                        room.me = seat.me;
                    }
                    room.users = seat.users;
                    room
                }
                replaced => {
                    // docs/spec/sync/peers.yaml, Forked, Released: the stream on the old root keeps
                    // what it took and sends what it queued, its own turns and verdicts among them,
                    // before its successor opens from the store.
                    if let Some(mut old) = replaced {
                        Self::release(
                            store,
                            &mut old.stream,
                            &self.carried,
                            &mut self.effects,
                            &mut self.unsent,
                        )?;
                    }
                    self.told = None;
                    if queued.is_none() {
                        queued = Some(store.rooms().pushes()?);
                    }
                    let stream = self.opened(
                        store,
                        &mut seat,
                        (key, secret),
                        queued.as_deref().unwrap_or_default(),
                    )?;
                    Room {
                        root: seat.root,
                        me: seat.me,
                        devices: Room::devices(&seat.members),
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
            room.stream.order().answer(seat.read);
            kept.insert(seat.audience, room);
        }
        for (audience, mut room) in std::mem::replace(&mut self.held, kept) {
            self.unseat(store, &audience, &mut room)?;
        }
        self.ask(key);
        self.moved = true;
        self.rehome(store)?;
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
        self.unpark();
        Ok(())
    }

    /// The stream of the room `seat` opens at the device `key`, whose seed is `secret`: what the
    /// store kept of it taken again, then the own frames and claims the queued pushes `queued`
    /// carry, and the streams its links already carry.
    fn opened(
        &self,
        store: &EmbeddedStore,
        seat: &mut Seated,
        (key, secret): (&[u8; 32], &[u8; 32]),
        queued: &[(String, Vec<storage::room::Pushed>)],
    ) -> Result<Stream, StorageError> {
        let mut stream = Stream::new(
            &seat.audience.1,
            seat.root,
            *key,
            seat.me,
            secret,
            &seat.members,
            std::mem::take(&mut seat.tables),
        );
        Self::logged(&mut stream, &seat.before, &seat.log);
        stream.restore(store)?;
        for (push, frames) in queued {
            for frame in frames.iter().filter(|frame| frame.room == seat.audience.1) {
                stream.resume(&frame.header, frame.signature);
                for claim in &frame.claims {
                    stream.reclaim(push, &claim.header, &claim.cells);
                }
            }
        }
        stream.owing(
            &mut self
                .pushing
                .iter()
                .flat_map(|pushing| pushing.values().copied()),
        );
        for (handle, carried) in &self.carried {
            if carried.audience == seat.audience
                && let Some((far, _)) = self.links.get(&carried.link)
            {
                stream.linked(*handle, far);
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
    fn unseat(
        &mut self,
        store: &EmbeddedStore,
        audience: &Audience,
        room: &mut Room,
    ) -> Result<(), StorageError> {
        Self::release(
            store,
            &mut room.stream,
            &self.carried,
            &mut self.effects,
            &mut self.unsent,
        )?;
        if self.seed.is_none() {
            return Ok(());
        }
        let again = room.stream.met();
        let (rows, rendered) =
            Self::rendered(store, audience, room, &again, true, &|_, _, _, _| true)?;
        self.pending.extend(rendered.placed);
        self.left.extend(rendered.left);
        self.ranked.extend(rows);
        store
            .rooms()
            .clear(room.stream.name(), &room.stream.anchor())
    }

    /// docs/spec/storage/durability.md, Marker: what `stream` took or wrote since the store last
    /// took it kept, the store synced where it fenced a burst carrying its own before the bytes
    /// queued after the fence, and each message it asked put on its room's stream on its link
    /// (`carried`); answers the dials it asked.
    fn release(
        store: &EmbeddedStore,
        stream: &mut Stream,
        carried: &BTreeMap<u32, Carried>,
        effects: &mut Vec<CoreEffect>,
        unsent: &mut u64,
    ) -> Result<Vec<[u8; 32]>, StorageError> {
        stream.persist(store)?;
        let mut dials = Vec::new();
        let outs: Vec<Out> = stream.effects().collect();
        for out in outs {
            match out {
                Out::Fence => store.replica().fence()?,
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
    /// answering each room's own last header, which the clear keeps so the own chain resumes past
    /// it as the logs seat the device again. Every link a room stream rode ends, so a room seated
    /// again opens fresh streams rather than one its far end holds mid-message.
    pub(crate) fn clear(&mut self) -> Vec<(String, storage::room::Keep)> {
        let anchors = self
            .held
            .values()
            .map(|room| (room.stream.name().to_owned(), room.stream.anchor()))
            .collect();
        let links: BTreeSet<u32> = self
            .carried
            .values()
            .map(|carried| carried.link)
            .chain(
                self.naming
                    .keys()
                    .chain(self.parked.keys())
                    .map(|(link, _)| *link),
            )
            .chain(self.opening.keys().copied())
            .collect();
        for link in links {
            self.effects.push(CoreEffect::Unlink {
                link,
                refusal: None,
            });
        }
        self.carried.clear();
        self.handles.clear();
        self.opening.clear();
        self.naming.clear();
        self.parked.clear();
        self.parking.clear();
        self.held.clear();
        self.pushing = None;
        self.unlanded.clear();
        self.landing.clear();
        self.ranked.clear();
        self.pending.clear();
        self.left.clear();
        self.told = None;
        self.reported = None;
        anchors
    }

    /// docs/spec/sync/peers.yaml, Homes: each held room's ask of its co-members' home relays, this
    /// device `key` left out, and the wanted keys no held room names any more let go.
    fn ask(&mut self, key: &[u8; 32]) {
        self.asks = self
            .held
            .values()
            .filter_map(|room| {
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
        self.wanted
            .retain(|wanted| self.held.values().any(|room| room.seats(wanted)));
    }

    /// docs/spec/sync/peers.yaml, Released: the principal record of each queued push that carries
    /// a room frame, which its settle finds its frames by, as its frames' signed headers state it.
    fn queue(pushes: &[(String, Vec<storage::room::Pushed>)]) -> BTreeMap<String, Principal> {
        pushes
            .iter()
            .filter_map(|(push, frames)| {
                let principal = frames
                    .iter()
                    .find_map(|frame| Principal::framed(&frame.room, &frame.header))?;
                Some((push.clone(), principal))
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment decided this device's record
    /// `mutation_id`; rejected, each room's frame of it leaves the room's order in this turn, its
    /// rows rendering back over the deployment's last answer, the verdict kept beside the frame
    /// and, signed by the device key, sent round the room.
    pub(crate) fn settled(&mut self, mutation_id: &str, rejected: bool) {
        self.reported = None;
        let Some(principal) = self
            .pushing
            .as_mut()
            .and_then(|pushing| pushing.remove(mutation_id))
        else {
            return;
        };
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
        let links: Vec<(u32, [u8; 32])> = self
            .links
            .iter()
            .filter(|(_, (_, dialed))| *dialed)
            .map(|(link, (key, _))| (*link, *key))
            .collect();
        for (link, key) in links {
            self.open(link, &key);
        }
        let seated: Vec<((u32, u32), Audience, [u8; 32])> = self
            .parked
            .iter()
            .filter_map(|((link, stream), (name, _))| {
                let (audience, room) = self.held.iter().find(|((_, row), _)| row == name)?;
                let (key, _) = self.links.get(link)?;
                room.seats(key)
                    .then(|| ((*link, *stream), audience.clone(), *key))
            })
            .collect();
        for ((link, stream), audience, key) in seated {
            if let Some(bytes) = self.unparked(link, stream) {
                self.carry(link, stream, audience, &key);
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
        self.asks.iter().flat_map(|home| home.keys.iter().copied())
    }

    /// An event that can make a member reachable: the endpoint opened, the book found it, or a
    /// link ended (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) const fn reach(&mut self) {
        self.redial = true;
    }

    /// docs/spec/sync/peers.yaml, Homes: the book's homes for the rooms held, read again when a
    /// directory answer moved them; a move is an event a dial may now reach.
    pub(crate) fn rehome(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let mut homes = BTreeMap::new();
        for ask in &self.asks {
            homes.extend(store.book().homes(&ask.root)?);
        }
        if homes != self.homes {
            self.homes = homes;
            self.redial = true;
        }
        Ok(())
    }
}
