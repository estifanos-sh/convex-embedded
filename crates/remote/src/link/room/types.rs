//! docs/spec/sync/peers.yaml, Room

use super::wired::{ROOM_REJECTED, author_decode, author_encode};
use super::{
    Author, Digest, Domain, Hasher, Head, Header, Key, Proof, Reader, Records, Refusal, Tip, Writer,
};

pub use storage::room::Motion;

pub use storage::room::{Named, Verdict};

/// docs/spec/sync/peers.yaml, Ranked, Superseded
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Principal {
    pub writer: [u8; 17],
    /// docs/spec/fields/ids.yaml, Owner
    pub commit: [u8; 32],
    pub counter: u64,
}

impl Principal {
    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn replica(replica: &storage::Replica, counter: u64) -> Self {
        Self {
            writer: replica.writer().0,
            commit: sequence::Writer::commit(&value::Hex::encode(&replica.id)),
            counter,
        }
    }

    /// docs/spec/sync/peers.yaml, Headed
    #[must_use]
    pub fn framed(room: &str, header: &[u8]) -> Option<Self> {
        Header::decode(header, super::digest(room, header))
            .ok()
            .map(|header| Self::of(&header))
    }

    pub(super) const fn of(header: &Header) -> Self {
        Self {
            writer: header.writer,
            commit: header.commit,
            counter: header.counter,
        }
    }
}

/// docs/spec/sync/peers.yaml, Superseded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub principal: Principal,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub cells: Vec<Place>,
}

/// docs/spec/sync/peers.yaml, Superseded
pub use storage::room::Place;

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device {
    pub key: Key,
    pub author: Author,
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub root: Key,
    pub admitted: Key,
    pub devices: Vec<Device>,
    pub removed: Vec<Author>,
}

/// docs/spec/sync/keys.yaml, Learned; docs/spec/sync/peers.yaml, Room
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    pub root: Key,
    pub at: u32,
    pub remover: Author,
    pub signature: [u8; 64],
}

impl Deletion {
    /// docs/spec/sync/peers.yaml, Room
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

/// docs/spec/sync/peers.yaml, Link
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "a message is built to be sent or read once, and travels boxed in `Out::Send`; a frame is most of what a stream carries"
    )
)]
pub enum Message {
    /// docs/spec/sync/peers.yaml, Forked, Room
    Hello {
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
        first: u32,
    },
    /// docs/spec/sync/keys.yaml, Learned
    Delete { deletion: Deletion },
    /// docs/spec/sync/peers.yaml, Projected, Forked
    Frame {
        header: Header,
        signature: [u8; 64],
        writes: Option<Vec<Named>>,
    },
    /// docs/spec/sync/peers.yaml, Fingers
    Heads { heads: Vec<Head> },
    /// docs/spec/sync/peers.yaml, Fingers
    Acked,
    /// docs/spec/sync/peers.yaml, Link
    Take { author: Author, from: u32 },
    /// docs/spec/sync/peers.yaml, Forked
    Proof { proof: Box<Proof> },
    /// docs/spec/sync/peers.yaml, Forked
    Chain { headers: Vec<(Header, [u8; 64])> },
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    Tips { tips: Vec<Tip>, reply: bool },
    /// docs/spec/sync/peers.yaml, Room, Keyrings
    Keys { records: Vec<Records> },
    /// docs/spec/sync/peers.yaml, Sent
    Undecided { records: Vec<(Author, u32)> },
    /// docs/spec/sync/peers.yaml, Verdict, Signed
    Rejected {
        author: Author,
        turn: u32,
        verdict: Verdict,
    },
    /// docs/spec/sync/peers.yaml, Kept
    Holds {
        author: Author,
        turn: u32,
        units: Vec<u32>,
    },
    /// docs/spec/sync/peers.yaml, Carried
    Lane { up: bool },
    /// docs/spec/sync/peers.yaml, Carried
    Carried {
        replica: crate::link::wire::Replica,
        push: Box<storage::push::Push>,
    },
}

/// docs/spec/sync/peers.yaml, Listed
#[must_use]
pub fn statement(digest: &[u8; 32], units: &[u32]) -> Vec<u8> {
    let mut out = Writer::new();
    out.byte(ROOM_REJECTED);
    out.raw(digest);
    Verdict::units(&mut out, units);
    out.finish()
}
