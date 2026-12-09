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

use sequence::room::Header;
pub use sequence::room::{Author, Era, Marks, Reference};
use storage::Writes;
use storage::push::{Image, Push};
pub use storage::room::Room;
pub use storage::room::{CellKey, Epoch, Proof, UnitKey};
use storage::room::{Effect, Event, Frame, Order, Pruned, Sign, Taken, Write};
use storage::{EmbeddedStore, StorageError};
use value::{Digest, Domain, Hasher, Reader, Refusal, Value, Writer};

use super::BOUND;
use super::fingers::{Head, Heads, Overlay, Route, Routes, Seat, Witness};
use super::inbound::{Inbound, Next};
use super::tree::Key;
use super::wire::{self, Records, Tip};

mod bytes;
mod cells;
mod claims;
mod deletes;
mod departures;
mod links;
mod messages;
mod moves;
mod persist;
mod shown;
mod traffic;
mod types;
mod wired;

pub use self::cells::{Framer, Ours, Record, Rendered, frames};
#[cfg(feature = "counters")]
pub use self::shown::STOOD;
pub use self::shown::projected;
pub use self::types::{
    Claim, Deletion, Device, Member, Message, Motion, Named, Place, Principal, statement,
};
pub use self::wired::{KEYS, Told, Unit, body, digest, landed, units};

/// docs/spec/sync/peers.yaml, Checked: the tables whose rows a room's frames may write, each with
/// the collaborative fields this device's schema declares on it: the audience's table and every
/// table a field of which names that audience.
pub type Tables = BTreeMap<String, BTreeSet<String>>;
/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Released: the decisions
/// the room took since its last render, each record by its key: the frames decided or let go and
/// the verdicts taken or retired, the membership deletes held or ordered, and the proofs taken;
/// the render's commit writes each as the room holds it then, in place, with the rows those
/// decisions moved, so no crash keeps a decision whose render it cut off. A frame taken or written
/// is kept in its own event's transaction instead, for its reopen places it again.
#[derive(Default)]
struct Kept {
    frames: BTreeSet<(Author, u32)>,
    deletes: BTreeSet<[u8; 32]>,
    proofs: BTreeSet<Author>,
}

impl Kept {
    fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.deletes.is_empty() && self.proofs.is_empty()
    }
}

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

/// A placed write by its author, turn and op index.
type Op = (Author, u32, u32);

/// What a placed write carries that a collaborative cell's render offers: another device's held
/// record, another account's field-log row.
#[derive(Clone, Copy, Debug, Default)]
struct Carries {
    held: bool,
    row: bool,
}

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
}

/// docs/spec/sync/peers.yaml, Departed: where a row stands in this room at this end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// The row renders here in its current epoch, none for a row that never arrived.
    Here(Option<Epoch>),
    /// A departure stands in the row's current epoch: the row is withheld here
    /// (fields/disclosure.yaml, Withheld).
    Departed,
    /// Two live arrivals of the row, neither decided: it renders in neither until a withdrawal or
    /// the deployment's answer.
    HeldOut,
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
    /// The room's id, its audience row's, which a successor root keeps.
    name: Arc<str>,
    /// The root of the audience keyring the room is seated from: the one keyring its links tell
    /// tips and carry records of (docs/spec/sync/peers.yaml, Room, Keyrings).
    ring: Key,
    /// This end's tip of that keyring, as its host last told it; the tips each link told that its
    /// host has not answered, and the key records links brought that it has not taken.
    tips: Vec<Tip>,
    asked: Vec<Told>,
    brought: Vec<(u32, Records)>,
    me: Author,
    key: Key,
    secret: Key,
    /// docs/spec/sync/peers.yaml, Checked: what the device's schema lets this room's frames write.
    tables: Tables,
    members: BTreeMap<Key, Author>,
    /// The device key the room's logs give each author.
    keys: BTreeMap<Author, Key>,
    /// docs/spec/storage/durability.md, Marker: the decisions since the last render, and the
    /// frames the event under way took or wrote.
    kept: Kept,
    taken: BTreeSet<(Author, u32)>,
    roots: BTreeMap<Key, u32>,
    overlay: Overlay,
    witness: Witness,
    links: BTreeMap<u32, Far>,
    routes: Routes,
    heads: Heads,
    /// The membership deletes this end holds that no ordered `Remove` has yet replaced, by digest:
    /// at most one an account, so never more than the log has members.
    deletes: BTreeMap<[u8; 32], (u32, Deletion)>,
    /// Each account root the logs ever seated here, with its account place: an ordered `Remove`
    /// names the root of an account the logs no longer seat.
    places: BTreeMap<Key, u32>,
    /// The accounts a delete this end holds or an ordered `Remove` removed.
    withheld: BTreeSet<u32>,
    /// docs/spec/sync/peers.yaml, Observed: the member devices whose frames show each delete held.
    carriers: BTreeMap<[u8; 32], BTreeSet<Author>>,
    out: Vec<Out>,
    /// docs/spec/sync/peers.yaml, Forked: how many of `out`'s messages events of committed
    /// transactions queued; a frame past them is one the transaction under way queued.
    queued: usize,
    pub counts: Counts,
    moved: moves::Moved,
    /// docs/spec/sync/peers.yaml, Released: each `rejected` this end holds, its author's
    /// signature, of a frame it holds or one pruned since, until every seated device may hold it;
    /// with the seated devices it went to, or came from, on a link whose far end holds its frame.
    rejections: BTreeMap<(Author, u32), ([u8; 64], BTreeSet<Author>)>,
    /// docs/spec/sync/peers.yaml, Superseded: each cell of a foreign record an own record claimed,
    /// by the record's author, its turn and the cell, which the record's undecided write keeps,
    /// with the push of the first own record that overwrote it, which alone claims it, by the
    /// number `claimed` gives that push.
    claimants: BTreeMap<Claimed, u64>,
    /// The claims each own push not yet settled made, by its mutation id, under the push's number,
    /// so a refused push's claims are free again.
    claimed: BTreeMap<String, (u64, Vec<Claimed>)>,
    /// The number the next push to claim takes.
    claiming: u64,
}

/// docs/spec/sync/peers.yaml, Superseded: a foreign record's cell an own record claimed: the
/// record's author and turn, and the cell.
type Claimed = (Author, u32, CellKey);

#[cfg(feature = "counters")]
#[cold]
#[optimize(size)]
#[inline(never)]
fn injected() -> StorageError {
    StorageError::Invariant("a room's event failed as the bench asked".to_owned())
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

impl Stream {
    /// The stream of the room `name`, its audience row's id, whose order `store` holds, whose ring
    /// the keyring root `ring` places, at the device `key`, whose author the verified logs make
    /// `me`, among `members`; `secret` keys the witness's order; `tables` what the device's schema
    /// lets its frames write.
    #[must_use]
    pub fn new(
        (store, name): (Arc<EmbeddedStore>, &str),
        ring: Key,
        key: Key,
        me: Author,
        secret: &Key,
        members: &[Member],
        tables: Tables,
    ) -> Self {
        let order = store.rooms().seat(Room::new(me));
        let mut stream = Self {
            store,
            order,
            unreported: None,
            name: Arc::from(name),
            ring,
            tips: Vec::new(),
            asked: Vec::new(),
            brought: Vec::new(),
            me,
            key,
            secret: *secret,
            tables,
            members: BTreeMap::new(),
            keys: BTreeMap::new(),
            kept: Kept::default(),
            taken: BTreeSet::new(),
            roots: BTreeMap::new(),
            overlay: Overlay::new(ring, &[]),
            witness: Witness::new(secret, &[]),
            links: BTreeMap::new(),
            routes: Routes::default(),
            heads: Heads::default(),
            deletes: BTreeMap::new(),
            places: BTreeMap::new(),
            withheld: BTreeSet::new(),
            carriers: BTreeMap::new(),
            out: Vec::new(),
            queued: 0,
            counts: Counts::default(),
            moved: moves::Moved::default(),
            rejections: BTreeMap::new(),
            claimants: BTreeMap::new(),
            claimed: BTreeMap::new(),
            claiming: 0,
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
        if self.me != me {
            self.me = me;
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
        self.members.clear();
        self.keys.clear();
        self.roots.clear();
        for member in members {
            for device in &member.devices {
                self.members.insert(device.key, device.author);
                self.keys.insert(device.author, device.key);
                self.roots.insert(member.root, device.author.account);
                self.places.insert(member.root, device.author.account);
            }
        }
        self.overlay.seat(&seats);
        self.witness = Witness::new(&self.secret, &roots);
        let seated: BTreeSet<Author> = self.members.values().copied().collect();
        if !self.rejections.is_empty() {
            self.lend(|stream, order| {
                let verdicts: Vec<(Author, u32)> = stream.rejections.keys().copied().collect();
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

    /// docs/spec/sync/peers.yaml, Room, Forked; docs/spec/storage/durability.md, Marker,
    /// Savepoint: `work` as one event of the room on its order lent in `event`'s transaction,
    /// seated again from the room's records first where an earlier event dropped it: the frames it
    /// decided let go of the order, their records kept by the next render's commit, and the
    /// records of the frames it took or wrote kept in place in that transaction.
    ///
    /// # Errors
    /// The event's: its savepoint rolled back and dropped the order with what it moved.
    pub fn lend_in<T>(
        &mut self,
        event: &Event<'_, '_>,
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        if !event.lends(self.order) {
            if !event.seated(self.order) {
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
            self.unclaim(order);
            let keep = self.taken_in(order);
            order.facts.keep(&keep);
            read = order.facts.reads();
            done
        });
        self.counts.landings = self.counts.landings.saturating_add(read);
        if done.is_err() {
            self.taken.clear();
        }
        done
    }

    /// docs/spec/storage/durability.md, Marker: the stream ends before its successor opens from
    /// the store: the decisions since its last render kept, in one event.
    ///
    /// # Errors
    /// The store's, or an earlier event's failure the turn has not reported.
    pub fn close(&mut self) -> Result<(), StorageError> {
        self.lend(|stream, order| {
            let keep = stream.kept_in(order);
            order.facts.keep(&keep);
        });
        self.fault()
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/durability.md, Marker
    ///
    /// # Errors
    /// The store's, or an earlier event's failure the turn has not reported.
    pub fn kept(&mut self) -> Result<(), StorageError> {
        if !self.kept.is_empty() {
            self.lend(|stream, order| {
                let keep = stream.kept_in(order);
                order.facts.keep(&keep);
            });
        }
        self.fault()
    }

    /// The store whose residents hold the room's order.
    #[must_use]
    pub fn store(&self) -> Arc<EmbeddedStore> {
        Arc::clone(&self.store)
    }

    /// This device's room author.
    #[must_use]
    pub const fn me(&self) -> Author {
        self.me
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
        self.lend(|_, order| work(order.room, &mut persist::Read(&order.facts)))
    }

    /// The device keys the room's logs seat under `account`.
    fn devices(&self, account: u32) -> impl Iterator<Item = &Key> + '_ {
        let first = Author { account, device: 0 };
        let last = Author {
            account,
            device: u32::MAX,
        };
        self.keys.range(first..=last).map(|(_, key)| key)
    }

    /// docs/spec/sync/peers.yaml, Forked: whether a proof this end holds convicts it, so it writes
    /// no room frame.
    #[must_use]
    pub fn silenced(&self) -> bool {
        self.room(|room| room.convicts(self.me)).unwrap_or(true)
    }
}

impl Drop for Stream {
    /// The room's order leaves the store's residents with its stream.
    fn drop(&mut self) {
        self.store.rooms().close(self.order);
    }
}
