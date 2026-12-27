//! docs/spec/sync/peers.yaml, Room

use sequence::room::Header;
use value::{Digest, Domain, Hasher, Reader, Refusal, Writer};

use super::{Author, Place, Verdict, digest};
use crate::link::tree::Key;

/// docs/spec/sync/peers.yaml, Verdict
const ROOM_REJECTED: u8 = 3;

pub use storage::room::Motion;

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
        Header::decode(header, digest(room, header))
            .ok()
            .map(|header| Self {
                writer: header.writer,
                commit: header.commit,
                counter: header.counter,
            })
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

/// docs/spec/sync/link.yaml, Framed
pub(super) fn author_encode(out: &mut Writer, author: Author) {
    out.u32(author.account);
    out.u32(author.device);
}

pub(super) fn author_decode(input: &mut Reader<'_>) -> Result<Author, Refusal> {
    Ok(Author {
        account: input.u32()?,
        device: input.u32()?,
    })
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

/// docs/spec/sync/peers.yaml, Listed
#[must_use]
pub fn statement(digest: &[u8; 32], units: &[u32]) -> Vec<u8> {
    let mut out = Writer::new();
    out.byte(ROOM_REJECTED);
    out.raw(digest);
    Verdict::units(&mut out, units);
    out.finish()
}
