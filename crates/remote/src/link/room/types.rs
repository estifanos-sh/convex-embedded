//! docs/spec/sync/peers.yaml, Room

use sequence::room::Header;
use value::{Reader, Refusal, Writer};

use super::{Author, Place, Record, Verdict, digest};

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

    /// docs/spec/sync/peers.yaml, Stands
    #[must_use]
    pub const fn record(&self) -> Record {
        Record {
            writer: sequence::Writer(self.writer),
            counter: self.counter,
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

/// docs/spec/sync/peers.yaml, Listed
#[must_use]
pub fn statement(digest: &[u8; 32], units: &[u32]) -> Vec<u8> {
    let mut out = Writer::new();
    out.byte(ROOM_REJECTED);
    out.raw(digest);
    Verdict::units(&mut out, units);
    out.finish()
}
