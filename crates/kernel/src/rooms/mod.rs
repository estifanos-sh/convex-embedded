//! docs/spec/sync/peers.yaml, Room, Projected, Observed; docs/spec/storage/durability.md, Marker

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::broken::{Broken, Took};
use binding::{
    CoreEffect, PeersDevice, PeersLink, PeersPlace, PeersRemoval, PeersRoom, PeersRoute, PeersUser,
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
mod links;
mod placed;
mod report;

pub(crate) use self::account::Approval;
#[cfg(feature = "counters")]
pub use self::bench::Bench;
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
}

#[must_use]
#[derive(Default)]
pub(crate) struct Delta(Vec<(Scope, remote::link::room::Delta)>);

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

#[derive(Default)]
pub(crate) struct Rooms {
    held: BTreeMap<Scope, Room>,
    links: BTreeMap<u32, Link>,
    /// docs/spec/sync/peers.yaml, Room
    carried: BTreeMap<u32, Carried>,
    next: u32,
    effects: Vec<CoreEffect>,
    /// docs/spec/storage/durability.md, Marker
    fenced: Option<(u32, u64)>,
    seed: Option<seal::Seed>,
    /// docs/spec/sync/peers.yaml, Dialed
    pub(crate) unsent: u64,
    /// docs/spec/sync/peers.yaml, Homes
    asks: Vec<Home>,
    homes: BTreeMap<[u8; 32], Option<String>>,
    /// docs/spec/sync/peers.yaml, Dialed
    wanted: BTreeMap<[u8; 32], Dial>,
    /// docs/spec/sync/peers.yaml, Dialed
    redial: bool,
    dials_owed: bool,
    /// docs/spec/sync/peers.yaml, Homes
    moved: bool,
    /// docs/spec/sync/peers.yaml, Observed
    reported: Option<report::Reported>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    told: Option<u64>,
    /// docs/spec/sync/peers.yaml, Room
    me: [u8; 32],
    /// docs/spec/sync/peers.yaml, Observed
    pub(crate) refusal: Option<&'static str>,
    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) principal: Option<String>,
    /// docs/spec/sync/peers.yaml, Carried
    custodied: Option<i64>,
    /// docs/spec/sync/peers.yaml, Keyrings; docs/spec/storage/end.md, Failed
    unanswered: Unanswered,
    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/end.md, Failed
    unshown: Moved,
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
            if let Some(room) = self.held.get_mut(&scope) {
                room.stream.publish(landing);
            }
        }
    }

    fn event<T>(
        &mut self,
        store: &storage::Step<'_>,
        work: impl FnOnce(
            &storage::room::Event<'_, '_>,
            &mut [(Scope, remote::link::room::Draft<'_>)],
            Option<&seal::Seed>,
        ) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut streams: Vec<_> = self
            .held
            .iter()
            .map(|(scope, room)| (scope.clone(), room.stream.reading()))
            .collect();
        let result = store
            .rooms()
            .event(|event| work(event, &mut streams, self.seed.as_ref()))?;
        let landing = Delta(
            streams
                .into_iter()
                .map(|(scope, reading)| (scope, reading.finish()))
                .collect(),
        );
        self.publish(landing);
        Ok(result)
    }

    pub(crate) fn drive(&mut self, store: &EmbeddedStore, broken: &mut Broken) {
        for room in self.held.values_mut() {
            let pending: Vec<_> = room.stream.pending().collect();
            for link in pending {
                self.reported = None;
                let Some(owed) = room.stream.incoming(link) else {
                    continue;
                };
                match broken.step(store, owed, &mut &room.stream, |input, stream, _| {
                    stream.read_incoming(link, input)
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
        }
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(crate) fn framing(&self) -> bool {
        self.seed.is_some() && !self.held.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn stand(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        seated: Vec<Seated>,
        key: &[u8; 32],
        secret: &[u8; 32],
        online: bool,
    ) -> Result<Moved, StorageError> {
        self.reported = None;
        self.seed = seal::Seed::take(secret.to_vec()).filter(|seed| seed.key() == *key);
        self.restand();
        let mut kept = BTreeSet::new();
        let mut opened = false;
        for mut seat in seated {
            if self
                .held
                .get(&seat.scope)
                .is_none_or(|room| room.root != seat.root)
            {
                let (stream, shown) =
                    self.opened((store, step), &mut seat, (key, secret), online)?;
                self.unshown.join(shown);
                if let Some(old) = self.held.get_mut(&seat.scope) {
                    Self::release(
                        step,
                        &mut old.stream,
                        &self.carried,
                        (&mut self.effects, &mut self.fenced),
                        &mut self.unsent,
                    )?;
                }
                self.told = None;
                opened = true;
                self.held.insert(
                    seat.scope.clone(),
                    Room {
                        root: seat.root,
                        members: seat.members.clone(),
                        users: seat.users.clone(),
                        stream,
                    },
                );
            }
            let Some(room) = self.held.get_mut(&seat.scope) else {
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
                self.unshown.join(room.stream.seat(seat.me, &seat.members)?);
                room.members = seat.members;
            }
            room.users = seat.users;
            self.unshown.join(Self::follow(
                self.seed.as_ref(),
                room,
                &seat.log,
                &seat.removed,
                &seat.withheld,
                &seat.deleted,
            )?);
            self.unshown
                .join(room.stream.order(|order, _| order.answer(seat.read))?.1);
            kept.insert(seat.scope);
        }
        let removed: Vec<_> = self
            .held
            .keys()
            .filter(|scope| !kept.contains(*scope))
            .cloned()
            .collect();
        for scope in removed {
            let moved = self.unseat(step, &scope)?;
            self.unshown.join(moved);
            self.held.remove(&scope);
        }
        self.ask(key);
        self.moved = true;
        self.rehome(step)?;
        let gone: Vec<u32> = self
            .carried
            .iter()
            .filter(|(_, carried)| !self.held.contains_key(&carried.scope))
            .map(|(handle, _)| *handle)
            .collect();
        for handle in gone {
            self.uncarry(handle);
        }
        let moved = self.unpark();
        self.unshown.join(moved);
        if opened && !online {
            let moved = self.down(step)?;
            self.unshown.join(moved);
        }
        Ok(std::mem::take(&mut self.unshown))
    }

    /// docs/spec/sync/peers.yaml, Room
    fn opened(
        &self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        seat: &mut Seated,
        (key, secret): (&[u8; 32], &[u8; 32]),
        online: bool,
    ) -> Result<(Stream, Moved), StorageError> {
        let mut followed = Vec::new();
        if online {
            let mut rows = BTreeSet::new();
            for page in step.remote().held().list()? {
                for print in page
                    .prints
                    .iter()
                    .filter(|print| seat.tables.contains_key(print.table.as_ref()))
                {
                    if (seat.rule)(
                        &|table, id| Ok(step.id().resolve(table, id)?.hosted()),
                        &print.table,
                        &print.id,
                        stored(step, &print.table, &print.id)?.as_ref(),
                    )? && let Some(id) = filed(step, &print.table, &print.id)?
                    {
                        rows.insert((print.table.to_string(), id));
                    }
                }
            }
            followed = step
                .fields()
                .prepare(&rows.into_iter().collect::<Vec<_>>())?;
        }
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
        let mut moved = Self::logged(&mut stream, &seat.before, &seat.log)?;
        moved.join(stream.restore()?.1);
        moved.followed.extend(followed);
        for (handle, carried) in &self.carried {
            if carried.scope == seat.scope
                && let Some(link) = self.links.get(&carried.link)
            {
                stream.join(*handle, &link.key);
            }
        }
        stream.dial();
        Ok((stream, moved))
    }

    /// docs/spec/sync/peers.yaml, Room, Released
    fn unseat(&mut self, store: &storage::Step<'_>, scope: &Scope) -> Result<Moved, StorageError> {
        let Some(room) = self.held.get_mut(scope) else {
            return Ok(Moved::default());
        };
        Self::release(
            store,
            &mut room.stream,
            &self.carried,
            (&mut self.effects, &mut self.fenced),
            &mut self.unsent,
        )?;
        if self.seed.is_none() {
            return Ok(Moved::default());
        }
        self.event(store, |event, streams, _| {
            let Some((_, reading)) = streams.iter_mut().find(|(at, _)| at == scope) else {
                return Ok(Moved::default());
            };
            let name = reading.name().to_owned();
            let ((again, me), mut moved) =
                reading.lend_in(event, |_, order| (order.met(), order.room.me()))?;
            moved.join(reading.unseat_in(event)?);
            let mut claimed = BTreeSet::new();
            if !again.is_empty() {
                for (at, other) in streams {
                    if at == scope {
                        continue;
                    }
                    let (met, shown) = other.lend_in(event, |_, order| order.met())?;
                    claimed.extend(met);
                    moved.join(shown);
                }
            }
            let unclaimed: Vec<(String, String)> = again.difference(&claimed).cloned().collect();
            event.clear(&name, me, &unclaimed)?;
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
            if let Side::Dialed(opening) = &mut link.side {
                opening.clear();
            }
        }
        self.carried.clear();
        self.held.clear();
        self.asks.clear();
        self.dials_owed = false;
        self.unshown = Moved::default();
        unasked(&mut self.wanted, &|_| false);
        self.told = None;
        self.reported = None;
        anchors
    }

    /// docs/spec/sync/peers.yaml, Homes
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

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn settled(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
        (mutation_id, rejected): (&str, bool),
        mapped: &[remote::link::room::Place],
        framed: Option<&[String]>,
    ) -> Result<Moved, StorageError> {
        self.decided(
            store,
            principal,
            Some((mutation_id, rejected, mapped)),
            framed,
        )
    }

    /// docs/spec/sync/peers.yaml, Released, Carried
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
        settlement: Option<(&str, bool, &[remote::link::room::Place])>,
        framed: Option<&[String]>,
    ) -> Result<Moved, StorageError> {
        self.reported = None;
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        self.event(store, |event, streams, seed| {
            let mut moved = Moved::default();
            for (_, stream) in streams {
                if framed.is_some_and(|rooms| !rooms.iter().any(|room| room == stream.name())) {
                    continue;
                }
                moved.join(
                    stream
                        .lend_in(event, |stream, order| {
                            if let Some((mutation, rejected, _)) = settlement {
                                order.room.answered(&principal.writer, principal.counter);
                                order.room.claims_mut().settle(mutation, rejected);
                            }
                            let Some(seed) = seed else {
                                return;
                            };
                            let Some((header, _)) =
                                order.room.principal(&principal.writer, principal.counter)
                            else {
                                return;
                            };
                            let (author, turn, digest) =
                                (header.author, header.turn, header.digest);
                            if let Some((_, false, mapped)) = settlement {
                                let pairs =
                                    remote::link::room::carried(order, (author, turn), mapped);
                                if pairs.is_empty() {
                                    return;
                                }
                                let signature = seed
                                    .said(&remote::link::room::paired_statement(&digest, &pairs));
                                stream.pairing(order, None, (author, turn), pairs, signature);
                            } else {
                                let signature = seed.said(&remote::link::room::statement(&digest));
                                stream.deciding(order, None, (author, turn), signature);
                            }
                            order.room.answered(&principal.writer, principal.counter);
                        })?
                        .1,
                );
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Room
    fn unpark(&mut self) -> Moved {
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
    pub(crate) fn asks(&self) -> &[Home] {
        &self.asks
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(crate) const fn moved(&mut self) -> bool {
        std::mem::replace(&mut self.moved, false)
    }

    /// docs/spec/sync/peers.yaml, Homes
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

    /// docs/spec/sync/peers.yaml, Scope, Observed
    pub(crate) fn accounted(&self) -> u32 {
        let links: BTreeSet<u32> = self
            .carried
            .values()
            .filter(|carried| matches!(carried.scope, Scope::Account { .. }))
            .map(|carried| carried.link)
            .collect();
        u32::try_from(links.len()).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/peers.yaml, Observed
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
