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
//! each end numbers its cells its own way. A frame is checked at the wire before anything takes
//! it: its digest is `sync/room-frame` over the room's id, the audience row's, and the header's
//! bytes, its signature the device key's the room's logs give its author, and its body's digest
//! `sync/room-body` over the room's id and its named writes (docs/spec/sync/peers.yaml, Room,
//! Signed); a frame that fails either is forged and refuses its link.

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::Header;
pub use sequence::room::{Author, Era, Marks, Reference};
use storage::Writes;
use storage::push::{Image, Push};
pub use storage::room::Proof;
use storage::room::{Effect, Frame, Hold, Pruned, Room, Sign, Taken, Write};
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
mod persist;
mod shown;
mod traffic;
mod types;
mod wired;

pub use self::cells::{Cells, Framer, Ours, Record, Rendered, frames};
pub use self::types::{
    Claim, Deletion, Device, Epoch, Member, Message, Motion, Named, Place, Principal, statement,
};
pub use self::wired::{KEYS, Told, Unit, body, digest, units};

/// docs/spec/sync/peers.yaml, Checked: the tables whose rows a room's frames may write, each with
/// the collaborative fields this device's schema declares on it: the audience's table and every
/// table a field of which names that audience.
pub type Tables = BTreeMap<String, BTreeSet<String>>;
/// docs/spec/storage/durability.md, Marker: what the store keeps of a room, by place: the entries
/// written and the places dropped since the store last took them, the next place, and where each
/// frame's entries, each verdict, each unit's last landing and each delete held stand, so a decided
/// frame's entries are rewritten or dropped in place and a unit keeps one landing.
#[derive(Default)]
struct Kept {
    next: u64,
    written: Vec<(u64, Vec<u8>)>,
    dropped: Vec<u64>,
    frames: BTreeMap<(Author, u32), Vec<u64>>,
    verdicts: BTreeMap<(Author, u32), u64>,
    landings: BTreeMap<(String, String, String), u64>,
    deletes: BTreeMap<[u8; 32], u64>,
    /// docs/spec/sync/peers.yaml, Forked: where the proof of least cut of each author stands.
    proofs: BTreeMap<Author, u64>,
}

impl Kept {
    fn push(&mut self, entry: Vec<u8>) -> u64 {
        let at = self.next;
        self.next = self.next.saturating_add(1);
        self.written.push((at, entry));
        at
    }

    fn frame(&mut self, key: (Author, u32), entry: Vec<u8>) {
        let at = self.push(entry);
        self.frames.entry(key).or_default().push(at);
    }

    fn verdict(&mut self, key: (Author, u32), entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.verdicts.insert(key, at) {
            self.dropped.push(before);
        }
    }

    fn landing(&mut self, unit: (String, String, String), entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.landings.insert(unit, at) {
            self.dropped.push(before);
        }
    }

    fn delete(&mut self, digest: [u8; 32], entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.deletes.insert(digest, at) {
            self.dropped.push(before);
        }
    }

    fn proof(&mut self, author: Author, entry: Vec<u8>) {
        let at = self.push(entry);
        if let Some(before) = self.proofs.insert(author, at) {
            self.dropped.push(before);
        }
    }

    fn undelete(&mut self, digest: &[u8; 32]) {
        if let Some(at) = self.deletes.remove(digest) {
            self.dropped.push(at);
        }
    }

    /// `key`'s frame kept as its signed header alone, `entry`, at the place it was first kept.
    fn headed(&mut self, key: (Author, u32), entry: Vec<u8>) {
        let places = self.frames.remove(&key).unwrap_or_default();
        let at = match places.split_first() {
            Some((at, rest)) => {
                self.dropped.extend_from_slice(rest);
                self.written.push((*at, entry));
                *at
            }
            None => self.push(entry),
        };
        self.frames.insert(key, vec![at]);
    }

    /// `key`'s frame kept no more; its verdict, where it has one, stays until it retires.
    fn gone(&mut self, key: (Author, u32)) {
        self.dropped
            .extend(self.frames.remove(&key).unwrap_or_default());
    }

    /// `key`'s verdict kept no more.
    fn unverdict(&mut self, key: (Author, u32)) {
        self.dropped.extend(self.verdicts.remove(&key));
    }

    /// An entry `at` the store kept, read again: where it stands.
    fn read(&mut self, at: u64) {
        self.next = self.next.max(at.saturating_add(1));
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
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// A placed write by its author, turn and op index.
type Op = (Author, u32, u32);

/// What a placed write carries that a collaborative cell's render offers: another device's held
/// record, another account's field-log row.
#[derive(Clone, Copy, Debug, Default)]
struct Carries {
    held: bool,
    row: bool,
}

/// The placed writes a collaborative cell's last render took in, every author's, with what each
/// carries, and how many carry a held record and a field-log row.
#[derive(Default)]
struct Logged {
    writes: BTreeMap<Op, Carries>,
    held: usize,
    rows: usize,
}

/// What the stream counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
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

struct Far {
    author: Author,
    /// docs/spec/sync/peers.yaml, Room: the successions of the first root the far end's `hello`
    /// showed it holds a log of; a frame anchored on a root before it is never streamed to it.
    first: u32,
    takes: BTreeSet<Author>,
    /// The turn past the greatest the far end's `hello` showed it holds of each author.
    vector: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Forked: the cut of each proof sent on this link.
    proved: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Room: the successions and newest audience log length the far
    /// end's `hello` or tips showed it holds, none before its `hello`; and the frames held back
    /// from it, anchored past that log, by successions, anchor, author and turn.
    log: Option<(u32, u32)>,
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

/// docs/spec/sync/peers.yaml, Departed: one row's moves this room's frames hold.
#[derive(Default)]
struct Moves {
    /// Each arrival by its frame: the epoch it opened, the departure it names, and the plain fold
    /// unit its marks decide it at.
    arrivals: BTreeMap<(Author, u32), (Epoch, [u8; 32], u32)>,
    /// Each departure by its frame: the epoch it left and its op index there.
    departures: BTreeMap<(Author, u32), (Option<Epoch>, u32)>,
    /// Each arrival digest withdrawn, by the authors that withdrew it.
    withdrawn: BTreeMap<[u8; 32], BTreeSet<Author>>,
}

/// docs/spec/sync/peers.yaml, Departed: each row's moves, the motion each frame's write of a
/// row's own cell made, the rows whose departures moved since [`Stream::lost`] last read them,
/// this end's own departures it found lost, and its own arrivals by the departure each names.
#[derive(Default)]
struct Moved {
    rows: BTreeMap<(String, String), Moves>,
    motions: BTreeMap<(Author, u32, u32), Motion>,
    contested: BTreeSet<(String, String)>,
    lost: BTreeSet<[u8; 32]>,
    own: BTreeMap<[u8; 32], (String, String, Epoch)>,
}

impl Moved {
    /// A frame's named writes numbered in `cells`, each in the epoch it states, an arrival's own
    /// writes of its row in the epoch the arrival opens; its motions noted. `me` is this end's
    /// author, whose arrivals a lost departure withdraws.
    fn admit(
        &mut self,
        cells: &mut Cells,
        me: Author,
        header: &Header,
        named: &[Named],
    ) -> Vec<Write> {
        let key = (header.author, header.turn);
        let opened = Epoch {
            author: header.author,
            turn: header.turn,
            digest: header.digest,
        };
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        let mut writes = Vec::with_capacity(named.len());
        for (op, write) in named.iter().enumerate() {
            let epoch = if arrived.contains(&(write.table.as_str(), write.row.as_str())) {
                Some(opened)
            } else {
                write.epoch
            };
            let (unit, cell) = cells.cell(&write.table, &write.row, &write.field, write.own, epoch);
            writes.push(Write {
                unit,
                cell,
                effect: write.effect,
            });
            if write.motion == Motion::Stay {
                continue;
            }
            self.motions.insert((key.0, key.1, cell), write.motion);
            let row = (write.table.clone(), write.row.clone());
            let held = self.rows.entry(row.clone()).or_default();
            match write.motion {
                Motion::Arrive(departure) => {
                    held.arrivals.insert(key, (opened, departure, unit));
                    if header.author == me {
                        self.own.insert(departure, (row.0, row.1, opened));
                    }
                }
                Motion::Depart => {
                    held.departures
                        .insert(key, (write.epoch, u32::try_from(op).unwrap_or(u32::MAX)));
                    self.contested.insert(row);
                }
                Motion::Withdraw(arrival) => {
                    held.withdrawn
                        .entry(arrival)
                        .or_default()
                        .insert(header.author);
                }
                Motion::Stay => {}
            }
        }
        writes
    }
}

/// docs/spec/sync/peers.yaml, Room: one room's stream.
pub struct Stream {
    room: Room,
    /// The room's id, its audience row's, which a successor root keeps.
    name: String,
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
    cells: Cells,
    /// docs/spec/storage/durability.md, Marker: what the store keeps of the room.
    kept: Kept,
    /// docs/spec/sync/peers.yaml, Released: this device's own records framed here whose answer has
    /// not come, by `(writer, counter)`: a verdict may yet go round for them, so their frames stay
    /// while it is owed.
    owed: BTreeSet<([u8; 17], u64)>,
    accounts: BTreeMap<u32, Vec<Key>>,
    roots: BTreeMap<Key, u32>,
    /// The account the witness's step in flight dialed.
    stepping: Option<u32>,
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
    pub counts: Counts,
    moved: Moved,
    /// docs/spec/sync/peers.yaml, Released: the value each held frame's write sets, by its author,
    /// turn and op index, which a render shows and a relay sends on.
    values: BTreeMap<(Author, u32), Vec<Option<Value>>>,
    /// The writes each collaborative cell's last render took in, so one a verdict takes back
    /// since is asked of the deployment's log (fields/log.yaml, Spent).
    logged: BTreeMap<u32, Logged>,
    /// How many of `logged`'s writes each record has: a frame pruned while a cell's last render
    /// offered it keeps its values, `spent`, until the render that takes it back has read them, so
    /// its taken or dropped rows still reach the store.
    offered: BTreeMap<(Author, u32), u32>,
    spent: BTreeSet<(Author, u32)>,
    /// docs/spec/sync/peers.yaml, Released: each `rejected` this end holds, its author's
    /// signature, of a frame it holds or one pruned since, until every seated device may hold it.
    rejections: BTreeMap<(Author, u32), [u8; 64]>,
    /// docs/spec/sync/peers.yaml, Released: the seated devices each verdict went to, or came from,
    /// on a link whose far end holds its frame.
    told: BTreeMap<(Author, u32), BTreeSet<Author>>,
    /// docs/spec/sync/peers.yaml, Superseded: each cell of a foreign record an own record claimed,
    /// by the push of the first own record that overwrote it, which alone claims it.
    claimants: BTreeMap<(Author, u32, Place), String>,
    /// The claims each own push not yet settled made, so a refused push's claims are free again.
    claimed: BTreeMap<String, Vec<(Author, u32, Place)>>,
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
    /// The stream of the room `name`, its audience row's id, whose ring the keyring root `ring`
    /// places, at the device `key`, whose author the verified logs make `me`, among `members`;
    /// `secret` keys the witness's order; `tables` what the device's schema lets its frames write.
    #[must_use]
    pub fn new(
        name: &str,
        ring: Key,
        key: Key,
        me: Author,
        secret: &Key,
        members: &[Member],
        tables: Tables,
    ) -> Self {
        let mut stream = Self {
            room: Room::new(me),
            name: name.to_owned(),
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
            cells: Cells::default(),
            kept: Kept::default(),
            owed: BTreeSet::new(),
            accounts: BTreeMap::new(),
            roots: BTreeMap::new(),
            stepping: None,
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
            counts: Counts::default(),
            moved: Moved::default(),
            values: BTreeMap::new(),
            logged: BTreeMap::new(),
            offered: BTreeMap::new(),
            spent: BTreeSet::new(),
            rejections: BTreeMap::new(),
            told: BTreeMap::new(),
            claimants: BTreeMap::new(),
            claimed: BTreeMap::new(),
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
            self.room.restore(me);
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
        self.accounts.clear();
        self.roots.clear();
        for member in members {
            for device in &member.devices {
                self.members.insert(device.key, device.author);
                self.keys.insert(device.author, device.key);
                self.roots.insert(member.root, device.author.account);
                self.places.insert(member.root, device.author.account);
                self.accounts
                    .entry(device.author.account)
                    .or_default()
                    .push(device.key);
            }
        }
        self.overlay.seat(&seats);
        self.witness = Witness::new(&self.secret, &roots);
        self.stepping = None;
        let seated: BTreeSet<Author> = self.members.values().copied().collect();
        let verdicts: Vec<(Author, u32)> = self.rejections.keys().copied().collect();
        for key in verdicts {
            self.retire(key);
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

    pub fn effects(&mut self) -> std::vec::Drain<'_, Out> {
        self.out.drain(..)
    }

    #[must_use]
    pub const fn room(&self) -> &Room {
        &self.room
    }

    pub const fn order(&mut self) -> &mut Room {
        &mut self.room
    }

    /// docs/spec/sync/peers.yaml, Forked: whether a proof this end holds convicts it, so it writes
    /// no room frame.
    #[must_use]
    pub fn silenced(&self) -> bool {
        self.room.convicts(self.me)
    }
}
