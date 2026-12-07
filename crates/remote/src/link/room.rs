//! One room's stream at this end (docs/spec/sync/peers.yaml, Room, Projected, Fingers, Observed):
//! the room order (`storage::room`) its frames place in, the links to the room's members, which a
//! member's key alone opens, and what crosses each of them. A frame this end wrote or took crosses
//! a link only to a member account no membership delete this end holds removed (Room), the delete
//! streamed before the first frame carrying it; its body only within the far member's lease, else
//! its signed header alone (Projected). Each link takes an author's frames from the one link it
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
use storage::push::{Image, Push};
use storage::room::{Effect, Frame, Room, Sign, Taken, Write};
use storage::{EmbeddedStore, StorageError};
use value::{Digest, Domain, Hasher, Reader, Refusal, Value, Writer};

use super::BOUND;
use super::fingers::{Head, Heads, Overlay, Route, Routes, Seat, Witness};
use super::lease::Leased;
use super::tree::Key;

/// docs/spec/sync/peers.yaml, Projected: the deployment's last answer to a member, as the lease it
/// signed: whether every write of a frame's body, by its cell's name, is an edit the member's
/// query would show as that answer with the body applied.
pub trait Lease {
    fn covers(&self, account: u32, writes: &[Named]) -> bool;
}

/// One write of a frame's body by its cell's name, as the wire carries it and every end names it
/// alike: its table and row, the field (none for the row itself), whether the field is a
/// collaborative field's own fold unit, and its effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub table: String,
    pub row: String,
    pub field: String,
    pub own: bool,
    pub effect: Effect,
}

impl Named {
    fn encode(&self, out: &mut Writer) {
        out.str(&self.table);
        out.str(&self.row);
        out.str(&self.field);
        out.bool(self.own);
        match self.effect {
            Effect::Reset => out.byte(0),
            Effect::Sum(amount) => {
                out.byte(1);
                out.i64(amount);
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let (table, row, field, own) = (input.str()?, input.str()?, input.str()?, input.bool()?);
        let effect = match input.byte()? {
            0 => Effect::Reset,
            1 => Effect::Sum(input.i64()?),
            _ => return Err(input.refusal_at(input.at(), "a room write's effect")),
        };
        Ok(Self {
            table,
            row,
            field,
            own,
            effect,
        })
    }
}

/// docs/spec/sync/peers.yaml, Ranked, Superseded: the principal record a room frame projects, its
/// writer (the sequence writer its replica derives) and its counter, which its signed header
/// states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Principal {
    pub writer: [u8; 17],
    pub counter: u64,
}

impl Principal {
    /// The record `counter` of the replica `replica`, under the writer it derives.
    #[must_use]
    pub fn replica(replica: &[u8; 16], counter: u64) -> Self {
        Self {
            writer: sequence::Writer::replica(&value::Hex::encode(replica)).0,
            counter,
        }
    }

    const fn of(header: &Header) -> Self {
        Self {
            writer: header.writer,
            counter: header.counter,
        }
    }
}

/// docs/spec/sync/peers.yaml, Superseded: a foreign room record this end placed undecided whose
/// cells a record of this device's overwrote: its principal, its signed header's bytes and
/// signature, and the cells overwritten in plain, each `(table, row, field)`, which the record's
/// push names so the deployment can refuse the foreign record should it arrive later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub principal: Principal,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub cells: Vec<Place>,
}

/// A cell in plain: its table, its row and its field.
pub type Place = (String, String, String);

/// A room member device as the verified logs name it: its key and its room author.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub key: Key,
    pub author: Author,
}

/// A room member account as the verified logs name it: its root, the digest of the audience-log
/// entry that admitted it, and its devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub root: Key,
    pub admitted: Key,
    pub devices: Vec<Device>,
}

/// docs/spec/sync/keys.yaml, Added; docs/spec/sync/peers.yaml, Room: a membership delete in its
/// signed form: the removed account's root, the audience log's length when its remover's own run
/// deleted the row, and the remover's room author, signed by the remover's device key. Its digest
/// is what frames carry while no ordered `Remove` replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    pub root: Key,
    pub at: u32,
    pub remover: Author,
    pub signature: [u8; 64],
}

impl Deletion {
    /// What the remover signs: `sync/room-frame` over the room's id, an empty part no header is,
    /// then the delete, so no delete's digest is a frame's.
    #[must_use]
    pub fn statement(name: &str, account: &Key, at: u32, remover: Author) -> Digest {
        let mut hasher = Hasher::new(Domain::ROOM_FRAME);
        hasher
            .bytes(name.as_bytes())
            .bytes(&[])
            .fixed(account)
            .fixed(&at.to_le_bytes())
            .fixed(&remover.account.to_le_bytes())
            .fixed(&remover.device.to_le_bytes());
        hasher.finish()
    }

    fn encode(&self, out: &mut Writer) {
        out.raw(&self.root);
        out.u32(self.at);
        author_encode(out, self.remover);
        out.raw(&self.signature);
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            root: input.array::<32>()?,
            at: input.u32()?,
            remover: author_decode(input)?,
            signature: input.array::<64>()?,
        })
    }
}

/// What a room stream carries, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The turn past the greatest this end holds of each author.
    Hello { vector: Vec<(Author, u32)> },
    /// A membership delete this end holds, in its signed form.
    Delete { deletion: Deletion },
    /// A frame's signed header and its signature, with its writes where the far end's lease
    /// covers them.
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Write>>,
    },
    /// Turns of authors the far end does not take from this end.
    Heads { heads: Vec<Head> },
    /// The far end took the last `Heads`.
    Acked,
    /// Stream `author`'s frames from `from` on: this link is now the author's upstream.
    Take { author: Author, from: u32 },
    /// docs/spec/sync/peers.yaml, Projected: a lease the deployment signed with an answer to the
    /// sending member, its bytes as the answer carried them, presented at link open.
    Lease { lease: Vec<u8> },
    /// docs/spec/sync/peers.yaml, Forked: two headers one author signed at one turn, each with its
    /// signature.
    Proof { proof: Box<Proof> },
}

/// docs/spec/sync/peers.yaml, Forked: two signed headers of one author at one turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub first: (Header, [u8; 64]),
    pub second: (Header, [u8; 64]),
}

const HELLO: u64 = 0;
const DELETE: u64 = 1;
const FRAME: u64 = 2;
const HEADS: u64 = 3;
const ACKED: u64 = 4;
const TAKE: u64 = 5;
const LEASE: u64 = 6;
const PROOF: u64 = 7;

/// A message as the wire carries it, its frames' writes named.
enum Wired {
    Message(Message),
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Named>>,
    },
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded() -> StorageError {
    StorageError::IncompatibleStore("a kept room frame does not decode".to_owned())
}

fn author_encode(out: &mut Writer, author: Author) {
    out.u32(author.account);
    out.u32(author.device);
}

fn author_decode(input: &mut Reader<'_>) -> Result<Author, Refusal> {
    Ok(Author {
        account: input.u32()?,
        device: input.u32()?,
    })
}

fn header_bytes(header: &Header) -> Vec<u8> {
    let mut out = Writer::new();
    header.encode(&mut out);
    out.finish()
}

/// docs/spec/sync/peers.yaml, Room: what the author's device key signs of a frame, `sync/room-frame`
/// over the room's id and the header's bytes.
#[must_use]
pub fn digest(room: &str, header: &[u8]) -> Digest {
    let mut hasher = Hasher::new(Domain::ROOM_FRAME);
    hasher.bytes(room.as_bytes()).bytes(header);
    hasher.finish()
}

/// docs/spec/sync/peers.yaml, Projected: a frame's body digest, `sync/room-body` over the room's id
/// and its writes by name, which its header carries.
#[must_use]
pub fn body(room: &str, writes: &[Named]) -> Digest {
    let mut hasher = Hasher::new(Domain::ROOM_BODY);
    hasher.bytes(room.as_bytes()).written(&mut |out| {
        out.count(writes.len());
        for write in writes {
            write.encode(out);
        }
    });
    hasher.finish()
}

fn signed_encode(out: &mut Writer, (header, signature): &(Header, [u8; 64])) {
    out.bytes(&header_bytes(header));
    out.raw(signature);
}

fn signed_decode(input: &mut Reader<'_>, room: &str) -> Result<(Header, [u8; 64]), Refusal> {
    let bytes = input.slice()?;
    let header = Header::decode(bytes, digest(room, bytes))?;
    Ok((header, input.array::<64>()?))
}

impl Wired {
    fn encode(&self) -> Vec<u8> {
        let mut body = Writer::new();
        self.body(&mut body);
        let body = body.finish();
        let mut out = Writer::with_capacity(body.len() + 10);
        out.count(body.len());
        out.raw(&body);
        out.finish()
    }

    fn body(&self, out: &mut Writer) {
        let message = match self {
            Self::Frame {
                header,
                signature,
                writes,
            } => {
                out.u64(FRAME);
                signed_encode(out, &(header.clone(), *signature));
                out.option(writes.as_ref(), &mut |out, writes| {
                    out.count(writes.len());
                    for write in writes {
                        write.encode(out);
                    }
                });
                return;
            }
            Self::Message(message) => message,
        };
        match message {
            Message::Hello { vector } => {
                out.u64(HELLO);
                out.count(vector.len());
                for (author, turn) in vector {
                    author_encode(out, *author);
                    out.u32(*turn);
                }
            }
            Message::Delete { deletion } => {
                out.u64(DELETE);
                deletion.encode(out);
            }
            Message::Frame { .. } => {}
            Message::Heads { heads } => {
                out.u64(HEADS);
                out.count(heads.len());
                for head in heads {
                    out.u64(head.author);
                    out.u32(head.turn);
                }
            }
            Message::Acked => out.u64(ACKED),
            Message::Take { author, from } => {
                out.u64(TAKE);
                author_encode(out, *author);
                out.u32(*from);
            }
            Message::Lease { lease } => {
                out.u64(LEASE);
                out.bytes(lease);
            }
            Message::Proof { proof } => {
                out.u64(PROOF);
                signed_encode(out, &proof.first);
                signed_encode(out, &proof.second);
            }
        }
    }

    fn decode(bytes: &[u8], room: &str) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let wired = match input.tag(PROOF + 1)? {
            HELLO => Self::Message(Message::Hello {
                vector: input.list(&mut |input| Ok((author_decode(input)?, input.u32()?)))?,
            }),
            DELETE => Self::Message(Message::Delete {
                deletion: Deletion::decode(&mut input)?,
            }),
            FRAME => {
                let (header, signature) = signed_decode(&mut input, room)?;
                let writes = input.option(&mut |input| input.list(&mut Named::decode))?;
                Self::Frame {
                    header,
                    signature,
                    writes,
                }
            }
            HEADS => Self::Message(Message::Heads {
                heads: input.list(&mut |input| {
                    Ok(Head {
                        author: input.u64()?,
                        turn: input.u32()?,
                    })
                })?,
            }),
            ACKED => Self::Message(Message::Acked),
            TAKE => Self::Message(Message::Take {
                author: author_decode(&mut input)?,
                from: input.u32()?,
            }),
            LEASE => Self::Message(Message::Lease {
                lease: input.bytes()?,
            }),
            _ => Self::Message(Message::Proof {
                proof: Box::new(Proof {
                    first: signed_decode(&mut input, room)?,
                    second: signed_decode(&mut input, room)?,
                }),
            }),
        };
        input.finish()?;
        Ok(wired)
    }
}

/// docs/spec/sync/peers.yaml, Ranked: one fold unit an answer carried, by name: its plain fields
/// (empty) or one collaborative field, its marks, and each cell's name and source.
pub type Unit = (String, Marks, Vec<(String, Option<Reference>)>);

/// The room rows an answer carried (`Answer.rooms` of `packages/embedded/src/server/answer.ts`):
/// each row's table, hosted id and fold units.
///
/// # Errors
/// Bytes that are not that encoding.
pub fn units(bytes: &[u8]) -> Result<Vec<(String, String, Vec<Unit>)>, Refusal> {
    let mut input = Reader::new(bytes);
    let count = input.count()?;
    let mut rows = Vec::new();
    for _ in 0..count {
        let table = input.str()?;
        let row = input.str()?;
        let held = input.count()?;
        let mut units = Vec::new();
        for _ in 0..held {
            let unit = input.str()?;
            let marks = Marks::read(&mut Reader::new(input.slice()?))?;
            let mut sources = Reader::new(input.slice()?);
            let kept = sources.count()?;
            let references = (0..kept)
                .map(|_| Reference::read(&mut sources))
                .collect::<Result<Vec<_>, Refusal>>()?;
            let cells = input.count()?;
            let cells = (0..cells)
                .map(|_| {
                    let name = input.str()?;
                    // An index into the sources, not a count of what follows: the last cell's
                    // may pass the bytes left.
                    let at = usize::try_from(input.u32()?).unwrap_or(usize::MAX);
                    Ok((name, references.get(at).copied()))
                })
                .collect::<Result<Vec<_>, Refusal>>()?;
            units.push((unit, marks, cells));
        }
        rows.push((table, row, units));
    }
    input.finish()?;
    Ok(rows)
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
    /// docs/spec/sync/peers.yaml, Signed, Bounded: the link sent a frame, proof or lease no key of
    /// the room signs, bytes that do not decode, or a message past the bound: closed.
    Fault {
        link: u32,
    },
    /// docs/spec/sync/peers.yaml, Projected: a member's lease its link presented, its signature
    /// verified under the lease key it names, which the host holds against the deployment's.
    Leased {
        account: u32,
        lease: Box<Leased>,
    },
}

/// What the stream counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub bodies: u64,
    pub headers: u64,
    /// Frames this end would have sent to an account a delete or `Remove` it holds removed.
    pub withheld: u64,
    pub heads: u64,
    pub taken: u64,
    /// Frames the room refused or convicted.
    pub refused: u64,
    /// Frames, proofs and leases whose signature or body did not verify.
    pub forged: u64,
    /// Proofs that convicted an author.
    pub proofs: u64,
    /// Bytes the wire carried in and out.
    pub bytes_in: u64,
    pub bytes_out: u64,
}

struct Far {
    author: Author,
    takes: BTreeSet<Author>,
    /// The link's bytes not yet read as whole messages.
    buffer: Vec<u8>,
}

/// docs/spec/sync/peers.yaml, Room: one room's stream.
pub struct Stream {
    room: Room,
    /// The room's id, its audience row's, which a successor root keeps.
    name: String,
    me: Author,
    key: Key,
    secret: Key,
    members: BTreeMap<Key, Author>,
    /// The device key the room's logs give each author.
    keys: BTreeMap<Author, Key>,
    cells: Cells,
    /// This device's leases, presented to each link as it opens.
    leases: Vec<Vec<u8>>,
    /// docs/spec/storage/durability.md, Marker: frames taken or written since the store last kept
    /// them, each its wire form, and the place the next takes in the store.
    unkept: Vec<Vec<u8>>,
    kept: u64,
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
    /// `secret` keys the witness's order.
    #[must_use]
    pub fn new(
        name: &str,
        ring: Key,
        key: Key,
        me: Author,
        secret: &Key,
        members: &[Member],
    ) -> Self {
        let mut stream = Self {
            room: Room::new(me),
            name: name.to_owned(),
            me,
            key,
            secret: *secret,
            members: BTreeMap::new(),
            keys: BTreeMap::new(),
            cells: Cells::default(),
            leases: Vec::new(),
            unkept: Vec::new(),
            kept: 0,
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

    /// docs/spec/sync/peers.yaml, Fingers: the finger links this end holds no link to, dialed.
    pub fn dial(&mut self) {
        let linked: BTreeSet<Author> = self.links.values().map(|far| far.author).collect();
        for key in self.overlay.links(&self.key) {
            if self
                .members
                .get(&key)
                .is_some_and(|author| !linked.contains(author))
            {
                self.out.push(Out::Dial { key });
            }
        }
    }

    /// One of this end's own session events: the witness's next account, dialed where no link
    /// reaches it, its step ended at once where one does.
    pub fn event(&mut self) {
        let Some(root) = self.witness.event() else {
            return;
        };
        let Some(account) = self
            .roots
            .get(&root)
            .copied()
            .filter(|account| *account != self.me.account)
        else {
            self.witness.ended();
            return;
        };
        if self.links.values().any(|far| far.author.account == account) {
            self.witness.ended();
            return;
        }
        match self.accounts.get(&account).and_then(|keys| keys.first()) {
            Some(key) => {
                self.stepping = Some(account);
                self.out.push(Out::Dial { key: *key });
            }
            None => self.witness.ended(),
        }
    }

    /// A link to `key` opened: a member's, which hears this end's vector; any other key's refused.
    pub fn linked(&mut self, link: u32, key: &Key) {
        let Some(author) = self.members.get(key).copied() else {
            self.out.push(Out::Refuse { link });
            return;
        };
        self.links.insert(
            link,
            Far {
                author,
                takes: BTreeSet::new(),
                buffer: Vec::new(),
            },
        );
        self.ended(author.account);
        if self.withheld.contains(&author.account) {
            self.counts.withheld += 1;
            return;
        }
        for lease in &self.leases {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Lease {
                    lease: lease.clone(),
                }),
            });
        }
        let deletions: Vec<Deletion> = self
            .deletes
            .values()
            .map(|(_, deletion)| deletion.clone())
            .collect();
        for deletion in deletions {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete { deletion }),
            });
        }
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Hello {
                vector: self.room.vector(),
            }),
        });
    }

    /// The link ended: a witness step over it ends with it.
    pub fn unlinked(&mut self, link: u32) {
        if let Some(far) = self.links.remove(&link) {
            self.ended(far.author.account);
        }
        self.heads.closed(link);
    }

    fn ended(&mut self, account: u32) {
        if self.stepping == Some(account) {
            self.stepping = None;
            self.witness.ended();
        }
    }

    /// docs/spec/sync/keys.yaml, Added: this end's own run deleted the membership row of the
    /// account `root` at the audience log's length `at`: the delete, signed by `sign` (the device
    /// key's signature of a digest), withholds every frame from that account at once and rides
    /// every frame this end writes until the log orders the `Remove`.
    pub fn deleted(&mut self, root: &Key, at: u32, sign: &mut dyn FnMut(&Digest) -> [u8; 64]) {
        let held = self
            .roots
            .get(root)
            .is_some_and(|account| self.deletes.values().any(|(removed, _)| removed == account));
        if held {
            return;
        }
        let statement = Deletion::statement(&self.name, root, at, self.me);
        let deletion = Deletion {
            root: *root,
            at,
            remover: self.me,
            signature: sign(&statement),
        };
        self.delete(&deletion);
    }

    /// docs/spec/sync/peers.yaml, Room: a membership delete in its signed form, this end's own or
    /// a link's, held where its remover is a device the room's logs seat, its signature that
    /// device key's, and its account one the logs seat that no delete held here removes yet; it
    /// withholds every frame from that account at once and streams on to every link. Answers
    /// whether it was held: a delete that fails a check is never held, so no member makes an end
    /// withhold an account by its word alone.
    pub fn delete(&mut self, deletion: &Deletion) -> bool {
        let statement =
            Deletion::statement(&self.name, &deletion.root, deletion.at, deletion.remover);
        let Some(account) = self.roots.get(&deletion.root).copied() else {
            return false;
        };
        let signed = self
            .keys
            .get(&deletion.remover)
            .is_some_and(|key| seal::roomed_by(key, &statement, &deletion.signature));
        if !signed {
            self.counts.forged += 1;
            return false;
        }
        if self.deletes.values().any(|(held, _)| *held == account) {
            return true;
        }
        self.deletes.insert(statement, (account, deletion.clone()));
        self.withheld.insert(account);
        self.silence(account);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            if self
                .links
                .get(&link)
                .is_some_and(|far| self.withheld.contains(&far.author.account))
            {
                continue;
            }
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Delete {
                    deletion: deletion.clone(),
                }),
            });
        }
        true
    }

    /// The heads queued for `account`'s links are dropped: the next acknowledgement would send them
    /// to an account every frame is withheld from.
    fn silence(&mut self, account: u32) {
        for (link, far) in &self.links {
            if far.author.account == account {
                self.heads.closed(*link);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Room: this end holds a membership delete of `account` whose
    /// digest no frame brought it: every frame is withheld from that account at once.
    pub fn withhold(&mut self, account: u32) {
        if self.withheld.insert(account) {
            self.silence(account);
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of `account`.
    pub fn removed(&mut self, account: u32) {
        self.room.remove(account);
        self.withheld.insert(account);
        self.deletes.retain(|_, (removed, _)| *removed != account);
        self.silence(account);
    }

    /// docs/spec/sync/peers.yaml, Room: the audience log ordered the `Remove` of the account
    /// `root`, which decides its devices' undecided frames at the place the logs seated it.
    /// Answers whether the logs ever seated it here.
    pub fn removed_root(&mut self, root: &Key) -> bool {
        match self.places.get(root).copied() {
            Some(account) => {
                self.removed(account);
                true
            }
            None => false,
        }
    }

    /// This end's own write, built in the commit of its write, carrying every delete it holds
    /// unordered, then sent behind its burst's fence to every link that takes its author.
    pub fn write(
        &mut self,
        writes: Vec<Write>,
        body: [u8; 32],
        principal: Principal,
        sign: &mut Sign<'_>,
        lease: &dyn Lease,
    ) -> Frame {
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let frame = self.room.write(
            writes,
            body,
            (principal.writer, principal.counter),
            deletes,
            sign,
        );
        self.keep(&frame);
        self.carry(&frame.header);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.cross(link, &frame, lease);
        }
        frame
    }

    fn carry(&mut self, header: &Header) {
        for digest in &header.deletes {
            if self.deletes.contains_key(digest) {
                self.carriers
                    .entry(*digest)
                    .or_default()
                    .insert(header.author);
            }
        }
    }

    /// `frame` to `link`'s far end: nothing to an account this end withholds from, else the body
    /// within the far end's lease and the header alone outside it; an own frame first behind the
    /// fence of its burst.
    fn cross(&mut self, link: u32, frame: &Frame, lease: &dyn Lease) {
        let Some(far) = self.links.get(&link) else {
            return;
        };
        if self.withheld.contains(&far.author.account) {
            self.counts.withheld += 1;
            return;
        }
        let account = far.author.account;
        if self.room.send(frame.header.author, frame.header.turn) {
            self.out.push(Out::Fence);
        }
        let named = self.cells.named(&frame.writes);
        let bodied = self.room.bodied(frame.header.author, frame.header.turn);
        let writes = if bodied && lease.covers(account, &named) {
            self.counts.bodies += 1;
            Some(frame.writes.clone())
        } else {
            self.counts.headers += 1;
            None
        };
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Frame {
                header: frame.header.clone(),
                signature: frame.signature,
                writes,
            }),
        });
    }

    /// A frame another end sent or relayed, over `link` or from the deployment's lane: placed,
    /// then streamed to the links that take its author and headed to the others.
    pub fn take(&mut self, link: Option<u32>, frame: &Frame, lease: &dyn Lease) -> Taken {
        self.counts.taken += 1;
        let taken = self.room.take(frame);
        let header = &frame.header;
        match taken {
            Taken::Placed | Taken::Waits => self.keep(frame),
            Taken::Held | Taken::Headed => return taken,
            Taken::Convicted => {
                self.keep(frame);
                self.counts.refused += 1;
                return taken;
            }
            Taken::Split => {
                self.counts.refused += 1;
                return taken;
            }
        }
        self.carry(header);
        if !self.room.relays(header) {
            return taken;
        }
        let author = packed(header.author);
        if let Some(link) = link
            && self
                .routes
                .route(author)
                .is_none_or(|route| route.via.is_none())
        {
            self.routes.chose(author, Some(link));
        }
        self.routes.placed(author, header.turn);
        let others: Vec<u32> = self
            .links
            .keys()
            .copied()
            .filter(|other| Some(*other) != link)
            .collect();
        for other in others {
            let Some(far) = self.links.get(&other) else {
                continue;
            };
            if self.withheld.contains(&far.author.account) {
                self.counts.withheld += 1;
                continue;
            }
            if far.takes.contains(&header.author) {
                self.cross(other, frame, lease);
            } else if let Some(heads) = self.heads.durable(
                other,
                Head {
                    author,
                    turn: header.turn,
                },
            ) {
                self.counts.heads += 1;
                self.out.push(Out::Send {
                    link: other,
                    message: Box::new(Message::Heads { heads }),
                });
            }
        }
        taken
    }

    /// docs/spec/sync/peers.yaml, Projected: a frame whose body this end's lease did not cover, its
    /// signed header alone: kept for the body that a later take brings, placing nothing and
    /// waited on by nothing, and streamed on as a header to the links that take its author.
    fn headed(&mut self, header: &Header, signature: [u8; 64], lease: &dyn Lease) {
        self.counts.headers += 1;
        let taken = self.room.take_header(header, signature);
        if matches!(taken, Taken::Headed | Taken::Convicted) {
            self.unkept.push(
                Wired::Frame {
                    header: header.clone(),
                    signature,
                    writes: None,
                }
                .encode(),
            );
        }
        if taken != Taken::Headed {
            if matches!(taken, Taken::Convicted | Taken::Split) {
                self.counts.refused += 1;
            }
            return;
        }
        self.carry(header);
        if !self.room.relays(header) {
            return;
        }
        let frame = Frame {
            header: header.clone(),
            signature,
            writes: Vec::new(),
        };
        let takers: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| far.takes.contains(&header.author))
            .map(|(link, _)| *link)
            .collect();
        for link in takers {
            self.cross(link, &frame, lease);
        }
    }

    /// A message over `link`.
    pub fn received(&mut self, link: u32, message: Message, lease: &dyn Lease) {
        if !self.links.contains_key(&link) {
            return;
        }
        match message {
            Message::Hello { vector } => {
                let held: BTreeMap<Author, u32> = vector.into_iter().collect();
                for frame in self.room.lacks(&held) {
                    self.cross(link, &frame, lease);
                }
            }
            Message::Delete { deletion } => {
                if !self.delete(&deletion) {
                    self.counts.refused += 1;
                }
            }
            Message::Frame {
                header,
                signature,
                writes,
            } => {
                if let Some(writes) = writes {
                    let frame = Frame {
                        header,
                        signature,
                        writes,
                    };
                    self.take(Some(link), &frame, lease);
                } else {
                    self.headed(&header, signature, lease);
                }
            }
            Message::Lease { lease } => {
                if let Some(far) = self.links.get(&link) {
                    let account = far.author.account;
                    if let Some(leased) = Leased::decode(&lease) {
                        self.out.push(Out::Leased {
                            account,
                            lease: Box::new(leased),
                        });
                    } else {
                        self.counts.forged += 1;
                        self.out.push(Out::Fault { link });
                    }
                }
            }
            Message::Proof { proof } => {
                let Proof { first, second } = *proof;
                let (author, turn) = (first.0.author, first.0.turn);
                if second.0.author == author
                    && second.0.turn == turn
                    && second.0.digest != first.0.digest
                    && self.signed(&first.0, &first.1)
                    && self.signed(&second.0, &second.1)
                {
                    self.counts.proofs += 1;
                    self.room.prove(author, turn);
                } else {
                    self.counts.forged += 1;
                    self.out.push(Out::Fault { link });
                }
            }
            Message::Heads { heads } => {
                for head in heads {
                    if let Some(moved) = self.routes.heard(link, head) {
                        self.out.push(Out::Send {
                            link: moved.link,
                            message: Box::new(Message::Take {
                                author: unpacked(moved.author),
                                from: moved.from,
                            }),
                        });
                    }
                }
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Acked),
                });
            }
            Message::Acked => {
                if let Some(heads) = self.heads.acked(link) {
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Heads { heads }),
                    });
                }
            }
            Message::Take { author, from } => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.takes.insert(author);
                }
                for frame in self.room.chain(author, from) {
                    self.cross(link, &frame, lease);
                }
            }
        }
    }

    /// The room's id: its audience row's.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What the cell `(table, row, field)` renders over its landed content, none where this end
    /// never numbered it.
    #[must_use]
    pub fn render(&self, table: &str, row: &str, field: &str) -> Option<storage::room::Rendered> {
        let key = (table.to_owned(), row.to_owned(), field.to_owned());
        let (_, cell) = self.cells.numbers.get(&key)?;
        Some(self.room.render(*cell))
    }

    /// docs/spec/sync/peers.yaml, Ranked: one fold unit of the row `(table, row)` an answer
    /// carried, landed whole: `unit` names its plain fields (empty) or one collaborative field,
    /// `cells` each cell's name and source, `marks` the unit's marks. A cell this end never numbered
    /// is numbered here, so a write reaching it later ranks against its floor; a source's op index is
    /// its write's place in the frame this end holds, the first where it holds none, whose turn the
    /// marks decide.
    pub fn land(
        &mut self,
        table: &str,
        row: &str,
        unit: &str,
        cells: &[(String, Option<Reference>)],
        marks: Marks,
    ) {
        let own = !unit.is_empty();
        let number = self.cells.unit(table, row, own.then_some(unit));
        let landed: Vec<(u32, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| {
                let (_, cell) = self.cells.cell(table, row, name, own);
                (
                    cell,
                    source.map(|reference| (reference, self.room.op(&reference, cell))),
                )
            })
            .collect();
        self.room.land(number, &landed, marks);
    }

    /// `named` numbered as this end numbers cells, a cell met first numbered now: a harness
    /// that writes and takes by number names its cells in its own order first.
    pub fn number(&mut self, named: &[Named]) -> Vec<Write> {
        self.cells.numbered(named)
    }

    /// A record's writes to rows `ours` answers are this room's, by name
    /// (docs/spec/sync/peers.yaml, Projected).
    pub fn project(
        &mut self,
        push: &Push,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        self.cells.project(push, ours)
    }

    /// docs/spec/sync/peers.yaml, Ranked, Room: this end's own write of `named`, its body's digest
    /// and its header's under the room's id, the header signed by `sign` (the device key's
    /// signature of a digest), then sent as [`Self::write`] sends.
    pub fn frame(
        &mut self,
        named: &[Named],
        principal: Principal,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
        lease: &dyn Lease,
    ) -> Frame {
        let writes = self.cells.numbered(named);
        let body = body(&self.name, named);
        let name = self.name.clone();
        self.write(
            writes,
            body,
            principal,
            &mut |header| {
                let digest = digest(&name, &header_bytes(header));
                (digest, sign(&digest))
            },
            lease,
        )
    }

    /// docs/spec/sync/peers.yaml, Projected: this device's leases, each as its answer carried it,
    /// presented to every link now and to each as it opens.
    pub fn present(&mut self, leases: Vec<Vec<u8>>) {
        if leases == self.leases {
            return;
        }
        self.leases = leases;
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            for lease in &self.leases {
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Lease {
                        lease: lease.clone(),
                    }),
                });
            }
        }
    }

    /// Whether `signature` is the device key's the room's logs give `header`'s author, of the
    /// header's digest.
    fn signed(&self, header: &Header, signature: &[u8; 64]) -> bool {
        self.keys
            .get(&header.author)
            .is_some_and(|key| seal::roomed_by(key, &header.digest, signature))
    }

    /// `message` as the wire carries it: its length, then its body, a frame's writes named.
    #[must_use]
    pub fn encode(&mut self, message: &Message) -> Vec<u8> {
        let bytes = match message {
            Message::Frame {
                header,
                signature,
                writes,
            } => Wired::Frame {
                header: header.clone(),
                signature: *signature,
                writes: writes.as_deref().map(|writes| self.cells.named(writes)),
            }
            .encode(),
            other => Wired::Message(other.clone()).encode(),
        };
        self.counts.bytes_out += bytes.len() as u64;
        bytes
    }

    /// docs/spec/sync/peers.yaml, Signed, Bounded: bytes of `link`'s stream, read as whole
    /// messages behind what it held; each frame checked at the wire, its header's digest the
    /// room's, its signature its author's device key's, its body's digest the header's, before
    /// [`Self::received`] takes it. A message past the bound, bytes that do not decode or a frame
    /// that does not verify faults the link.
    pub fn bytes(&mut self, link: u32, bytes: &[u8], lease: &dyn Lease) {
        self.counts.bytes_in += bytes.len() as u64;
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        far.buffer.extend_from_slice(bytes);
        let buffer = std::mem::take(&mut far.buffer);
        let mut at = 0;
        let mut messages = Vec::new();
        let mut fault = false;
        while at < buffer.len() {
            let mut reader = Reader::new(buffer.get(at..).unwrap_or_default());
            let Ok(length) = reader.count() else {
                break;
            };
            let start = at + reader.at();
            if length > BOUND {
                fault = true;
                break;
            }
            let Some(body) = buffer.get(start..start + length) else {
                break;
            };
            if let Ok(wired) = Wired::decode(body, &self.name) {
                messages.push(wired);
            } else {
                fault = true;
                break;
            }
            at = start + length;
        }
        if let Some(far) = self.links.get_mut(&link) {
            far.buffer = buffer.get(at..).unwrap_or_default().to_vec();
        }
        for wired in messages {
            let message = match wired {
                Wired::Message(message) => message,
                Wired::Frame {
                    header,
                    signature,
                    writes,
                } => {
                    let bodied = writes
                        .as_ref()
                        .is_none_or(|writes| body(&self.name, writes) == header.body);
                    if !bodied || !self.signed(&header, &signature) {
                        self.counts.forged += 1;
                        fault = true;
                        break;
                    }
                    Message::Frame {
                        writes: writes.map(|writes| self.cells.numbered(&writes)),
                        header,
                        signature,
                    }
                }
            };
            self.received(link, message, lease);
        }
        if fault {
            self.out.push(Out::Fault { link });
            self.unlinked(link);
        }
    }

    /// docs/spec/storage/durability.md, Marker: a frame this end now holds, kept in its wire form
    /// for the store.
    fn keep(&mut self, frame: &Frame) {
        let wired = Wired::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: Some(self.cells.named(&frame.writes)),
        };
        self.unkept.push(wired.encode());
    }

    /// docs/spec/storage/durability.md, Marker: the frames this end took or wrote since the last
    /// keep, kept in `store` under the room's id in the order this end took them, so a reopen
    /// takes them again in that order before any is sent.
    pub fn persist(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.unkept.is_empty() {
            return Ok(());
        }
        let unkept = std::mem::take(&mut self.unkept);
        store.rooms().keep(&self.name, self.kept, &unkept)?;
        self.kept += unkept.len() as u64;
        Ok(())
    }

    /// The frames `store` kept of this room, taken again in the order this end first took them:
    /// the room order, its conviction index and this end's own turns stand as they stood. Answers
    /// how many it took.
    pub fn restore(&mut self, store: &EmbeddedStore) -> Result<u64, StorageError> {
        let kept = store.rooms().read(&self.name)?;
        for bytes in &kept {
            let mut reader = Reader::new(bytes);
            let wired = reader
                .count()
                .ok()
                .and_then(|length| bytes.get(reader.at()..reader.at() + length))
                .and_then(|body| Wired::decode(body, &self.name).ok());
            let Some(Wired::Frame {
                header,
                signature,
                writes,
            }) = wired
            else {
                return Err(undecoded());
            };
            match writes {
                Some(writes) => {
                    let writes = self.cells.numbered(&writes);
                    self.room.take(&Frame {
                        header,
                        signature,
                        writes,
                    });
                }
                None => {
                    self.room.take_header(&header, signature);
                }
            }
        }
        self.kept = kept.len() as u64;
        Ok(self.kept)
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign records this end holds placed and
    /// undecided at the cells `named` writes, a record of another account's each, with the cells it
    /// overwrites; called at this device's write's commit, before its own frame places. The
    /// deployment keeps only the claims whose cells the record's run read none of.
    #[must_use]
    pub fn claims(&self, named: &[Named]) -> Vec<Claim> {
        let mut claimed: BTreeMap<(Author, u32), Vec<Place>> = BTreeMap::new();
        for write in named {
            if write.field.is_empty() {
                continue;
            }
            let key = (write.table.clone(), write.row.clone(), write.field.clone());
            let Some((_, cell)) = self.cells.numbers.get(&key) else {
                continue;
            };
            for record in self.room.placed(*cell) {
                if record.0.account != self.me.account {
                    claimed.entry(record).or_default().push(key.clone());
                }
            }
        }
        claimed
            .into_iter()
            .filter_map(|((author, turn), cells)| {
                let (header, signature) = self.room.header(author, turn)?;
                Some(Claim {
                    principal: Principal::of(header),
                    header: header_bytes(header),
                    signature: *signature,
                    cells,
                })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each author's route.
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .values()
            .filter_map(|author| Some((*author, self.routes.route(packed(*author))?)))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed: each delete held, its account and the member devices
    /// whose frames show they hold it.
    #[must_use]
    pub fn removals(&self) -> Vec<(u32, u32)> {
        self.deletes
            .iter()
            .map(|(digest, (account, _))| {
                let holders = self.carriers.get(digest).map_or_default(BTreeSet::len);
                (*account, u32::try_from(holders).unwrap_or(u32::MAX))
            })
            .collect()
    }
}

/// docs/spec/sync/peers.yaml, Projected: the cells of one room's rows, each a fold unit's: a row's
/// plain fields one unit, each collaborative field its own. Each end numbers them in the order it
/// meets them, so the wire names them and each end maps the names to its own numbers.
#[derive(Default)]
pub struct Cells {
    units: BTreeMap<(String, String, Option<String>), u32>,
    numbers: BTreeMap<(String, String, String), (u32, u32)>,
    /// Each cell's name by its number, and whether its unit is a collaborative field's own.
    names: Vec<(String, String, String, bool)>,
}

impl Cells {
    fn unit(&mut self, table: &str, row: &str, field: Option<&str>) -> u32 {
        let next = u32::try_from(self.units.len()).unwrap_or(u32::MAX);
        *self
            .units
            .entry((table.to_owned(), row.to_owned(), field.map(str::to_owned)))
            .or_insert(next)
    }

    fn cell(&mut self, table: &str, row: &str, field: &str, own: bool) -> (u32, u32) {
        let key = (table.to_owned(), row.to_owned(), field.to_owned());
        if let Some(held) = self.numbers.get(&key) {
            return *held;
        }
        let unit = (
            table.to_owned(),
            row.to_owned(),
            own.then(|| field.to_owned()),
        );
        let next = u32::try_from(self.units.len()).unwrap_or(u32::MAX);
        let unit = *self.units.entry(unit).or_insert(next);
        let cell = u32::try_from(self.numbers.len()).unwrap_or(u32::MAX);
        self.numbers.insert(key, (unit, cell));
        self.names
            .push((table.to_owned(), row.to_owned(), field.to_owned(), own));
        (unit, cell)
    }

    /// `writes` by their cells' names; a write of a cell this end never numbered names nothing.
    #[must_use]
    pub fn named(&self, writes: &[Write]) -> Vec<Named> {
        writes
            .iter()
            .filter_map(|write| {
                let (table, row, field, own) = self.names.get(usize::try_from(write.cell).ok()?)?;
                Some(Named {
                    table: table.clone(),
                    row: row.clone(),
                    field: field.clone(),
                    own: *own,
                    effect: write.effect,
                })
            })
            .collect()
    }

    /// `named` by this end's numbers, numbering a cell it meets first.
    pub fn numbered(&mut self, named: &[Named]) -> Vec<Write> {
        named
            .iter()
            .map(|write| {
                let (unit, cell) = self.cell(&write.table, &write.row, &write.field, write.own);
                Write {
                    unit,
                    cell,
                    effect: write.effect,
                }
            })
            .collect()
    }

    /// A record's room frame writes: its writes to rows `ours` answers are this room's, given the
    /// row's value where the record holds it, and nothing of another table or room. A row's plain
    /// fields reset their cells, a deleted row its row cell, and a collaborative field's rows its
    /// field's cell.
    pub fn project(
        &mut self,
        push: &Push,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        let mut writes = Vec::new();
        let mut rows: BTreeSet<(&str, &str)> = BTreeSet::new();
        for image in &push.after_images {
            match image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    collaborative,
                    ..
                } if ours(table, row_id, Some(value)) => {
                    rows.insert((table, row_id));
                    let Value::Object(object) = value else {
                        continue;
                    };
                    for (field, _) in object.iter() {
                        if field.starts_with('_') || collaborative.iter().any(|held| held == field)
                        {
                            continue;
                        }
                        writes.push(self.reset(table, row_id, field, false));
                    }
                }
                Image::Deleted { table, row_id } if ours(table, row_id, None) => {
                    writes.push(self.reset(table, row_id, "", false));
                }
                Image::Value { .. } | Image::Deleted { .. } => {}
            }
        }
        let fielded = push
            .fields
            .iter()
            .map(|field| {
                (
                    &field.table,
                    &field.row_id,
                    &field.field,
                    Self::sum(&field.row),
                )
            })
            .chain(
                push.held
                    .iter()
                    .map(|held| (&held.table, &held.row_id, &held.field, None)),
            );
        for (table, row, field, sum) in fielded {
            if rows.contains(&(table.as_str(), row.as_str())) || ours(table, row, None) {
                self.cell(table, row, field, true);
                writes.push(Named {
                    table: table.clone(),
                    row: row.clone(),
                    field: field.clone(),
                    own: true,
                    effect: sum.map_or(Effect::Reset, Effect::Sum),
                });
            }
        }
        writes
    }

    /// docs/spec/sync/peers.yaml, Ranked: a count's write crosses as the sum of its differences,
    /// which adds over whatever reset stands; any other collaborative write resets its cell.
    fn sum(row: &[u8]) -> Option<i64> {
        let row = sequence::fold::Row::decode(row).ok()?;
        let mut sum: i64 = 0;
        for op in &row.ops {
            match op.form {
                sequence::fold::Form::Count { diff } if op.path.is_empty() => {
                    sum = sum.checked_add(diff)?;
                }
                _ => return None,
            }
        }
        (!row.ops.is_empty()).then_some(sum)
    }

    fn reset(&mut self, table: &str, row: &str, field: &str, own: bool) -> Named {
        self.cell(table, row, field, own);
        Named {
            table: table.to_owned(),
            row: row.to_owned(),
            field: field.to_owned(),
            own,
            effect: Effect::Reset,
        }
    }
}
