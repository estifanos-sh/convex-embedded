//! One room's stream at this end (docs/spec/sync/peers.yaml, Room, Projected, Fingers, Observed):
//! the room order (`storage::room`) its frames place in, the links to the room's members, which a
//! member's key alone opens, and what crosses each of them. A frame this end wrote or took crosses
//! a link only to a member account no membership delete this end holds removed (Room), the delete
//! streamed before the first frame carrying it, and crosses whole, for the room is the boundary of
//! what crosses between its members (Projected). Each link takes an author's frames from the one link it
//! chose as the author's upstream and hears the author's heads from every other, so a withholder
//! is passed on evidence (Fingers), and the witness steps through the room's accounts on this end's
//! own session events. The machine keeps no timer: every move is an input's (Principle 3).
//!
//! On the wire (`Stream::encode`, `Stream::bytes`) a message is its length, then its body; a
//! frame's header travels as the bytes its author signed, its writes by their cells' names, so
//! each end numbers its cells its own way, by the `Names` ordinals its store mints. The room
//! order is the store's: every input that takes, lands or renders runs as one event in a store
//! transaction, the order lent to it ([`storage::room::Order`]). A frame is checked at the wire before anything takes
//! it: its digest is `sync/room-frame` over the room's id, the audience row's, and the header's
//! bytes, its signature the device key's the room's logs give its author, and its body's digest
//! `sync/room-body` over the room's id and its named writes (docs/spec/sync/peers.yaml, Room,
//! Signed); a frame that fails either is forged and refuses its link.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use self::members::Members;
use self::wired::Wired;
use sequence::room::Header;
pub use sequence::room::{Author, Era, Marks, Reference, Scope};
use storage::push::{Image, Push};
pub use storage::room::Room;
pub use storage::room::{CellKey, Epoch, Presence, Proof, UnitKey};
use storage::room::{Effect, Event, Frame, Keep, Order, Pruned, Sign, Taken, Write};
use storage::{EmbeddedStore, StorageError};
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
mod traffic;
mod types;
mod wired;

pub use self::traffic::{Framer, Ours, frames};
pub use self::types::{
    Claim, Deletion, Device, Member, Message, Motion, Named, Place, Principal, statement,
};
pub use self::wired::{KEYS, Told, Unit, body, digest, landed, units};
pub use storage::room::Record;
#[cfg(feature = "counters")]
pub use storage::room::{JUDGED, STOOD};

pub use storage::room::{Tables, projected};

/// docs/spec/sync/peers.yaml, Released
pub type Rendered = (String, String, Vec<(String, storage::room::Shown)>);

/// docs/spec/sync/peers.yaml, Projected
pub type Rule = std::rc::Rc<dyn Fn(&str, &str, Option<&Value>) -> bool>;

/// docs/spec/sync/peers.yaml, Room: what holding a membership delete did.
enum Deleted {
    /// It failed a check: never held.
    Refused,
    /// Its account's delete was held already.
    Held,
    /// Held now, under its statement's digest.
    New([u8; 32]),
}

/// What the stream asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Send {
        link: u32,
        message: Box<Message>,
    },
    /// docs/spec/storage/durability.md, Marker: the store syncs its room frames before the bytes
    /// queued after this leave.
    Fence,
    /// Dial this member device: a finger, or the witness's step.
    Dial {
        key: Key,
    },
    /// The link's key is no member's: closed `identity`.
    Refuse {
        link: u32,
    },
    /// docs/spec/sync/peers.yaml, Signed, Bounded: the link sent a frame or proof no key of the
    /// room signs, bytes that do not decode, or a message past the bound: closed.
    Fault {
        link: u32,
    },
}

/// docs/spec/sync/peers.yaml, Carried: a carried record's frame as its push sends it: the signed
/// header's bytes, its signature, and the rows it arrives by table and id.
pub type Carried = (Vec<u8>, [u8; 64], Vec<(String, String)>);

/// What the stream counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// docs/spec/sync/peers.yaml, Ranked: the landings its events read from the store.
    pub landings: u64,
    pub bodies: u64,
    pub headers: u64,
    /// Frames this end would have sent to an account a delete or `Remove` it holds removed.
    pub withheld: u64,
    /// docs/spec/sync/peers.yaml, Room: frames held back from a link whose far end's log their
    /// anchor is past.
    pub ahead: u64,
    pub heads: u64,
    pub taken: u64,
    /// Frames the room refused or convicted.
    pub refused: u64,
    /// Frames and proofs whose signature or body did not verify.
    pub forged: u64,
    /// Proofs that convicted an author.
    pub proofs: u64,
    /// Bytes the wire carried in and out, and those moved inside a link's unread bytes.
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub copied: u64,
    /// docs/spec/sync/peers.yaml, Keyrings: the tips messages and key records sent, and the
    /// records' bytes.
    pub tips: u64,
    pub keys: u64,
    pub key_bytes: u64,
    /// docs/spec/sync/peers.yaml, Released: `rejected` verdicts taken, those dropped for a frame
    /// this end does not hold, and those sent answering a link's `Undecided`.
    pub verdicts: u64,
    pub dropped: u64,
    pub answered: u64,
    /// The placed writes collaborative cells' renders took in or let go.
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
    Awaited,
    Held { log: (u32, u32), first: u32 },
}

struct Far {
    author: Author,
    greeted: Greeted,
    takes: BTreeSet<Author>,
    /// The turn past the greatest the far end's `hello` showed it holds of each author.
    vector: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Forked: the cut of each proof sent on this link.
    proved: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Room
    ahead: BTreeSet<(u32, u32, Author, u32)>,
    inbound: Inbound,
    /// docs/spec/sync/peers.yaml, Carried: the far end takes its account's records to push.
    lane: bool,
}

/// docs/spec/sync/peers.yaml, Room: one room's stream.
pub struct Stream {
    /// The store whose residents hold the room's order, seated or dropped (`storage::room::Seat`),
    /// and the handle it is held under.
    store: Arc<EmbeddedStore>,
    order: u64,
    /// docs/spec/storage/durability.md, Savepoint: the first failure of an event since the turn
    /// last reported one ([`Self::fault`]); the event dropped the order, which the room's next event
    /// seats again from its records before it runs.
    unreported: Option<StorageError>,
    /// The room's id, its scope's ([`named`]), which a successor root keeps.
    name: Arc<str>,
    /// The root of the audience keyring the room is seated from: the one keyring its links tell
    /// tips and carry records of (docs/spec/sync/peers.yaml, Room, Keyrings).
    ring: Key,
    /// This end's tip of that keyring, as its host last told it; the tips each link told that its
    /// host has not answered, and the key records links brought that it has not taken.
    tips: Vec<Tip>,
    asked: Vec<Told>,
    brought: Vec<(u32, Records)>,
    key: Key,
    secret: Key,
    /// docs/spec/sync/peers.yaml, Checked: what the device's schema lets this room's frames write.
    tables: Tables,
    /// docs/spec/sync/peers.yaml, Projected
    rule: Rule,
    /// docs/spec/sync/peers.yaml, Released
    again: BTreeSet<(String, String)>,
    shown: (Vec<(String, String)>, storage::Rendered),
    /// docs/spec/storage/durability.md, Savepoint
    uncommitted: Renders,
    members: Members,
    /// docs/spec/storage/durability.md, Marker
    kept: BTreeSet<(Author, u32)>,
    overlay: Overlay,
    witness: Witness,
    links: BTreeMap<u32, Far>,
    routes: Routes,
    heads: Heads,
    /// docs/spec/sync/peers.yaml, Room
    withheld: BTreeSet<u32>,
    out: Vec<Out>,
    /// docs/spec/sync/peers.yaml, Forked: how many of `out`'s messages events of committed
    /// transactions queued; a frame past them is one the transaction under way queued.
    queued: usize,
    pub counts: Counts,
    /// docs/spec/sync/peers.yaml, Released
    told: BTreeMap<(Author, u32), BTreeSet<Author>>,
    /// docs/spec/sync/peers.yaml, Carried: this end takes records to push, its lane up; and the
    /// records links handed it since its host last took them.
    lane: bool,
    carrying: Vec<(wire::Replica, Push)>,
    /// The own records handed by custody, each by its counter, to the link that took it.
    handed: BTreeMap<u64, u32>,
    unhanded: bool,
}

#[cfg(feature = "counters")]
#[cold]
#[optimize(size)]
#[inline(never)]
fn injected() -> StorageError {
    StorageError::Invariant("a room's event failed as the bench asked".to_owned())
}

/// docs/spec/storage/durability.md, Savepoint
#[derive(Default)]
struct Renders {
    rows: Vec<(String, String)>,
    rendered: storage::Rendered,
    again: BTreeSet<(String, String)>,
}

fn packed(author: Author) -> u64 {
    (u64::from(author.account) << 32) | u64::from(author.device)
}

fn unpacked(author: u64) -> Author {
    Author {
        account: u32::try_from(author >> 32).unwrap_or(u32::MAX),
        device: u32::try_from(author & u64::from(u32::MAX)).unwrap_or(u32::MAX),
    }
}

/// docs/spec/sync/peers.yaml, Scope: the longest scope id a stream's first bytes name, an account
/// root's in hex.
pub const NAMED: usize = 64;

/// docs/spec/sync/peers.yaml, Scope: the id the room of `scope` is named by on its streams, in its
/// frames' digests and in the store: its audience row's id, or its account root's in hex.
#[must_use]
pub fn named(scope: &Scope) -> String {
    match scope {
        Scope::Account { root } => value::Hex::encode(root),
        Scope::Audience { audience } => audience.clone(),
    }
}

impl Stream {
    /// The stream of the room of `scope`, whose order `store` holds, whose ring the keyring root
    /// `ring` places, at the device `key`, whose author the verified logs make `me`, among
    /// `members`; `secret` keys the witness's order; `tables` what the device's schema lets its
    /// frames write.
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
        let mut stream = Self {
            store,
            order,
            unreported: None,
            name: Arc::from(name),
            ring,
            tips: Vec::new(),
            asked: Vec::new(),
            brought: Vec::new(),
            key,
            secret: *secret,
            tables,
            rule,
            again: BTreeSet::new(),
            shown: (Vec::new(), storage::Rendered::default()),
            uncommitted: Renders::default(),
            members: Members::default(),
            kept: BTreeSet::new(),
            overlay: Overlay::new(ring, &[]),
            witness: Witness::new(secret, &[]),
            links: BTreeMap::new(),
            routes: Routes::default(),
            heads: Heads::default(),
            withheld: BTreeSet::new(),
            out: Vec::new(),
            queued: 0,
            counts: Counts::default(),
            told: BTreeMap::new(),
            lane: false,
            carrying: Vec::new(),
            handed: BTreeMap::new(),
            unhanded: false,
        };
        stream.seat(me, members);
        stream
    }

    /// The verified logs name `members` now, and this device `me` among them: the ring, the
    /// fingers and the witness's order follow them, a link to a device they no longer name refused,
    /// and the room order kept. A device the logs seat as a new author, as a re-add makes it, writes
    /// from turn 0 under it, its first frame naming its last as `prev` (docs/spec/sync/peers.yaml,
    /// Ranked).
    pub fn seat(&mut self, me: Author, members: &[Member]) {
        if self.me() != Some(me) {
            self.order(|room, _| room.restore(me));
        }
        let seats: Vec<Seat> = members
            .iter()
            .map(|member| Seat {
                root: member.root,
                admitted: member.admitted,
                devices: member.devices.iter().map(|device| device.key).collect(),
            })
            .collect();
        let roots: Vec<Key> = members.iter().map(|member| member.root).collect();
        self.members.seat(members);
        self.overlay.seat(&seats);
        self.witness = Witness::new(&self.secret, &roots);
        let seated: BTreeSet<Author> = self.members.authors().copied().collect();
        if !self.told.is_empty() {
            self.lend(|stream, order| {
                let verdicts: Vec<(Author, u32)> = stream.told.keys().copied().collect();
                for key in verdicts {
                    stream.retire(order, key);
                }
            });
        }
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
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn effects(&mut self) -> std::vec::Drain<'_, Out> {
        if !self.store.rooms().seated(self.order) {
            self.unqueue();
        }
        self.queued = 0;
        self.out.drain(..)
    }

    /// docs/spec/sync/peers.yaml, Forked
    fn unqueue(&mut self) {
        let refused = self.out.split_off(self.queued.min(self.out.len()));
        self.out.extend(refused.into_iter().filter(|out| {
            !matches!(out, Out::Send { message, .. } if matches!(**message, Message::Frame { .. }))
        }));
    }

    /// `read` on the room's order as it stands between events, what the reports and the rows ask
    /// of it; none while a failed event left it dropped and no event seated it again.
    pub fn room<T>(&self, read: impl FnOnce(&Room) -> T) -> Option<T> {
        self.store.rooms().view(self.order, read)
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/storage/durability.md, Savepoint: `work` as one
    /// event of the room in a store transaction of its own, which commits what it wrote
    /// ([`Self::lend_in`]); none where it failed, its failure held for the turn to report.
    fn lend<T>(&mut self, work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T) -> Option<T> {
        let store = Arc::clone(&self.store);
        let done = store.rooms().event(|event| self.lend_in(event, work));
        match done {
            Ok(done) => Some(done),
            Err(error) => {
                self.unreported.get_or_insert(error);
                None
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Forked, Released; docs/spec/storage/durability.md, Marker,
    /// Savepoint
    ///
    /// # Errors
    /// The event's: its savepoint rolled back and dropped the order with what it moved.
    pub fn lend_in<T>(
        &mut self,
        event: &Event<'_, '_>,
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        self.lend_as(event, false, work)
    }

    /// docs/spec/sync/peers.yaml, Released
    fn lend_as<T>(
        &mut self,
        event: &Event<'_, '_>,
        closing: bool,
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        if !event.lends(self.order) {
            let seated = event.seated(self.order);
            self.settle(seated);
            if !seated {
                self.unqueue();
            }
            self.queued = self.out.len();
        }
        if !event.seated(self.order) {
            self.seated(event)?;
        }
        let name = Arc::clone(&self.name);
        let mut read = 0;
        let done = event.order((self.order, &name), |order| {
            let done = work(self, order);
            self.prune(order);
            self.show_in(order, closing);
            let keep = self.kept_in(order);
            order.facts.keep(&keep);
            read = order.facts.reads();
            done
        });
        self.counts.landings = self.counts.landings.saturating_add(read);
        if done.is_err() {
            self.kept.clear();
            self.settle(false);
        }
        done
    }

    /// docs/spec/storage/durability.md, Savepoint
    fn settle(&mut self, committed: bool) {
        let renders = std::mem::take(&mut self.uncommitted);
        if committed {
            self.shown.0.extend(renders.rows);
            self.shown.1.moved |= renders.rendered.moved;
            self.shown.1.placed.extend(renders.rendered.placed);
            self.shown.1.left.extend(renders.rendered.left);
        } else {
            self.again.extend(renders.again);
        }
    }

    /// The store whose residents hold the room's order.
    #[must_use]
    pub fn store(&self) -> Arc<EmbeddedStore> {
        Arc::clone(&self.store)
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn rule(&self) -> Rule {
        std::rc::Rc::clone(&self.rule)
    }

    /// This device's room author, as the room's order holds it, seated or dropped by a failed
    /// event.
    #[must_use]
    pub fn me(&self) -> Option<Author> {
        self.store.rooms().me(self.order)
    }

    /// docs/spec/storage/durability.md, Savepoint: the first failure of an event since the last
    /// report, answered once; the room's next event seats its order again.
    ///
    /// # Errors
    /// That failure.
    pub fn fault(&mut self) -> Result<(), StorageError> {
        self.unreported.take().map_or(Ok(()), Err)
    }

    /// `read` as one event that only reads the room's order and the store beside it; none where it
    /// failed, or an earlier event dropped the order and no event seated it again yet.
    fn peek<T>(&self, read: impl FnOnce(&Self, &Order<'_, '_>) -> T) -> Option<T> {
        self.store
            .rooms()
            .event(|event| event.order((self.order, &self.name), |order| read(self, order)))
            .ok()
    }

    /// One event that fails, its order dropped as a store's refusal drops it, for the bench.
    #[cfg(feature = "counters")]
    pub fn fail(&mut self) {
        self.lend(|_, order| order.facts.fail(injected()));
    }

    /// `work` on the room's order as one event, with the store's landings it reads; none once an
    /// event failed.
    pub fn order<T>(
        &mut self,
        work: impl FnOnce(&mut Room, &mut dyn storage::room::Snapshots) -> T,
    ) -> Option<T> {
        self.lend(|_, order| work(order.room, &mut &order.facts))
    }

    /// docs/spec/sync/peers.yaml, Forked: whether a proof this end holds convicts it, so it writes
    /// no room frame.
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
    ) -> Vec<Rendered> {
        self.lend(|stream, order| {
            let mut walked = 0;
            let shown = order
                .rows(again)
                .into_iter()
                .map(|(table, row)| {
                    let cells = order.showing((&table, &row), switched(&table, &row), &mut walked);
                    (table, row, cells)
                })
                .collect();
            order.room.rendered();
            stream.counts.rendered += walked;
            shown
        })
        .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Released, Departed
    fn show_in(&mut self, order: &mut Order<'_, '_>, closing: bool) {
        let again = std::mem::take(&mut self.again);
        if again.is_empty() && !order.room.owes() {
            return;
        }
        let rule = std::rc::Rc::clone(&self.rule);
        let (mut walked, mut rows, mut cells, mut offered, mut logged) = (0, 0, 0, 0, 0);
        let renders = order.renders(
            (&self.tables, &again),
            &|_, _, switched| switched || closing,
            &|table, id, value| closing || rule(table, id, value),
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
        self.counts.rendered += walked;
        self.counts.rows += rows;
        self.counts.cells += cells;
        self.counts.offered += u64::try_from(offered).unwrap_or(u64::MAX);
        self.counts.logged += u64::try_from(logged).unwrap_or(u64::MAX);
        if let Some((moved, rendered)) = order.facts.render(&renders) {
            let uncommitted = &mut self.uncommitted;
            uncommitted.rows.extend(moved);
            uncommitted.rendered.moved |= rendered.moved;
            uncommitted.rendered.placed.extend(rendered.placed);
            uncommitted.rendered.left.extend(rendered.left);
        }
        self.uncommitted.again.extend(again);
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/durability.md, Savepoint
    pub fn rendered(&mut self) -> (Vec<(String, String)>, storage::Rendered) {
        let seated = self.room(|_| ()).is_some();
        self.settle(seated);
        std::mem::take(&mut self.shown)
    }

    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn owes(&self) -> bool {
        [&self.shown.0, &self.uncommitted.rows]
            .iter()
            .any(|rows| !rows.is_empty())
            || [&self.shown.1, &self.uncommitted.rendered]
                .iter()
                .any(|rendered| !rendered.placed.is_empty() || !rendered.left.is_empty())
    }

    /// docs/spec/sync/peers.yaml, Released
    ///
    /// # Errors
    /// The event's.
    pub fn again_in(
        &mut self,
        event: &Event<'_, '_>,
        rows: &BTreeSet<(String, String)>,
    ) -> Result<(), StorageError> {
        self.lend_in(event, |stream, _| stream.again.extend(rows.iter().cloned()))
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn again(&mut self, rows: &BTreeSet<(String, String)>) {
        self.lend(|stream, _| stream.again.extend(rows.iter().cloned()));
    }

    /// docs/spec/sync/peers.yaml, Released
    ///
    /// # Errors
    /// The event's.
    pub fn holds_in(
        &mut self,
        event: &Event<'_, '_>,
        table: &str,
        row: &str,
    ) -> Result<bool, StorageError> {
        self.lend_in(event, |stream, order| {
            order.holding(&stream.tables, table, row)
        })
    }

    /// docs/spec/sync/peers.yaml, Room, Released
    ///
    /// # Errors
    /// The event's.
    pub fn unseat_in(&mut self, event: &Event<'_, '_>) -> Result<(), StorageError> {
        self.lend_as(event, true, |stream, order| {
            stream.again.extend(order.met());
        })
    }

    /// docs/spec/sync/peers.yaml, Released, Departed
    pub fn row_shown(
        &mut self,
        table: &str,
        row: &str,
        switched: bool,
    ) -> Vec<(String, storage::room::Shown)> {
        self.lend(|stream, order| {
            let mut walked = 0;
            let shown = order.showing((table, row), switched, &mut walked);
            stream.counts.rendered += walked;
            shown
        })
        .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn unshown(&mut self, table: &str, row: &str) {
        self.lend(|_, order| order.unshowing(table, row));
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
    #[must_use]
    pub fn carried(&self, principal: Principal) -> Option<Carried> {
        self.peek(|_, order| {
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
        .flatten()
    }

    #[must_use]
    pub fn render(&self, table: &str, row: &str, field: &str) -> Option<storage::room::Rendered> {
        self.peek(|stream, order| {
            let cell = order.found(&stream.tables, (table, row, field))?;
            Some(order.room.render(&cell))
        })
        .flatten()
    }

    #[must_use]
    pub fn cell(&self, table: &str, row: &str, field: &str) -> Option<CellKey> {
        self.peek(|stream, order| order.found(&stream.tables, (table, row, field)))
            .flatten()
    }

    /// docs/spec/sync/peers.yaml, Departed
    pub fn presence(&mut self, table: &str, row: &str) -> Presence {
        self.lend(|_, order| order.stands(table, row).0)
            .unwrap_or(Presence::Here(None))
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn holds(&mut self, table: &str, row: &str) -> bool {
        self.lend(|stream, order| order.holding(&stream.tables, table, row))
            .unwrap_or_default()
    }
}

impl Stream {
    /// docs/spec/storage/durability.md, Marker
    pub(super) fn keep(&mut self, frame: &Frame) {
        self.kept.insert((frame.header.author, frame.header.turn));
    }

    /// docs/spec/sync/peers.yaml, Released
    fn rejection(&self, order: &Order<'_, '_>, key: (Author, u32)) -> Option<[u8; 64]> {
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

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn claims(&mut self, named: &[Named], push: &str) -> Vec<Claim> {
        self.lend(|stream, order| stream.claiming(order, named, push))
            .unwrap_or_default()
    }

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
                    counter: claimed.counter,
                },
                header: claimed.header,
                signature: claimed.signature,
                cells: claimed.cells,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn settled(&mut self, push: &str, rejected: bool) {
        self.order(|room, _| room.claims_mut().settle(push, rejected));
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn reclaim(&mut self, push: &str, claims: &[(&[u8], &[Place])]) {
        self.lend(|_, order| {
            for (header, cells) in claims {
                order.reclaim(push, header, cells);
            }
        });
    }

    /// docs/spec/sync/peers.yaml, Superseded
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.room(|room| room.claims().len()).unwrap_or(0)
    }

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

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn moves(&self) -> usize {
        self.room(Room::moves).unwrap_or(0)
    }

    /// docs/spec/storage/durability.md, Savepoint
    ///
    /// # Errors
    /// The store's, or a record that does not decode.
    pub fn restore(&mut self) -> Result<u64, StorageError> {
        let store = Arc::clone(&self.store);
        store.rooms().event(|event| self.seated(event))
    }

    /// docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Room
    pub(super) fn seated(&mut self, event: &Event<'_, '_>) -> Result<u64, StorageError> {
        let stored = event.stored(&self.name)?;
        let queued = event.pushes()?;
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
                    return;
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
            for (key, _) in &verdicts {
                self.told.insert(*key, BTreeSet::new());
            }
            // docs/spec/sync/peers.yaml, Released
            for (key, _) in verdicts {
                self.retire(order, key);
            }
            order.reclaimed(&queued);
            self.prune(order);
            self.show_in(order, false);
            let keep = self.kept_in(order);
            order.facts.keep(&keep);
        };
        if seated {
            event.order((handle, &name), work)?;
        } else {
            event.reseat((handle, &name), work)?;
        }
        Ok(u64::try_from(stored.records()).unwrap_or(u64::MAX))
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

    /// docs/spec/sync/peers.yaml, Released
    pub fn met(&mut self) -> BTreeSet<(String, String)> {
        self.lend(|_, order| order.met()).unwrap_or_default()
    }
}

impl Drop for Stream {
    /// The room's order leaves the store's residents with its stream.
    fn drop(&mut self) {
        self.store.rooms().close(self.order);
    }
}
