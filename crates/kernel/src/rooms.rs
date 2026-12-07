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
use remote::link::key::IndexKey;
use remote::link::lease::{Leased, Range};
use remote::link::room::{
    Author, Era, Lease, Member, Motion, Named, Out, Place, Principal, Stream, Unit, frames, units,
};
use storage::push::Push;
use storage::query::{Expression, Filters};
use storage::{EmbeddedStore, Member as Listed, StorageError};

use value::{Digest, Hex, Object, Reader, RowId, Value, Writer};

use crate::handlers::convert::{at, expression};

use crate::outbox::Outbox;
use crate::sealer::Seated;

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
    match RowId::decode(row).and_then(|id| store.id().resolve(table, id).ok()) {
        Some(filing) => store.doc().image(table, filing.id()),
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

/// docs/spec/sync/peers.yaml, Projected: a member's lease, each of its streams made ready to place
/// an inserted row as it is presented, so a crossing pays only the placing: the fields its index's
/// keys hold before the id, from the store's schema, and its filters as the store evaluates them;
/// none where this device cannot know them, a nested query's or a search's stream, or an index or
/// filter the store does not hold.
struct Shown {
    leased: Leased,
    streams: Vec<Option<Placing>>,
}

struct Placing {
    fields: Vec<String>,
    filters: Vec<Expression>,
    /// Whether a filter reads the creation time, which an inserted image does not hold.
    created: bool,
}

impl Shown {
    fn new(store: &EmbeddedStore, leased: Leased) -> Self {
        let streams = leased
            .ranges
            .iter()
            .map(|range| Placing::new(store, range))
            .collect();
        Self { leased, streams }
    }

    /// Whether an insert of `image` as the row `row` of `table` leaves this answer its query over
    /// the new state: inside a stream its handler left untouched, and inside no stream it read
    /// otherwise, one this device cannot place the row out of among them.
    fn places(&self, table: &str, row: &str, image: &Object) -> bool {
        let mut inside = false;
        for (range, placing) in self.leased.ranges.iter().zip(&self.streams) {
            if range.table != table {
                continue;
            }
            let held = placing
                .as_ref()
                .and_then(|placing| placing.holds(range, row, image));
            match (range.untouched, held) {
                (true, Some(true)) => inside = true,
                (_, Some(false)) | (true, None) => {}
                (false, _) => return false,
            }
        }
        inside
    }
}

impl Placing {
    fn new(store: &EmbeddedStore, range: &Range) -> Option<Self> {
        if range.index.is_empty() {
            return None;
        }
        let def = store.table(&range.table).ok()?;
        let mut fields = def
            .indexes
            .iter()
            .find(|index| index.name == range.index)?
            .fields
            .clone();
        while fields
            .last()
            .is_some_and(|field| field == "_id" || field == "_creationTime")
        {
            fields.pop();
        }
        let filters = range
            .filters
            .iter()
            .map(|text| {
                storage::json::value(text)
                    .ok()
                    .and_then(|filter| expression(&filter).ok())
            })
            .collect::<Option<Vec<Expression>>>()?;
        let mut read = Vec::new();
        for filter in &filters {
            filter.fields(&mut read);
        }
        let created = read.iter().any(|path| path.root() == "_creationTime");
        Some(Self {
            fields,
            filters,
            created,
        })
    }

    /// Whether the row `row` holding `image` is within `range` and passes its filters, its index
    /// values before the store's implicit creation time and id placing it; none where its creation
    /// time is absent where the index or a filter reads it, or a filter refuses it.
    fn holds(&self, range: &Range, row: &str, image: &Object) -> Option<bool> {
        let mut key = IndexKey::new();
        let id = Value::String(row.to_owned());
        for field in &self.fields {
            match field.as_str() {
                "_id" => key.push(Some(&id)),
                "_creationTime" => key.push(Some(image.get("_creationTime")?)),
                path => key.push(at(image, path)),
            }
        }
        if !range.holds(&key) {
            return Some(false);
        }
        let creation = match image.get("_creationTime") {
            Some(Value::Float64(time)) => *time,
            _ if self.created => return None,
            _ => 0.0,
        };
        Filters::new(&self.filters, &[])
            .passes(row, creation, image)
            .ok()
    }
}

/// A member's leases by the query and arguments digest each answered: a later answer of the same
/// query and arguments supersedes the earlier, so a member holds one lease a query it holds
/// (docs/spec/sync/peers.yaml, Projected).
type Leases = BTreeMap<(String, [u8; 32]), Shown>;

/// docs/spec/sync/peers.yaml, Projected: the leases each member account of one room presented,
/// each verified under the key it names, and the deployment's lease key, as this device's own
/// answers' leases name it: a lease under any other key is not the deployment's word.
struct Covered<'a> {
    leases: Option<&'a BTreeMap<u32, Leases>>,
    deployment: Option<[u8; 32]>,
}

impl Lease for Covered<'_> {
    /// A body crosses where each of its writes is an edit to a field, plain or collaborative (its
    /// fold unit, named by its top field), one of the member's leases returned its row whole with,
    /// unread, and read nowhere else; an insert one of those leases places inside a stream its
    /// handler left untouched and inside no other it read, with the rest of that row's writes,
    /// which the inserted image holds; or a row leaving the room or an arrival withdrawn, its id
    /// alone, of a row one of those leases disclosed: the member's answer then holds a row its
    /// query no longer returns, which its ends withhold (docs/spec/sync/peers.yaml, Departed;
    /// docs/spec/fields/disclosure.yaml, Withheld).
    fn covers(&self, account: u32, writes: &[Named]) -> bool {
        let Some(presented) = self.leases.and_then(|leases| leases.get(&account)) else {
            return false;
        };
        let leases: Vec<&Shown> = presented
            .values()
            .filter(|lease| self.deployment == Some(lease.leased.key))
            .collect();
        let inserted: Vec<(&str, &str)> = writes
            .iter()
            .filter(|write| write.field.is_empty() && !write.own)
            .filter(|write| matches!(write.motion, Motion::Stay))
            .filter_map(|write| match &write.value {
                Some(Value::Object(image))
                    if leases
                        .iter()
                        .any(|lease| lease.places(&write.table, &write.row, image)) =>
                {
                    Some((write.table.as_str(), write.row.as_str()))
                }
                _ => None,
            })
            .collect();
        !writes.is_empty()
            && writes.iter().all(|write| {
                if matches!(write.motion, Motion::Depart | Motion::Withdraw(_)) {
                    return leases
                        .iter()
                        .any(|lease| lease.leased.discloses(&write.table, &write.row));
                }
                if inserted.contains(&(write.table.as_str(), write.row.as_str())) {
                    return true;
                }
                let field = if write.own {
                    write
                        .field
                        .split_once('.')
                        .map_or(write.field.as_str(), |(top, _)| top)
                } else {
                    write.field.as_str()
                };
                !field.is_empty()
                    && leases
                        .iter()
                        .any(|lease| lease.leased.covers(&write.table, &write.row, field))
            })
    }

    /// A lease of the member's under the deployment's key read the field: its row withheld, or
    /// returned with the field read.
    fn read(&self, account: u32, table: &str, row: &str, field: &str) -> bool {
        self.leases
            .and_then(|leases| leases.get(&account))
            .is_some_and(|presented| {
                presented.values().any(|lease| {
                    self.deployment == Some(lease.leased.key)
                        && lease.leased.read(table, row, field)
                })
            })
    }
}

/// The claims an earlier queued push drops: each its room, the claimed record's writer and counter,
/// and the cell.
type Dropped = BTreeSet<(String, [u8; 17], u64, Place)>;

/// docs/spec/sync/peers.yaml, Superseded: the queued push `earlier` claims none of `dropped`, each
/// a room, a claimed record and a cell a later record of this device's overwrote and claims; a push
/// that settled holds none and is left so.
fn unclaim(store: &EmbeddedStore, earlier: &str, dropped: &Dropped) -> Result<(), StorageError> {
    let mut frames = store.rooms().pushed(earlier)?;
    let mut changed = false;
    for frame in &mut frames {
        let room = &frame.room;
        for claim in &mut frame.claims {
            let before = claim.cells.len();
            let (writer, counter) = (claim.writer, claim.counter);
            claim
                .cells
                .retain(|cell| !dropped.contains(&(room.clone(), writer, counter, cell.clone())));
            changed |= claim.cells.len() != before;
        }
        frame.claims.retain(|claim| !claim.cells.is_empty());
    }
    if changed {
        store.rooms().framed(earlier, frames)?;
    }
    Ok(())
}

/// This device's own leases as its answers last carried them, by the room each is of, which a room
/// the keys seat after they came presents as its stream opens, and the deployment's lease key they
/// name ([`Covered`]) (docs/spec/sync/peers.yaml, Projected).
struct Own {
    deployment: Option<[u8; 32]>,
    leases: BTreeMap<String, Vec<Vec<u8>>>,
}

struct Room {
    root: Digest,
    me: Author,
    members: Vec<Member>,
    /// The user each member account's verified log roots, by its root.
    users: BTreeMap<Digest, String>,
    stream: Stream,
}

impl Room {
    /// docs/spec/sync/peers.yaml, Observed: the room author `author` as the report names a device,
    /// its user and its key, where the logs seat it.
    fn device(&self, author: Author) -> Option<PeersDevice> {
        self.members.iter().find_map(|member| {
            let device = member
                .devices
                .iter()
                .find(|device| device.author == author)?;
            Some(PeersDevice {
                user: self.users.get(&member.root)?.clone(),
                device: Hex::encode(&device.key),
            })
        })
    }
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
    /// Streams the far end named a room this end holds no seat in yet, by link and stream: the
    /// room's id and the bytes past it, left unread until the logs seat the room here, which
    /// takes them, or the link ends (docs/spec/sync/peers.yaml, Room). What a link's parked streams
    /// hold, names and bytes, is at most a message's bound and its length.
    parked: BTreeMap<(u32, u32), (String, Vec<u8>)>,
    /// What each link's parked streams hold, a byte for each stream and its name's and bytes'.
    parking: BTreeMap<u32, usize>,
    effects: Vec<CoreEffect>,
    /// The leases each room's members presented, by room and account, the latest of each query
    /// and arguments, whatever key they name: one that reaches this end before its own answers name
    /// the deployment's key is held, and covers once they name it.
    leases: BTreeMap<Audience, BTreeMap<u32, Leases>>,
    /// This device's own leases, none before its answers carried any.
    own: Option<Box<Own>>,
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
    /// docs/spec/sync/peers.yaml, Released: whether the lane was up at the last render, and the
    /// rows, by table and the id the store files them under, whose answer landed since: they show
    /// this device's own writes alone over that answer until the device is offline again.
    online: bool,
    switched: BTreeSet<(String, String)>,
    /// The rows that render again over their landed copy at the next render: those a landing wrote
    /// the deployment's copy of since the last, and, once a room opened from its kept frames, every
    /// row a render stood on (docs/spec/sync/peers.yaml, Released).
    landing: BTreeSet<(String, String)>,
    /// The rows an own record's room rank moved since the last render, which the watches reading
    /// them run again over (docs/spec/sync/peers.yaml, Ranked).
    ranked: Vec<(String, String)>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings: the sealer's keeps the streams were last told
    /// the tips of, none since a stream opened.
    told: Option<u64>,
    /// docs/spec/sync/peers.yaml, Released: the principal record each queued push that carries a
    /// room frame projects, by its mutation id, until the deployment decides it; none before the
    /// first room stands, which reads the queue, then kept as each commit frames a record.
    pushing: Option<BTreeMap<String, Principal>>,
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
        self.restand(&seated);
        if self.pushing.is_none() && !seated.is_empty() {
            self.pushing = Some(Self::queue(store)?);
        }
        let mut kept = BTreeMap::new();
        let mut opened = false;
        for seat in seated {
            let mut room = match self.held.remove(&seat.audience) {
                Some(mut room) if room.root == seat.root => {
                    if room.members != seat.members || room.me != seat.me {
                        room.stream.seat(seat.me, &seat.members);
                        room.members = seat.members;
                        room.me = seat.me;
                    }
                    room.users = seat.users;
                    room
                }
                _ => {
                    self.told = None;
                    let mut stream = Stream::new(
                        &seat.audience.1,
                        seat.root,
                        *key,
                        seat.me,
                        secret,
                        &seat.members,
                    );
                    Self::logged(&mut stream, &seat.before, &seat.log);
                    stream.present(self.leased(&seat.audience.1));
                    stream.restore(store)?;
                    stream.owing(
                        &mut self
                            .pushing
                            .iter()
                            .flat_map(|pushing| pushing.values().copied()),
                    );
                    for push in self.pushing.iter().flat_map(BTreeMap::keys) {
                        for frame in store.rooms().pushed(push)? {
                            if frame.room != seat.audience.1 {
                                continue;
                            }
                            for claim in &frame.claims {
                                stream.reclaim(push, &claim.header, &claim.cells);
                            }
                        }
                    }
                    stream.dial();
                    opened = true;
                    Room {
                        root: seat.root,
                        me: seat.me,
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
        self.held = kept;
        if opened {
            self.landing.extend(store.rooms().rows()?);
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
        self.wanted.retain(|wanted| {
            self.held.values().any(|room| {
                room.members
                    .iter()
                    .any(|member| member.devices.iter().any(|device| device.key == *wanted))
            })
        });
    }

    /// docs/spec/sync/peers.yaml, Released: the principal record of each queued push that carries
    /// a room frame, which its settle finds its frames by.
    fn queue(store: &EmbeddedStore) -> Result<BTreeMap<String, Principal>, StorageError> {
        let queue = store.remote().envelope();
        let mut pushing = BTreeMap::new();
        let mut cursor: Option<(i64, String)> = None;
        while let Some(queued) =
            queue.after(cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
        {
            let push = queued.push;
            if !queued.frames.is_empty() {
                let replica = store.replica().writer_of(push.commit_seq)?;
                pushing.insert(
                    push.mutation_id.clone(),
                    Principal::replica(&replica, push.counter),
                );
            }
            cursor = Some((push.commit_seq, push.mutation_id));
        }
        Ok(pushing)
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment decided this device's record
    /// `mutation_id`; rejected, each room's frame of it leaves the room's order in this turn, its
    /// rows rendering back over the deployment's last answer, the verdict kept beside the frame
    /// and, signed by the device key, sent round the room.
    pub(crate) fn settled(&mut self, mutation_id: &str, rejected: bool) {
        let Some(principal) = self
            .pushing
            .as_mut()
            .and_then(|pushing| pushing.remove(mutation_id))
        else {
            return;
        };
        for room in self.held.values_mut() {
            room.stream.answered(principal);
        }
        if rejected {
            self.refused(principal);
        }
    }

    /// docs/spec/sync/peers.yaml, Released, Carried: the deployment answered the record
    /// `principal` rejected, this device's own or one of its account's it carried: each room's
    /// frame of it leaves the room's order in this turn, the device key signing the verdict.
    pub(crate) fn refused(&mut self, principal: Principal) {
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
                room.members
                    .iter()
                    .any(|member| member.devices.iter().any(|device| device.key == *key))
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

    /// An event that can make a member reachable: the endpoint opened, the book found it, or a
    /// link ended (docs/spec/sync/peers.yaml, Dialed).
    pub(crate) const fn reach(&mut self) {
        self.redial = true;
    }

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
    /// succeeded, oldest first, its log as the keys verified it, then the newest root's `log`.
    fn logged(stream: &mut Stream, before: &[Vec<(Digest, Era)>], log: &[(Digest, Era)]) {
        for (at, held) in before.iter().map(Vec::as_slice).chain([log]).enumerate() {
            if at > 0 {
                let first = held.first().map_or([0; 32], |(digest, _)| *digest);
                stream.order().succeed(first);
            }
            Self::grow(stream, held);
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log grew past what the room order holds: each
    /// entry's chain digest and era, the frames anchored there placing as it lands.
    fn grow(stream: &mut Stream, log: &[(Digest, Era)]) {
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

    /// What a parked stream holds at most: a message's bound (docs/spec/sync/peers.yaml, Bounded)
    /// and its length's five bytes, past which the far end would be sending what a seated room
    /// reads message by message.
    const PARKED: usize = remote::link::BOUND + 5;

    fn park(&mut self, link: u32, stream: u32, name: String, rest: Vec<u8>) {
        let size = 1 + name.len() + rest.len();
        self.parked.insert((link, stream), (name, rest));
        self.charge(link, stream, size);
    }

    /// Charges `link` for `size` more parked bytes of `stream`, which ends the link `limit` past
    /// what it may hold.
    fn charge(&mut self, link: u32, stream: u32, size: usize) {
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

    fn unparked(&mut self, link: u32, stream: u32) -> Option<Vec<u8>> {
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
        let lease = Covered {
            leases: self.leases.get(&carried.audience),
            deployment: self.deployment(),
        };
        if let Some(room) = self.held.get_mut(&carried.audience) {
            room.stream.bytes(handle, bytes, &lease);
        }
    }

    /// docs/spec/sync/peers.yaml, Dialed: the keys a far end refused are dialed again once the
    /// logs the rooms are seated from move.
    fn restand(&mut self, seated: &[Seated]) {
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

    /// docs/spec/sync/peers.yaml, Carried: the room frames of another device of this account's
    /// record `counter` of the replica `replica`, each the signed header and signature its author
    /// built in the record's commit, as this end's held rooms took them, for the record's carried
    /// push to send (`y`). Its claims stay its author's own push's.
    pub(crate) fn carried(&self, replica: &[u8; 16], counter: u64) -> Vec<storage::room::Pushed> {
        let principal = Principal::replica(replica, counter);
        self.held
            .iter()
            .filter_map(|((_, room), held)| {
                let (header, signature) = held.stream.carried(principal)?;
                Some(storage::room::Pushed {
                    room: room.clone(),
                    header,
                    signature,
                    claims: Vec::new(),
                })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded: the commit of the record `push`, written by
    /// the replica `replica`, wrote `written`; each room it wrote rows of frames its projection,
    /// signed by the device key in this commit, and claims the foreign records placed undecided
    /// at the cells it overwrote; the store keeps each frame and its claims for the record's push
    /// to carry (`y`, `z`) until its settle. `ours` answers whether a row, given its value where
    /// the record holds it, is the room's.
    pub(crate) fn committed(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&Push, &storage::Writes),
        replica: [u8; 16],
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        let Some(seed) = &self.seed else {
            return Ok(());
        };
        let mut pushed = Vec::new();
        let principal = Principal::replica(&replica, push.counter);
        let audiences: Vec<Audience> = self.held.keys().cloned().collect();
        let deployment = self.deployment();
        let mut streams: Vec<&mut Stream> = self
            .held
            .values_mut()
            .map(|room| &mut room.stream)
            .collect();
        let leases = &self.leases;
        let ours = |at: usize, table: &str, row: &str, value: Option<&Value>| {
            audiences
                .get(at)
                .is_some_and(|audience| ours(audience, table, row, value))
        };
        let held = store.rooms().held(&push.held)?;
        let record = (push, written, held.as_slice());
        let mut ranked = Vec::new();
        let mut moved: BTreeMap<String, Dropped> = BTreeMap::new();
        frames(&mut streams, record, &ours, &mut |at, stream, named| {
            let audience = audiences.get(at).filter(|_| !stream.silenced())?;
            let roomed: Vec<storage::push::HeldRow> = push
                .held
                .iter()
                .filter(|row| {
                    named.iter().any(|write| {
                        write.table == row.table
                            && write.row == row.row_id
                            && write.field == row.name
                    })
                })
                .cloned()
                .collect();
            let claims = stream.claims(named, &push.mutation_id);
            for (earlier, principal, place) in claims.moved {
                moved.entry(earlier).or_default().insert((
                    audience.1.clone(),
                    principal.writer,
                    principal.counter,
                    place,
                ));
            }
            let claims = claims
                .made
                .into_iter()
                .map(|claim| storage::room::Claimed {
                    writer: claim.principal.writer,
                    counter: claim.principal.counter,
                    header: claim.header,
                    signature: claim.signature,
                    cells: claim.cells,
                })
                .collect();
            let lease = Covered {
                leases: leases.get(audience),
                deployment,
            };
            let frame =
                stream.frame(named, principal, &mut |digest| seed.roomed(digest), &lease)?;
            if !roomed.is_empty() {
                ranked.push((roomed, stream.name().to_owned(), frame.header.rank(0)));
            }
            let mut header = Writer::new();
            frame.header.encode(&mut header);
            pushed.push(storage::room::Pushed {
                room: audience.1.clone(),
                header: header.finish(),
                signature: frame.signature,
                claims,
            });
            Some(frame.header.digest)
        });
        for (held, room, rank) in &ranked {
            self.ranked.extend(store.rooms().ranked(held, room, *rank)?);
        }
        if !pushed.is_empty() {
            if let Some(pushing) = &mut self.pushing {
                pushing.insert(push.mutation_id.clone(), principal);
            }
            store.rooms().framed(&push.mutation_id, pushed)?;
        }
        for (earlier, dropped) in moved {
            unclaim(store, &earlier, &dropped)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room units an answer carried, each row's kept by
    /// its name, a later answer's unit replacing an earlier one's, and landed whole in every room
    /// `ours` answers the row is as `image` gives it, so the frames its marks decide leave the
    /// offline view in the turn the row stands. A row the store holds no image of yet, or no held
    /// room names, keeps its units until the event that can place them: the row landing
    /// ([`Self::place`]) or a room seated ([`Self::replace`]). Units that do not decode land
    /// nothing and are traced, for the deployment wrote them and no answer of it is malformed.
    pub(crate) fn land(
        &mut self,
        bytes: &[u8],
        image: Image<'_>,
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        let rows = match units(bytes) {
            Ok(rows) => rows,
            Err(refusal) => {
                self.effects.push(CoreEffect::Trace {
                    span: "rooms.units".to_owned(),
                    error: refusal.to_string(),
                });
                return Ok(());
            }
        };
        for (table, row, units) in rows {
            let kept = self
                .unlanded
                .entry((table.clone(), row.clone()))
                .or_default();
            for unit in units {
                kept.insert(unit.0.clone(), unit);
            }
            self.place(&table, &row, image, ours)?;
        }
        Ok(())
    }

    /// The row `(table, row)` landed or moved in the store: the units kept for it land in every
    /// room `ours` answers it is, and go once one took them.
    pub(crate) fn place(
        &mut self,
        table: &str,
        row: &str,
        image: Image<'_>,
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        let key = (table.to_owned(), row.to_owned());
        let Some(kept) = self.unlanded.get(&key) else {
            return Ok(());
        };
        let value = image(table, row)?;
        let mut landed = false;
        for (audience, room) in &mut self.held {
            if !ours(audience, table, row, value.as_ref()) {
                continue;
            }
            for (unit, marks, cells) in kept.values() {
                room.stream.land(table, row, unit, cells, marks.clone());
            }
            landed = true;
        }
        if landed {
            self.unlanded.remove(&key);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row `(table, row)`
    /// landed, so it shows the answer under this device's own writes alone until the device is
    /// offline again, rendered again over that answer this turn. The answer names the row by the id
    /// the store files it under, which a frame may not (its author's minted id, or the hosted id of
    /// a row this device minted), so the row's render state and both names are what find it.
    pub(crate) fn landed(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        if self.held.is_empty() {
            return Ok(());
        }
        let Some(id) = filed(store, table, row) else {
            return Ok(());
        };
        if store.rooms().landed(table, &id)?
            || self.held.values().any(|room| room.stream.holds(table, row))
        {
            self.landing.insert((table.to_owned(), row.to_owned()));
            self.landing.insert((table.to_owned(), id.clone()));
            self.switched.insert((table.to_owned(), id));
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked, Departed: each room's renders that moved,
    /// written into the rows the device's reads see; answers the rows that moved, which the
    /// watches reading them run again over. Online is whether the lane is up: going offline, every
    /// row an answer switched shows its room's frames again. A row a landing wrote renders again
    /// over that answer, and after a room opened from its kept frames every row a render stood on
    /// does: the documents are a cache of the landed copies and the frames, so a render a crash cut
    /// off is made then.
    pub(crate) fn show(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut again = if self.online && !online {
            std::mem::take(&mut self.switched)
        } else {
            BTreeSet::new()
        };
        again.append(&mut self.landing);
        self.online = online;
        let mut moved = std::mem::take(&mut self.ranked);
        let switched = &self.switched;
        let mine = |table: &str, row: &str| {
            filed(store, table, row).is_some_and(|id| switched.contains(&(table.to_owned(), id)))
        };
        for room in self.held.values_mut() {
            let rows: BTreeSet<(String, String)> = again
                .iter()
                .filter(|(table, id)| room.stream.holds(table, id))
                .cloned()
                .collect();
            for (table, row, cells) in room.stream.shown(&rows, &mine) {
                let Some(id) = filed(store, &table, &row) else {
                    room.stream.unshown(&table, &row);
                    continue;
                };
                if store.rooms().show(&table, &id, &cells)? {
                    moved.push((table, id));
                }
            }
        }
        Ok(moved)
    }

    /// Rooms seated anew: every row's kept units are offered again.
    pub(crate) fn replace(&mut self, image: Image<'_>, ours: Ours<'_>) -> Result<(), StorageError> {
        let rows: Vec<(String, String)> = self.unlanded.keys().cloned().collect();
        for (table, row) in rows {
            self.place(&table, &row, image, ours)?;
        }
        Ok(())
    }

    /// This device's own leases of the room `room`, as its answers last carried them.
    fn leased(&self, room: &str) -> Vec<Vec<u8>> {
        self.own
            .as_ref()
            .and_then(|own| own.leases.get(room))
            .cloned()
            .unwrap_or_default()
    }

    /// The deployment's lease key, as this device's own answers' leases name it ([`Covered`]).
    fn deployment(&self) -> Option<[u8; 32]> {
        self.own.as_ref().and_then(|own| own.deployment)
    }

    /// docs/spec/sync/peers.yaml, Projected: this device's own leases, as its answers carried
    /// them, each presented to the links of the room it is of alone; their key is the
    /// deployment's.
    pub(crate) fn present(&mut self, leases: &[Vec<u8>]) {
        let named = leases
            .iter()
            .find_map(|lease| Leased::decode(lease).map(|leased| leased.key));
        let mut rooms: BTreeMap<String, Vec<Vec<u8>>> = BTreeMap::new();
        for lease in leases {
            if let Some(leased) = Leased::named(lease) {
                rooms.entry(leased.room).or_default().push(lease.clone());
            }
        }
        let deployment = named.or_else(|| self.deployment());
        self.own = Some(Box::new(Own {
            deployment,
            leases: rooms,
        }));
        let own = self.own.as_deref().map(|own| &own.leases);
        for ((_, row), room) in &mut self.held {
            let leases = own.and_then(|own| own.get(row)).cloned();
            room.stream.present(leases.unwrap_or_default());
        }
    }

    /// At a turn's end: every frame the rooms took or wrote kept in the store, the store synced
    /// where a stream fenced a burst carrying its own before the bytes queued after the fence
    /// (docs/spec/storage/durability.md, Marker), each message on its room's stream, and the
    /// leases links presented filed under the deployment's key.
    ///
    /// `endpoint` is the endpoint's relay while it is open; `principal` the session's members,
    /// which the session dials.
    pub(crate) fn drain(
        &mut self,
        store: &EmbeddedStore,
        endpoint: Reach<'_>,
        principal: &BTreeMap<[u8; 32], Listed>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.tell(outbox)?;
        for effect in self.effects.drain(..) {
            outbox.effect(&effect);
        }
        if matches!(endpoint, Reach::Open(_)) && std::mem::take(&mut self.redial) {
            for room in self.held.values_mut() {
                room.stream.dial();
            }
        }
        self.withdraw();
        let mut asked = false;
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
                        // docs/spec/sync/peers.yaml, Projected: a lease is filed only under the
                        // account it was answered to, so no member presents another's.
                        let presenter = room
                            .members
                            .iter()
                            .find(|member| {
                                member
                                    .devices
                                    .iter()
                                    .any(|device| device.author.account == account)
                            })
                            .and_then(|member| room.users.get(&member.root));
                        if presenter != Some(&lease.principal) {
                            continue;
                        }
                        let held = self
                            .leases
                            .entry(audience.clone())
                            .or_default()
                            .entry(account)
                            .or_default();
                        let query = (lease.query.clone(), lease.args);
                        if held.get(&query).is_none_or(|shown| shown.leased != *lease) {
                            held.insert(query, Shown::new(store, *lease));
                        }
                    }
                    Out::Dial { key } => {
                        self.wanted.insert(key);
                        asked = true;
                    }
                }
            }
        }
        if asked && let Reach::Open(relay) = endpoint {
            self.dial(store, relay, principal, outbox)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: tells every room's links its audience's tip when
    /// a keep moved a keyring since they were last told, or a stream opened.
    fn tell(&mut self, outbox: &Outbox) -> Result<(), StorageError> {
        let moves = outbox.sealer.moves();
        if self.told == Some(moves) {
            return Ok(());
        }
        self.told = Some(moves);
        let tips = outbox.sealer.tips()?;
        for room in self.held.values_mut() {
            room.stream.keyrings(&tips);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: the key records the rooms' links brought, taken
    /// by the one verifier as the deployment's answers of the same reads, and each link's tips and
    /// sender ranges answered with what it lacks of the room's audience (and with this end's tips
    /// where its log holds what this end lacks and its tips asked no reply); whether a key moved.
    pub(crate) fn keyrings(
        &mut self,
        entropy: &mut seal::Entropy,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        let mut asked = Vec::new();
        let mut brought = Vec::new();
        let mut asks = Vec::new();
        for (audience, room) in &mut self.held {
            let (tips, records) = room.stream.asked();
            asked.extend(
                tips.into_iter()
                    .map(|(link, tips, reply)| (audience.clone(), link, tips, reply)),
            );
            for (link, mut records) in records {
                let ranges = std::mem::take(&mut records.ranges);
                if !ranges.is_empty() {
                    asks.push((audience.clone(), link, records.root, ranges));
                }
                brought.push(records);
            }
        }
        let moved = outbox.sealer.linked(entropy, brought)?;
        self.tell(outbox)?;
        for (audience, link, tips, reply) in asked {
            let (records, more) = outbox.sealer.lacks(&tips)?;
            if let Some(room) = self.held.get_mut(&audience) {
                room.stream.keys(link, records);
                if more && !reply {
                    room.stream.tell(link, true);
                }
            }
        }
        for (audience, link, root, ranges) in asks {
            let records = outbox.sealer.ranged(&root, &ranges)?;
            if let (Some(records), Some(room)) = (records, self.held.get_mut(&audience)) {
                room.stream.keys(link, vec![records]);
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Departed: each own departure a room found lost withdraws this
    /// device's arrival naming it, in whichever room holds that arrival.
    fn withdraw(&mut self) {
        let Some(seed) = &self.seed else {
            return;
        };
        let lost: Vec<[u8; 32]> = self
            .held
            .values_mut()
            .flat_map(|room| room.stream.lost())
            .collect();
        let deployment = self.deployment();
        for departure in lost {
            for (audience, room) in &mut self.held {
                let lease = Covered {
                    leases: self.leases.get(audience),
                    deployment,
                };
                room.stream
                    .withdraw(&departure, &mut |digest| seed.roomed(digest), &lease);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Homes, Dialed: each key the streams asked dialed that no link
    /// reaches, no dial is out for and the session does not dial itself, at its book addresses,
    /// and through the relay when its home relay is the endpoint's own; one neither reaches
    /// counted unsent until an event moves it.
    fn dial(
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

    /// The room `room` follows its seat as the logs now name it: its log grown to `log`, each
    /// `Remove` ordered of the roots `removed` deciding its account's frames, the accounts
    /// `withheld` withholding, and each delete of its own run, `deleted`, kept.
    fn follow(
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

    /// docs/spec/sync/peers.yaml, Observed: each room's member accounts by the user its verified
    /// log roots, this device alone left out: the turns held and heard of its devices, summed, and
    /// the user whose device this end takes them from, the member itself where a device of its own
    /// carries one, none while no link does.
    pub(crate) fn rooms(&self) -> Vec<PeersRoom> {
        self.held
            .iter()
            .map(|((_, row), room)| {
                let routes: BTreeMap<Author, Route> = room.stream.routes().into_iter().collect();
                let through = |handle: u32| {
                    let carried = self.carried.get(&handle)?;
                    let (key, _) = self.links.get(&carried.link)?;
                    let member = room
                        .members
                        .iter()
                        .find(|member| member.devices.iter().any(|device| device.key == *key))?;
                    room.users.get(&member.root)
                };
                let members = room
                    .members
                    .iter()
                    .filter_map(|member| {
                        let user = room.users.get(&member.root)?;
                        let mut devices = member
                            .devices
                            .iter()
                            .filter(|device| device.author != room.me)
                            .peekable();
                        devices.peek()?;
                        let (mut held, mut heard) = (0_i64, 0_i64);
                        let mut via: Option<&String> = None;
                        for device in devices {
                            let Some(route) = routes.get(&device.author) else {
                                continue;
                            };
                            held = held.saturating_add(i64::from(route.held));
                            heard = heard.saturating_add(i64::from(route.heard));
                            if let Some(carrier) = route.via.and_then(through)
                                && (via.is_none() || carrier == user)
                            {
                                via = Some(carrier);
                            }
                        }
                        Some(PeersUser {
                            user: user.clone(),
                            held,
                            heard,
                            via: via.cloned(),
                        })
                    })
                    .collect();
                PeersRoom {
                    audience: row.clone(),
                    members,
                    deepest: room
                        .stream
                        .room()
                        .deepest()
                        .and_then(|author| room.device(author)),
                    convicted: room
                        .stream
                        .room()
                        .convicted()
                        .filter_map(|author| room.device(author))
                        .collect(),
                }
            })
            .collect()
    }

    /// docs/spec/sync/keys.yaml, Leave: the devices of this device's own account, other than
    /// itself, that a proof one of its rooms holds convicts, by key.
    pub(crate) fn convicted(&self) -> BTreeSet<[u8; 32]> {
        self.held
            .values()
            .flat_map(|room| {
                room.stream
                    .room()
                    .convicted()
                    .filter(|author| author.account == room.me.account && *author != room.me)
                    .filter_map(|author| {
                        room.members
                            .iter()
                            .flat_map(|member| member.devices.iter())
                            .find(|device| device.author == author)
                            .map(|device| device.key)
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

/// A harness's handle on one device's rooms (docs/spec/sync/peers.yaml, Homes, Dialed): the room
/// the logs seat it in, the homes the book holds, the endpoint's relay, and the effects its dials
/// and streams ask, decoded.
#[cfg(feature = "counters")]
pub struct Bench {
    rooms: Rooms,
    outbox: Outbox,
    /// The rows the harness's store holds, by table and hosted id: each one held is the room's.
    rows: BTreeMap<(String, String), Value>,
}

#[cfg(feature = "counters")]
impl Bench {
    /// The room of the audience row `audience` under its keyring `root`, seating `me` among
    /// `members`, at the device whose key is `key` and seed `secret`.
    ///
    /// # Errors
    /// The store's.
    pub fn open(
        store: &EmbeddedStore,
        audience: (String, String),
        root: Digest,
        me: Author,
        members: Vec<Member>,
        key: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<Self, StorageError> {
        Self::logged(
            store,
            (audience, root, me, members),
            (key, secret),
            Vec::new(),
            false,
        )
    }

    /// [`Self::open`], the room's audience logs `logs` as the keys verified them, each root's
    /// chain digest and era at each length from 0, oldest root first and the newest last, `read`
    /// through the deployment's answer or not (docs/spec/sync/peers.yaml, Room;
    /// docs/spec/sync/keys.yaml, Succeeded).
    ///
    /// # Errors
    /// The store's.
    pub fn logged(
        store: &EmbeddedStore,
        (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
        (key, secret): (&[u8; 32], &[u8; 32]),
        mut logs: Vec<Vec<(Digest, Era)>>,
        read: bool,
    ) -> Result<Self, StorageError> {
        let mut rooms = Rooms::default();
        let log = logs.pop().unwrap_or_default();
        let seated = Seated {
            audience,
            root,
            me,
            members,
            users: BTreeMap::new(),
            withheld: Vec::new(),
            removed: Vec::new(),
            log,
            before: logs,
            read,
            deleted: Vec::new(),
        };
        rooms.stand(store, vec![seated], key, secret)?;
        Ok(Self {
            rooms,
            outbox: Outbox::default(),
            rows: BTreeMap::new(),
        })
    }

    /// The commit of `push`, whose run wrote `written`, written by the replica `replica`, every
    /// row it wrote the room's.
    ///
    /// # Errors
    /// The store's.
    pub fn committed(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&Push, &storage::Writes),
        replica: [u8; 16],
    ) -> Result<(), StorageError> {
        self.rooms
            .committed(store, (push, written), replica, &|_, _, _, _| true)
    }

    /// Bytes of the room stream `channel` on `link`.
    pub fn received(&mut self, link: u32, channel: u32, bytes: &[u8]) {
        self.rooms.received(link, channel, bytes);
    }

    /// An answer's room units (`Answer.rooms`), as the core lands them.
    ///
    /// # Errors
    /// The store's.
    pub fn land(&mut self, units: &[u8]) -> Result<(), StorageError> {
        let rows = &self.rows;
        self.rooms.land(
            units,
            &|table, row| Ok(rows.get(&(table.to_owned(), row.to_owned())).cloned()),
            &|_, _, _, value| value.is_some(),
        )
    }

    /// The row `(table, row)` lands in the store as `value`, as a page's answer writes it.
    ///
    /// # Errors
    /// The store's.
    pub fn write(&mut self, table: &str, row: &str, value: Value) -> Result<(), StorageError> {
        self.rows.insert((table.to_owned(), row.to_owned()), value);
        let rows = &self.rows;
        self.rooms.place(
            table,
            row,
            &|table, row| Ok(rows.get(&(table.to_owned(), row.to_owned())).cloned()),
            &|_, _, _, value| value.is_some(),
        )
    }

    /// Whether a room shows a placed write standing at the cell `(table, row, field)`.
    #[must_use]
    pub fn shows(&self, table: &str, row: &str, field: &str) -> bool {
        self.rooms.held.values().any(|room| {
            room.stream
                .render(table, row, field)
                .is_some_and(|rendered| rendered.standing.is_some())
        })
    }

    /// Frames the rooms hold that wait for their audience log to reach their anchor.
    #[must_use]
    pub fn waits(&self) -> usize {
        self.rooms
            .held
            .values()
            .map(|room| room.stream.room().waits())
            .sum()
    }

    /// The bytes the parked streams hold.
    #[must_use]
    pub fn parked(&self) -> usize {
        self.rooms
            .parked
            .values()
            .map(|(_, bytes)| bytes.len())
            .sum()
    }

    /// The asks the driver subscribes to.
    #[must_use]
    pub fn asks(&self) -> &[Home] {
        self.rooms.asks()
    }

    /// The book's homes moved: read again, as a directory answer's turn does.
    ///
    /// # Errors
    /// The store's.
    pub fn rehome(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.rooms.rehome(store)
    }

    /// The endpoint opened, or a link ended.
    pub const fn reach(&mut self) {
        self.rooms.reach();
    }

    /// The link to `key` came up.
    pub fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        self.rooms.linked(link, key, dialed);
    }

    /// A room stream on `link` came up.
    pub fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
        self.rooms.streamed(link, stream, opened);
    }

    /// The turn's end with the endpoint as `endpoint` stands: the effects
    /// the rooms released, each the loop answers decoded.
    ///
    /// # Errors
    /// The store's, or effects that do not decode.
    pub fn turn(
        &mut self,
        store: &EmbeddedStore,
        endpoint: Reach<'_>,
    ) -> Result<Vec<CoreEffect>, StorageError> {
        self.rooms
            .drain(store, endpoint, &BTreeMap::new(), &mut self.outbox)?;
        let released = self.outbox.release();
        let mut input = Reader::new(&released);
        let mut effects = Vec::new();
        while !input.rest().is_empty() {
            match CoreEffect::peek(&mut input) {
                Ok(Ok(effect)) => effects.push(effect),
                Ok(Err(_)) => {}
                Err(refusal) => return Err(undecoded(&refusal)),
            }
        }
        Ok(effects)
    }

    /// Dials the streams asked that no link or address could carry.
    #[must_use]
    pub const fn unsent(&self) -> u64 {
        self.rooms.unsent
    }

    /// This device's own leases, as its answers carried them, which name the deployment's key.
    pub fn present(&mut self, leases: &[Vec<u8>]) {
        self.rooms.present(leases);
    }

    /// The account rooted at `root` is the user `user`, as its keyring names it.
    pub fn user(&mut self, root: Digest, user: &str) {
        for room in self.rooms.held.values_mut() {
            room.users.insert(root, user.to_owned());
        }
    }

    /// docs/spec/sync/peers.yaml, Observed: the rooms as the `peers` report names them.
    #[must_use]
    pub fn rooms(&self) -> Vec<PeersRoom> {
        self.rooms.rooms()
    }

    /// docs/spec/sync/keys.yaml, Leave: the devices of this device's account the rooms' proofs
    /// convict, which each turn hands the keys to remove.
    #[must_use]
    pub fn convicted(&self) -> BTreeSet<[u8; 32]> {
        self.rooms.convicted()
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign cells the rooms' own records claim.
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.rooms
            .held
            .values()
            .map(|room| room.stream.claimants())
            .sum()
    }

    /// The most leases the rooms hold of any one member account.
    #[must_use]
    pub fn leases(&self) -> usize {
        self.rooms
            .leases
            .values()
            .flat_map(BTreeMap::values)
            .map(BTreeMap::len)
            .max()
            .unwrap_or_default()
    }
}

#[cfg(feature = "counters")]
#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded(refusal: &value::Refusal) -> StorageError {
    StorageError::Invariant(refusal.to_string())
}
