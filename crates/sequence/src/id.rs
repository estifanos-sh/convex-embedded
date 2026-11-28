//! Identities (docs/spec/fields/ids.yaml): a writer is a namespace byte and a 16-byte author id, and
//! an id (a scalar, a list item or tree node, a record) is its writer and a u64 of that writer's:
//! its clock, or its counter. An application reads a list item's or tree node's id as `_id`, the 25
//! bytes in base64url without padding. `packages/embedded/src/sequence/id.ts` is the same.

use value::{Domain, Hasher};

pub const WRITER: usize = 17;
pub const ID: usize = 25;
/// docs/spec/fields/ids.yaml, Writer
const REPLICA: u8 = 0x03;
/// docs/spec/fields/ids.yaml, Writer
const DEPLOYMENT: u8 = 0x02;
/// The most a counter, clock or seq reaches: the deployment holds them as JavaScript numbers,
/// exact through 2^53 − 1, so the wire carries none past it and both ports refuse one.
pub const SAFE: u64 = (1 << 53) - 1;

const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
/// `_id`'s length: 25 bytes in base64url without padding.
const TEXT: usize = 34;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Writer(pub [u8; WRITER]);

impl Writer {
    /// Its tie: the first 8 bytes of its digest, big-endian, which a key's place breaks a
    /// position's tie by (docs/spec/sync/peers.yaml, Indexed). The deployment's writer's is 0.
    #[must_use]
    pub const fn tie(&self) -> u64 {
        let [_, bytes @ .., _, _, _, _, _, _, _, _] = self.0;
        u64::from_be_bytes(bytes)
    }

    /// The writer an outside write's adoption into field `field` mints under, from counter 0, at
    /// the control's version `(counter, nonce)` and the row value's 16 B digest `digest` in hex:
    /// `0x02 ‖ H(author, lp("adopt") ‖ lp(field) ‖ lp(counter) ‖ lp(nonce) ‖ lp(digest))[..16]`,
    /// as the deployment's `Authors.adopt` derives it (docs/spec/fields/ids.yaml, Deployed).
    #[must_use]
    pub fn adopt(field: &str, (counter, nonce): (u64, &str), digest: &str) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher
            .bytes(b"adopt")
            .bytes(field.as_bytes())
            .bytes(counter.to_string().as_bytes())
            .bytes(nonce.as_bytes())
            .bytes(digest.as_bytes());
        let digest = hasher.finish();
        let mut bytes = [0u8; WRITER];
        bytes[0] = DEPLOYMENT;
        bytes[1..].copy_from_slice(&digest[..16]);
        Self(bytes)
    }

    /// A replica's writer: `0x03 ‖ H(author, lp(replicaId))[..16]`. It names no deployment, so a
    /// store authors before it learns which one it replicates with.
    #[must_use]
    pub fn replica(replica: &str) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher.bytes(replica.as_bytes());
        let digest = hasher.finish();
        let mut bytes = [0u8; WRITER];
        bytes[0] = REPLICA;
        bytes[1..].copy_from_slice(&digest[..16]);
        Self(bytes)
    }

    /// The deployment's writer, under which Head entries are named and its own rows mint
    /// (docs/spec/fields/ids.yaml, Deployed).
    #[must_use]
    pub const fn deployment() -> Self {
        let mut bytes = [0u8; WRITER];
        bytes[0] = DEPLOYMENT;
        Self(bytes)
    }

    /// The writer a Head of `writer`'s record `counter` mints under, from clock 0:
    /// `0x02 ‖ H(author, lp("head") ‖ lp(writer) ‖ u64be(counter))[..16]`. Its ids are fixed when
    /// the push compiles it, before the sequencer places it.
    #[must_use]
    pub fn head(writer: Self, counter: u64) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher
            .bytes(b"head")
            .bytes(&writer.0)
            .fixed(&counter.to_be_bytes());
        let digest = hasher.finish();
        let mut bytes = [0u8; WRITER];
        bytes[0] = DEPLOYMENT;
        bytes[1..].copy_from_slice(&digest[..16]);
        Self(bytes)
    }

    /// The writer a tree move's placement `key` is put back under when the cycle law reverts it,
    /// at clock 0: `0x02 ‖ H(author, lp("revert") ‖ lp(key))[..16]`. A placement is reverted at
    /// most once, so the key it puts back is fresh.
    #[must_use]
    pub fn revert(key: &Id) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher.bytes(b"revert").bytes(&key.bytes());
        let digest = hasher.finish();
        let mut bytes = [0u8; WRITER];
        bytes[0] = DEPLOYMENT;
        bytes[1..].copy_from_slice(&digest[..16]);
        Self(bytes)
    }
}

/// `writer ‖ u64be(clock)`: an element named by its writer's clock, which the writer's replica
/// advances by one for each scalar or item it mints, across its records and fields
/// (docs/spec/fields/ids.yaml, Counter), so a typed run is id-consecutive; or a record named by its
/// writer's counter.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Id {
    pub writer: Writer,
    pub clock: u64,
}

impl Id {
    #[must_use]
    pub fn bytes(&self) -> [u8; ID] {
        let mut out = [0u8; ID];
        out[..WRITER].copy_from_slice(&self.writer.0);
        out[WRITER..].copy_from_slice(&self.clock.to_be_bytes());
        out
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (writer, clock) = bytes.split_first_chunk::<WRITER>()?;
        let clock = u64::from_be_bytes(*clock.as_array()?);
        (clock <= SAFE).then_some(Self {
            writer: Writer(*writer),
            clock,
        })
    }

    /// `_id`: the 25 bytes in base64url without padding.
    #[must_use]
    pub fn text(&self) -> String {
        let bytes = self.bytes();
        let mut out = String::with_capacity(TEXT);
        for chunk in bytes.chunks(3) {
            let a = chunk[0];
            let b = chunk.get(1).copied().unwrap_or(0);
            let c = chunk.get(2).copied().unwrap_or(0);
            out.push(char::from(URL[usize::from(a >> 2)]));
            out.push(char::from(URL[usize::from(((a & 3) << 4) | (b >> 4))]));
            if chunk.len() > 1 {
                out.push(char::from(URL[usize::from(((b & 15) << 2) | (c >> 6))]));
            }
            if chunk.len() > 2 {
                out.push(char::from(URL[usize::from(c & 63)]));
            }
        }
        out
    }

    /// The id an application's `_id` spells, in its one spelling.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != TEXT {
            return None;
        }
        let mut bytes = [0u8; ID];
        let mut at = 0;
        for group in text.as_bytes().chunks(4) {
            let mut digits = [0u8; 4];
            for (slot, byte) in group.iter().enumerate() {
                digits[slot] = Self::digit(*byte)?;
            }
            let [a, b, c, d] = digits;
            bytes[at] = (a << 2) | (b >> 4);
            at += 1;
            if group.len() > 2 {
                bytes[at] = ((b & 15) << 4) | (c >> 2);
                at += 1;
            } else if b & 15 != 0 {
                return None;
            }
            if group.len() > 3 {
                bytes[at] = ((c & 3) << 6) | d;
                at += 1;
            }
        }
        Self::decode(&bytes)
    }

    const fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'-' => Some(62),
            b'_' => Some(63),
            _ => None,
        }
    }

    /// The id `by` clock ticks past this one.
    #[must_use]
    pub fn add(&self, by: u32) -> Self {
        Self {
            writer: self.writer,
            clock: self.clock + u64::from(by),
        }
    }

    /// Whether `next` is the id right after this one in its writer's clock.
    #[must_use]
    pub fn precedes(&self, next: &Self) -> bool {
        self.writer == next.writer && self.clock + 1 == next.clock
    }
}
