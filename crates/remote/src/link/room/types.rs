//! The room's public vocabulary: epochs, named writes, principals, claims, members, deletions and the messages a link carries.

use super::wired::{ROOM_REJECTED, author_decode, author_encode};
use super::{
    Author, Digest, Domain, Hasher, Head, Header, Key, Proof, Reader, Records, Refusal, Tip, Writer,
};

pub use storage::room::Motion;

pub use storage::room::Named;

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

    /// The record whose room frame of `room` is the signed header `header`, where it decodes.
    #[must_use]
    pub fn framed(room: &str, header: &[u8]) -> Option<Self> {
        Header::decode(header, super::digest(room, header))
            .ok()
            .map(|header| Self::of(&header))
    }

    pub(super) const fn of(header: &Header) -> Self {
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

/// docs/spec/sync/peers.yaml, Superseded
pub use storage::room::Place;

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

    pub(super) fn encode(&self, out: &mut Writer) {
        out.raw(&self.root);
        out.u32(self.at);
        author_encode(out, self.remover);
        out.raw(&self.signature);
    }

    pub(super) fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            root: input.array::<32>()?,
            at: input.u32()?,
            remover: author_decode(input)?,
            signature: input.array::<64>()?,
        })
    }
}

/// What a room stream carries, in order.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "a message is built to be sent or read once, and travels boxed in `Out::Send`; a frame is most of what a stream carries"
    )
)]
pub enum Message {
    /// The turn past the greatest this end holds of each author, with the author's chain before
    /// that turn (docs/spec/sync/peers.yaml, Forked), the successions and newest audience log
    /// length this end holds, past which no frame is streamed to it, and the successions of the
    /// first root it holds a log of, before which none is (docs/spec/sync/peers.yaml, Room).
    Hello {
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
        first: u32,
    },
    /// A membership delete this end holds, in its signed form.
    Delete { deletion: Deletion },
    /// A frame's signed header and its signature, with its writes by their cells' names where the
    /// sending end holds them (docs/spec/sync/peers.yaml, Projected, Forked).
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Named>>,
    },
    /// Turns of authors the far end does not take from this end.
    Heads { heads: Vec<Head> },
    /// The far end took the last `Heads`.
    Acked,
    /// Stream `author`'s frames from `from` on: this link is now the author's upstream.
    Take { author: Author, from: u32 },
    /// docs/spec/sync/peers.yaml, Forked: two headers of one author its chain cannot hold both of,
    /// each with its signature.
    Proof { proof: Box<Proof> },
    /// docs/spec/sync/peers.yaml, Forked: an author's signed headers this end holds up to the turn
    /// where its chain and the far end's `hello` differ, a page of Convex's array bound each, for
    /// the far end to find the first turn the two chains split at.
    Chain { headers: Vec<(Header, [u8; 64])> },
    /// docs/spec/sync/peers.yaml, Room, Keyrings: what this end holds of the room's audience
    /// keyring, after `Hello` and again as it moves; `reply` answers the far end's.
    Tips { tips: Vec<Tip>, reply: bool },
    /// docs/spec/sync/peers.yaml, Room, Keyrings: the audience's log entries and sender records
    /// the far end's tips showed it lacks.
    Keys { records: Vec<Records> },
    /// docs/spec/sync/peers.yaml, Released: the records whose cells this end still shows, sent as
    /// a link opens, a page of Convex's array bound each, for the far end to answer with the
    /// verdicts it holds of them.
    Undecided { records: Vec<(Author, u32)> },
    /// docs/spec/sync/peers.yaml, Released, Signed: `author`'s `rejected` of its record at `turn`,
    /// the signature of [`statement`] over the frame's digest by a device key of the author's
    /// account.
    Rejected {
        author: Author,
        turn: u32,
        signature: [u8; 64],
    },
    /// docs/spec/sync/peers.yaml, Released: this end holds the verdict of `author`'s frame at
    /// `turn` that the link brought, so the far end may count this device told.
    Holds { author: Author, turn: u32 },
    /// docs/spec/sync/peers.yaml, Carried: whether this end takes its account's records to push,
    /// told as the link opens and on each change.
    Lane { up: bool },
    /// docs/spec/sync/peers.yaml, Carried: a record of the sending end's to push by custody, as
    /// the replica its author pushes it as.
    Carried {
        replica: crate::link::wire::Replica,
        push: Box<storage::push::Push>,
    },
}

/// docs/spec/sync/peers.yaml, Released: what an author's device key signs of its room frame
/// `digest` rejected, under the statement domain beside the session's verdicts
/// (`crate::link::wire`), whose tags it does not share.
#[must_use]
pub fn statement(digest: &[u8; 32]) -> Vec<u8> {
    let mut out = Writer::with_capacity(33);
    out.byte(ROOM_REJECTED);
    out.raw(digest);
    out.finish()
}
