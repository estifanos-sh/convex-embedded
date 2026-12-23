//! docs/spec/sync/peers.yaml, Room, Projected, Fingers, Observed, Signed; docs/spec/sync/link.yaml, Framed

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use self::members::Members;
use self::wired::Wired;
use sequence::room::Header;
pub use sequence::room::{Author, Era, Marks, Reference, Scope};
use storage::push::{Image, Push};
pub use storage::room::Room;
pub use storage::room::{CellKey, Epoch, Presence, Proof, UnitKey};
use storage::room::{Effect, Event, Frame, Keep, Order, Pruned, Sign, Taken, Verdict, Write};
use storage::{EmbeddedStore, Owed, StorageError};
use value::{Digest, Domain, Hasher, Reader, Refusal, Value, Writer};

use super::BOUND;
use super::fingers::{Head, Heads, Overlay, Route, Routes, Seat, Witness};
use super::inbound::{Inbound, Next};
use super::tree::Key;
use super::wire::{self, Records, Tip};

mod bytes;
mod custody;
mod deletes;
mod links;
mod members;
mod messages;
mod reading;
mod traffic;
mod types;
mod wired;

pub use self::bytes::Packet;
#[cfg(feature = "counters")]
pub use self::bytes::told;
pub use self::reading::{Delta, Draft};
pub use self::traffic::{Claims, Framer, Ours, Stood, concerned, frames};
pub use self::types::{
    Claim, Deletion, Device, Member, Message, Motion, Named, Place, Principal, statement,
};
pub use self::wired::{FRAME, KEYS, Told, Unit, body, digest, landed, units};
pub use storage::room::Record;
#[cfg(feature = "counters")]
pub use storage::room::STOOD;

pub use storage::room::{Tables, projected};

/// docs/spec/sync/peers.yaml, Released
pub type Rendered = (String, String, Vec<(String, storage::room::Shown)>);

/// docs/spec/sync/peers.yaml, Projected
pub type Rule =
    std::rc::Rc<dyn Fn(&Resolve<'_>, &str, &str, Option<&Value>) -> Result<bool, StorageError>>;

/// docs/spec/storage/ids.md, Decoded
pub type Resolve<'r> = dyn Fn(&str, value::RowId<'_>) -> Result<Option<String>, StorageError> + 'r;

/// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Added
enum Deleted {
    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Added
    Refused,
    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Added
    Held,
    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Added
    New([u8; 32]),
}

/// docs/spec/sync/link.yaml, Driven
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Send {
        link: u32,
        message: Box<Message>,
    },
    /// docs/spec/storage/durability.md, Marker
    Fence,
    /// docs/spec/sync/peers.yaml, Fingers, Dialed
    Dial {
        key: Key,
    },
    /// docs/spec/sync/peers.yaml, Gated
    Refuse {
        link: u32,
    },
    /// docs/spec/sync/peers.yaml, Signed, Bounded
    Fault {
        link: u32,
    },
    /// docs/spec/storage/end.md, Failed
    Undecoded {
        link: u32,
    },
}

impl Out {
    // docs/spec/errors/codes.yaml, PeerRefused
    #[must_use]
    pub const fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::Refuse { .. } | Self::Fault { .. } => Some("identity"),
            Self::Undecoded { .. } => Some("contract"),
            Self::Send { .. } | Self::Fence | Self::Dial { .. } => None,
        }
    }
}

/// docs/spec/sync/peers.yaml, Carried
pub type Carried = (Vec<u8>, [u8; 64], Vec<(String, String)>);

/// docs/spec/sync/link.yaml, Counted
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// docs/spec/sync/peers.yaml, Ranked
    pub landings: u64,
    pub bodies: u64,
    pub headers: u64,
    /// docs/spec/sync/link.yaml, Counted; docs/spec/sync/peers.yaml, Room
    pub withheld: u64,
    /// docs/spec/sync/peers.yaml, Room
    pub ahead: u64,
    pub heads: u64,
    pub taken: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub refused: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub forged: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub proofs: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub copied: u64,
    /// docs/spec/sync/peers.yaml, Keyrings
    pub tips: u64,
    pub keys: u64,
    pub key_bytes: u64,
    /// docs/spec/sync/peers.yaml, Released
    pub verdicts: u64,
    pub dropped: u64,
    pub answered: u64,
    /// docs/spec/sync/link.yaml, Counted
    pub rendered: u64,
    /// docs/spec/sync/peers.yaml, Released
    pub rows: u64,
    pub cells: u64,
    pub offered: u64,
    pub logged: u64,
}

/// docs/spec/sync/peers.yaml, Link, Room
#[derive(Clone, Copy)]
enum Greeted {
    Unopened,
    Awaited,
    Held { log: (u32, u32), first: u32 },
}

struct Far {
    author: Author,
    greeted: Greeted,
    takes: BTreeSet<Author>,
    /// docs/spec/sync/peers.yaml, Link
    vector: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Forked
    proved: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Room
    ahead: BTreeSet<(u32, u32, Author, u32)>,
    inbound: Owed<Packet>,
    /// docs/spec/sync/peers.yaml, Carried
    lane: bool,
}

/// docs/spec/sync/peers.yaml, Room
pub struct Stream {
    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    store: Arc<EmbeddedStore>,
    order: u64,
    /// docs/spec/sync/peers.yaml, Scope
    name: Arc<str>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    ring: Key,
    /// docs/spec/sync/peers.yaml, Room
    tips: Vec<Tip>,
    asked: Vec<Told>,
    brought: Vec<(u32, Records)>,
    key: Key,
    secret: Key,
    /// docs/spec/sync/peers.yaml, Checked
    tables: Tables,
    /// docs/spec/sync/peers.yaml, Projected
    rule: Rule,
    members: Members,
    overlay: Overlay,
    witness: Witness,
    links: BTreeMap<u32, Far>,
    routes: Routes,
    heads: Heads,
    out: Vec<Out>,
    pub counts: Counts,
    /// docs/spec/sync/peers.yaml, Released
    told: BTreeMap<(Author, u32), BTreeSet<Author>>,
    /// docs/spec/sync/peers.yaml, Carried
    lane: bool,
    carrying: Vec<(wire::Replica, Push)>,
    /// docs/spec/sync/peers.yaml, Carried
    handed: BTreeMap<([u8; 16], u64), u32>,
    unhanded: bool,
}

#[cfg(feature = "counters")]
#[cold]
#[optimize(size)]
#[inline(never)]
fn injected() -> StorageError {
    StorageError::Invariant("a room's event failed as the bench asked".to_owned())
}

/// docs/spec/sync/peers.yaml, Released
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Moved {
    pub rows: Vec<(String, String)>,
    pub placed: Vec<storage::PlacedHeld>,
    pub left: Vec<storage::LeftHeld>,
    pub followed: Vec<String>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub paired: Vec<String>,
    /// docs/spec/sync/pages.yaml, Rewritten
    pub unprinted: Vec<(String, [u8; 8])>,
}

impl Moved {
    /// docs/spec/sync/peers.yaml, Released
    pub fn join(&mut self, other: Self) {
        self.rows.extend(other.rows);
        self.placed.extend(other.placed);
        self.left.extend(other.left);
        self.followed.extend(other.followed);
        self.paired.extend(other.paired);
        self.unprinted.extend(other.unprinted);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
            && self.placed.is_empty()
            && self.left.is_empty()
            && self.followed.is_empty()
            && self.paired.is_empty()
            && self.unprinted.is_empty()
    }
}

/// docs/spec/sync/peers.yaml, Scope
pub const NAMED: usize = 64;

/// docs/spec/sync/peers.yaml, Scope
#[must_use]
pub fn named(scope: &Scope) -> String {
    match scope {
        Scope::Account { root } => value::Hex::encode(root),
        Scope::Audience { audience } => audience.clone(),
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn new(
        (store, scope): (Arc<EmbeddedStore>, Scope),
        ring: Key,
        key: Key,
        me: Author,
        secret: &Key,
        members: &[Member],
        (tables, rule): (Tables, Rule),
    ) -> Self {
        let name = named(&scope);
        let order = store.rooms().seat(Room::new(me, scope));
        let seats: Vec<_> = members
            .iter()
            .map(|member| Seat {
                root: member.root,
                admitted: member.admitted,
                devices: member.devices.iter().map(|device| device.key).collect(),
            })
            .collect();
        let roots: Vec<_> = members.iter().map(|member| member.root).collect();
        let mut membership = Members::default();
        membership.seat(members);
        Self {
            store,
            order,
            name: Arc::from(name),
            ring,
            tips: Vec::new(),
            asked: Vec::new(),
            brought: Vec::new(),
            key,
            secret: *secret,
            tables,
            rule,
            members: membership,
            overlay: Overlay::new(ring, &seats),
            witness: Witness::new(secret, &roots),
            links: BTreeMap::new(),
            routes: Routes::default(),
            heads: Heads::default(),
            out: Vec::new(),
            counts: Counts::default(),
            told: BTreeMap::new(),
            lane: false,
            carrying: Vec::new(),
            handed: BTreeMap::new(),
            unhanded: false,
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn seat(
        &mut self,
        me: Author,
        members: &[Member],
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<Moved, StorageError> {
        let seats: Vec<Seat> = members
            .iter()
            .map(|member| Seat {
                root: member.root,
                admitted: member.admitted,
                devices: member.devices.iter().map(|device| device.key).collect(),
            })
            .collect();
        let roots: Vec<Key> = members.iter().map(|member| member.root).collect();
        let mut seated_members = self.members.clone();
        seated_members.seat(members);
        let mut reading = Draft::new(self, &seated_members);
        reading.covers = covers;
        let store = self.store();
        let moved = store.rooms().event(|event| {
            Ok(reading
                .lend_in(event, |stream, order| {
                    if order.room.me() != me {
                        order.room.restore(me);
                    }
                    let verdicts: Vec<_> = stream.told.iter().map(|(key, _)| *key).collect();
                    for key in verdicts {
                        stream.retire(order, key);
                    }
                })?
                .1)
        })?;
        let landing = reading.finish();
        self.publish(landing);
        self.members = seated_members;
        self.overlay.seat(&seats);
        self.witness = Witness::new(&self.secret, &roots);
        let seated: BTreeSet<Author> = self.members.authors().copied().collect();
        let gone: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| !seated.contains(&far.author))
            .map(|(link, _)| *link)
            .collect();
        for link in gone {
            self.links.remove(&link);
            self.heads.closed(link);
            self.out.push(Out::Refuse { link });
        }
        Ok(moved)
    }

    #[must_use]
    pub fn fencing(&self) -> bool {
        self.out.iter().any(|out| matches!(out, Out::Fence))
    }

    /// docs/spec/sync/peers.yaml, Due
    #[must_use]
    pub fn owes(&self) -> bool {
        !self.out.is_empty()
            || !self.asked.is_empty()
            || !self.brought.is_empty()
            || self.pending().next().is_some()
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn effects(&mut self) -> std::vec::Drain<'_, Out> {
        self.out.drain(..)
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    pub fn room<T>(&self, read: impl FnOnce(&Room) -> T) -> Option<T> {
        self.store.rooms().view(self.order, read)
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Savepoint
    fn lend<T>(
        &mut self,
        work: impl FnOnce(&mut Draft<'_>, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.lend_by(None, work)
    }

    /// docs/spec/sync/peers.yaml, Room, Released
    fn lend_by<T>(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
        work: impl FnOnce(&mut Draft<'_>, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.stepped(covers, |event, reading| reading.lend_in(event, work))
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Savepoint
    fn stepped<T>(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
        work: impl FnOnce(&Event<'_, '_>, &mut Draft<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let store = Arc::clone(&self.store);
        let mut reading = self.reading();
        reading.covers = covers;
        let done = store.rooms().event(|event| work(event, &mut reading))?;
        let landing = reading.finish();
        self.publish(landing);
        Ok(done)
    }

    #[must_use]
    pub fn reading(&self) -> Draft<'_> {
        Draft::new(self, &self.members)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room, Forked, Released; docs/spec/storage/durability.md, Marker, Savepoint
    pub fn lend_in<T>(
        &mut self,
        event: &Event<'_, '_>,
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.lend_as(event, (false, &BTreeSet::new()), work)
    }

    /// docs/spec/sync/peers.yaml, Released
    fn lend_as<T>(
        &mut self,
        event: &Event<'_, '_>,
        (closing, again): (bool, &BTreeSet<(String, String)>),
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        let mut moved = Moved::default();
        if !event.seated(self.order) {
            moved = self.seated(event)?.1;
        }
        let name = Arc::clone(&self.name);
        let mut read = 0;
        let done = event.order((self.order, &name), |order| {
            let done = work(self, order);
            self.prune(order);
            let mut shown = self.show_in(event, order, closing, again);
            let renamed = std::mem::take(&mut self.renamed);
            shown.rows.extend(renamed.rows);
            shown.paired.extend(renamed.hosted);
            let keep = self.kept_in(order);
            order.facts.keep(&keep);
            read = order.facts.reads();
            (done, shown)
        });
        self.counts.landings = self.counts.landings.saturating_add(read);
        match done {
            Ok((done, shown)) => {
                moved.join(shown);
                Ok((done, moved))
            }
            Err(error) => Err(error),
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub fn store(&self) -> Arc<EmbeddedStore> {
        Arc::clone(&self.store)
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn merges(&self, table: &str) -> bool {
        self.tables.contains_key(table)
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn rule(&self) -> Rule {
        std::rc::Rc::clone(&self.rule)
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub fn me(&self) -> Option<Author> {
        self.store.rooms().me(self.order)
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    fn peek<T>(&self, read: impl FnOnce(&Self, &Order<'_, '_>) -> T) -> Result<T, StorageError> {
        self.store
            .rooms()
            .event(|event| event.order((self.order, &self.name), |order| read(self, order)))
    }

    /// docs/spec/sync/link.yaml, Counted
    #[cfg(feature = "counters")]
    pub fn fail(&mut self) -> Result<(), StorageError> {
        self.lend(|_, order| order.facts.fail(injected()))
            .map(|_| ())
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    pub fn order<T>(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
        work: impl FnOnce(&mut Room, &mut dyn storage::room::Snapshots) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.lend_by(covers, |_, order| work(order.room, &mut &order.facts))
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn silenced(&self) -> bool {
        self.room(Room::silenced).unwrap_or(true)
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Released, Departed
    pub fn shown(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &dyn Fn(&str, &str) -> bool,
    ) -> Result<Vec<Rendered>, StorageError> {
        Ok(self
            .lend(|stream, order| {
                let mut walked = 0;
                let shown = order
                    .rows(again)
                    .into_iter()
                    .map(|(table, row)| {
                        let (cells, _) =
                            order.showing((&table, &row), switched(&table, &row), &mut walked);
                        (table, row, cells)
                    })
                    .collect();
                order.room.rendered();
                stream.counts.rendered += walked;
                shown
            })?
            .0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Released, Departed
    fn show_in(
        &mut self,
        event: &Event<'_, '_>,
        order: &mut Order<'_, '_>,
        closing: bool,
        again: &BTreeSet<(String, String)>,
    ) -> Moved {
        if again.is_empty() && !order.room.owes() {
            return Moved::default();
        }
        let rule = std::rc::Rc::clone(&self.rule);
        let resolve = |table: &str, id: value::RowId<'_>| Ok(event.resolve(table, id)?.filed());
        let (mut walked, mut rows, mut cells, mut offered, mut logged) = (0, 0, 0, 0, 0);
        let renders = order.renders(
            (&self.tables, again),
            &|table, id, switched| match self.covers {
                _ if closing => Ok(true),
                Some(covers) => event.switched((table, id), &self.name, switched, covers),
                None => Ok(switched == storage::room::Switched::Marked),
            },
            &|table, id, value| Ok(closing || rule(&resolve, table, id, value)?),
            (
                &mut |render| {
                    rows += 1;
                    cells += u64::try_from(render.cells.len()).unwrap_or(u64::MAX);
                    for (_, cell) in &render.cells {
                        match cell {
                            storage::room::Shown::Held { placed, .. } => offered += placed.len(),
                            storage::room::Shown::Logged { rows, .. } => logged += rows.len(),
                            _ => {}
                        }
                    }
                },
                &mut walked,
            ),
        );
        let renders = match renders {
            Ok(renders) => renders,
            Err(error) => {
                order.facts.fail(error);
                return Moved::default();
            }
        };
        self.counts.rendered += walked;
        self.counts.rows += rows;
        self.counts.cells += cells;
        self.counts.offered += u64::try_from(offered).unwrap_or(u64::MAX);
        self.counts.logged += u64::try_from(logged).unwrap_or(u64::MAX);
        let Some((rows, rendered)) = order.facts.render(&renders) else {
            return Moved::default();
        };
        for render in renders.iter().filter(|render| {
            rendered
                .unlanded
                .iter()
                .any(|(table, id)| *table == render.table && *id == render.id)
        }) {
            order.unshowing(&render.table, &render.row);
        }
        Moved {
            rows,
            placed: rendered.placed,
            left: rendered.left,
            unprinted: rendered.unprinted,
            ..Moved::default()
        }
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn again_in(
        &mut self,
        event: &Event<'_, '_>,
        rows: &BTreeSet<(String, String)>,
    ) -> Result<Moved, StorageError> {
        Ok(self.lend_as(event, (false, rows), |_, _| ())?.1)
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Released
    pub fn again(&mut self, rows: &BTreeSet<(String, String)>) -> Result<Moved, StorageError> {
        self.stepped(None, |event, reading| reading.again_in(event, rows))
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Released
    pub fn holds_in(
        &mut self,
        event: &Event<'_, '_>,
        table: &str,
        row: &str,
    ) -> Result<(bool, Moved), StorageError> {
        self.lend_in(event, |stream, order| {
            order.holding(&stream.tables, table, row)
        })
    }

    /// docs/spec/sync/peers.yaml, Frame; docs/spec/sync/pages.yaml, Applied
    pub fn released_in(
        &mut self,
        event: &Event<'_, '_>,
        table: &str,
        row: &str,
    ) -> Result<Moved, StorageError> {
        Ok(self
            .lend_in(event, |_, order| order.released(table, row))?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Room, Released
    pub fn unseat_in(&mut self, event: &Event<'_, '_>) -> Result<Moved, StorageError> {
        let (met, mut moved) = self.lend_in(event, |_, order| order.met())?;
        moved.join(self.lend_as(event, (true, &met), |_, _| ())?.1);
        Ok(moved)
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Released, Departed
    pub fn row_shown(
        &mut self,
        table: &str,
        row: &str,
        switched: bool,
    ) -> Result<Vec<(String, storage::room::Shown)>, StorageError> {
        Ok(self
            .lend(|stream, order| {
                let mut walked = 0;
                let (shown, _) = order.showing((table, row), switched, &mut walked);
                stream.counts.rendered += walked;
                shown
            })?
            .0)
    }

    /// docs/spec/sync/peers.yaml, Frame; docs/spec/sync/pages.yaml, Applied
    pub fn released(&mut self, table: &str, row: &str) -> Result<Moved, StorageError> {
        Ok(self.lend(|_, order| order.released(table, row))?.1)
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn unshown(&mut self, table: &str, row: &str) -> Result<Moved, StorageError> {
        Ok(self.lend(|_, order| order.unshowing(table, row))?.1)
    }

    #[must_use]
    pub fn names(&self) -> usize {
        self.room(Room::resident).unwrap_or_default()
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub fn carried(&self, principal: Principal) -> Result<Option<Carried>, StorageError> {
        self.store.rooms().event(|event| {
            event.order((self.order, &self.name), |order| {
                let room = &*order.room;
                let (header, signature) = room.principal(&principal.writer, principal.counter)?;
                let (.., writes) = room.held(header.author, header.turn)?;
                let arrivals = writes
                    .unwrap_or_default()
                    .iter()
                    .zip(0..)
                    .filter(|(_, op)| {
                        matches!(
                            room.motion(header.author, header.turn, *op),
                            Motion::Arrive(_)
                        )
                    })
                    .filter_map(|(write, _)| order.facts.spell(&write.cell.unit))
                    .map(|(table, row, _)| (table, row))
                    .collect();
                Some((wired::header_bytes(header), *signature, arrivals))
            })
        })
    }

    pub fn render(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<storage::room::Rendered>, StorageError> {
        self.peek(|_, order| {
            let cell = order.found((table, row, field))?;
            Some(order.room.render(&cell))
        })
    }

    pub fn cell(
        &self,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<CellKey>, StorageError> {
        self.peek(|_, order| order.found((table, row, field)))
    }

    /// docs/spec/sync/peers.yaml, Departed
    pub fn presence(&mut self, table: &str, row: &str) -> Result<Presence, StorageError> {
        Ok(self.lend(|_, order| order.stands(table, row).0)?.0)
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn holds(&mut self, table: &str, row: &str) -> Result<bool, StorageError> {
        Ok(self
            .lend(|stream, order| order.holding(&stream.tables, table, row))?
            .0)
    }
}

impl Draft<'_> {
    /// docs/spec/storage/durability.md, Marker
    pub(super) fn keep(&mut self, frame: &Frame) {
        self.kept.insert((frame.header.author, frame.header.turn));
    }

    /// docs/spec/sync/peers.yaml, Released
    fn rejection(&self, order: &Order<'_, '_>, key: (Author, u32)) -> Option<Verdict> {
        self.told
            .contains_key(&key)
            .then(|| order.facts.verdict(key.0, key.1))
            .flatten()
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn prune(&mut self, order: &mut Order<'_, '_>) {
        for (author, turn, left) in order.room.prune(&mut |_, _| {}) {
            self.kept.insert((author, turn));
            if left == Pruned::Gone {
                self.retire(order, (author, turn));
            }
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Superseded
    pub fn claims(&mut self, named: &[Named], push: &str) -> Result<Vec<Claim>, StorageError> {
        Ok(self
            .lend(|stream, order| stream.claiming(order, named, push))?
            .0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Superseded
    pub fn claiming(
        &mut self,
        order: &mut Order<'_, '_>,
        named: &[Named],
        push: &str,
    ) -> Vec<Claim> {
        order
            .claiming(named, push)
            .into_iter()
            .map(|claimed| Claim {
                principal: Principal {
                    writer: claimed.writer,
                    commit: claimed.commit,
                    counter: claimed.counter,
                },
                header: claimed.header,
                signature: claimed.signature,
                cells: claimed.cells,
            })
            .collect()
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Superseded
    pub fn settled(&mut self, push: &str, rejected: bool) -> Result<Moved, StorageError> {
        Ok(self
            .order(None, |room, _| room.claims_mut().settle(push, rejected))?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn reclaim(
        &mut self,
        push: &str,
        claims: &[(&[u8], &[Place])],
    ) -> Result<Moved, StorageError> {
        Ok(self
            .lend(|_, order| {
                for (header, cells) in claims {
                    order.reclaim(push, header, cells);
                }
            })?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Superseded
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.room(|room| room.claims().len()).unwrap_or(0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Forked, Released; docs/spec/storage/durability.md, Marker
    pub(super) fn kept_in(&mut self, order: &mut Order<'_, '_>) -> Keep {
        self.prune(order);
        let kept = std::mem::take(&mut self.kept);
        let frames = kept
            .iter()
            .map(|key| order.kept(*key, self.rejection(order, *key)))
            .collect();
        Keep {
            frames,
            facts: Vec::new(),
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn moves(&self) -> usize {
        self.room(Room::moves).unwrap_or(0)
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn restore(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(u64, Moved), StorageError> {
        self.stepped(covers, |event, reading| reading.seated(event))
    }
}

impl Draft<'_> {
    /// docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Room
    pub(super) fn seated(&mut self, event: &Event<'_, '_>) -> Result<(u64, Moved), StorageError> {
        let stored = event.stored(&self.name)?;
        let queued = event.pushes(&self.name)?;
        self.kept.clear();
        self.told.clear();
        let (handle, name) = (self.order, Arc::clone(&self.name));
        let seated = event.seated(handle);
        let work = |order: &mut Order<'_, '_>| {
            order.room.claims_mut().clear();
            let mut deletions = Vec::new();
            let restored =
                order.restore(&stored, &mut |entry| self.restored(entry, &mut deletions));
            let (proofs, verdicts) = match restored {
                Ok(restored) => restored,
                Err(error) => {
                    order.facts.fail(error);
                    return Moved::default();
                }
            };
            for deletion in deletions {
                let statement =
                    Deletion::statement(&self.name, &deletion.root, deletion.at, deletion.remover);
                if let Deleted::Held | Deleted::Refused = self.held(order.room, &deletion)
                    && !order.room.deletes().any(|(held, ..)| *held == statement)
                {
                    Self::delete_kept(order, statement);
                }
            }
            for author in proofs {
                order.facts.keep(&Keep {
                    frames: Vec::new(),
                    facts: vec![order.proof_kept(author)],
                });
            }
            for key in &verdicts {
                self.told.insert(*key, BTreeSet::new());
            }
            // docs/spec/sync/peers.yaml, Released
            for key in verdicts {
                self.retire(order, key);
            }
            order.reclaimed(&queued);
            self.prune(order);
            let shown = self.show_in(event, order, false, &BTreeSet::new());
            let keep = self.kept_in(order);
            order.facts.keep(&keep);
            shown
        };
        let moved = if seated {
            event.order((handle, &name), work)?
        } else {
            event.reseat((handle, &name), work)?
        };
        Ok((u64::try_from(stored.records()).unwrap_or(u64::MAX), moved))
    }

    /// docs/spec/sync/peers.yaml, Room
    fn restored(&self, entry: &[u8], deletions: &mut Vec<Deletion>) -> Result<(), StorageError> {
        let Ok(Wired::Message(Message::Delete { deletion })) = Wired::decode(entry, &self.name)
        else {
            return Err(wired::undecoded());
        };
        deletions.push(deletion);
        Ok(())
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Released
    pub fn met(&mut self) -> Result<BTreeSet<(String, String)>, StorageError> {
        Ok(self.lend(|_, order| order.met())?.0)
    }
}

impl Drop for Stream {
    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    fn drop(&mut self) {
        self.store.rooms().close(self.order);
    }
}
