//! docs/spec/fields/ids.yaml, Writer, Owner, Counter

use value::{Domain, Hasher};

pub const WRITER: usize = 17;
pub const ID: usize = 25;
/// docs/spec/fields/ids.yaml, Writer
const REPLICA: u8 = 0x03;
/// docs/spec/fields/ids.yaml, Writer
const DEPLOYMENT: u8 = 0x02;
/// docs/spec/runtime/limits/fields.yaml, Counter
pub const SAFE: u64 = (1 << 53) - 1;

const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const TEXT: usize = 34;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Writer(pub [u8; WRITER]);

impl Writer {
    /// docs/spec/fields/ids.yaml, Named
    #[must_use]
    pub const fn tie(&self) -> u64 {
        let [_, bytes @ .., _, _, _, _, _, _, _, _] = self.0;
        u64::from_be_bytes(bytes)
    }

    /// docs/spec/fields/ids.yaml, Deployed
    #[must_use]
    pub fn adopt((counter, nonce): (u64, &str), digest: &str) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher
            .bytes(b"adopt")
            .bytes(counter.to_string().as_bytes())
            .bytes(nonce.as_bytes())
            .bytes(digest.as_bytes());
        Self::digested(DEPLOYMENT, &hasher.finish())
    }

    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn replica(replica: &str) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher.bytes(replica.as_bytes());
        Self::digested(REPLICA, &hasher.finish())
    }

    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn owner(replica: &str, key: Option<&[u8; 32]>) -> Self {
        match key {
            Some(key) => Self::keyed(key, &Self::commit(replica)),
            None => Self::replica(replica),
        }
    }

    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn commit(replica: &str) -> [u8; 32] {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher.bytes(b"commit").bytes(replica.as_bytes());
        hasher.finish()
    }

    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn keyed(key: &[u8; 32], commit: &[u8; 32]) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher.bytes(b"keyed").fixed(key).fixed(commit);
        Self::digested(REPLICA, &hasher.finish())
    }

    /// docs/spec/fields/ids.yaml, Prefix
    #[must_use]
    pub fn prefix(&self) -> [u8; 8] {
        let mut hasher = Hasher::new(Domain::ID_PREFIX);
        hasher.bytes(&self.0);
        let digest = hasher.finish();
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&digest[..8]);
        prefix
    }

    /// docs/spec/fields/ids.yaml, Writer
    fn digested(kind: u8, digest: &[u8; 32]) -> Self {
        let mut bytes = [0u8; WRITER];
        bytes[0] = kind;
        bytes[1..].copy_from_slice(&digest[..16]);
        Self(bytes)
    }

    /// docs/spec/fields/ids.yaml, Writer
    #[must_use]
    pub const fn deployment() -> Self {
        let mut bytes = [0u8; WRITER];
        bytes[0] = DEPLOYMENT;
        Self(bytes)
    }

    /// docs/spec/fields/merge.yaml, Head
    #[must_use]
    pub fn head(writer: Self, counter: u64) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher
            .bytes(b"head")
            .bytes(&writer.0)
            .fixed(&counter.to_be_bytes());
        Self::digested(DEPLOYMENT, &hasher.finish())
    }

    /// docs/spec/fields/conflicts.yaml, Cycle
    #[must_use]
    pub fn revert(key: &Id) -> Self {
        let mut hasher = Hasher::new(Domain::AUTHOR);
        hasher.bytes(b"revert").bytes(&key.bytes());
        Self::digested(DEPLOYMENT, &hasher.finish())
    }
}

/// docs/spec/fields/ids.yaml, Counter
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

    #[must_use]
    pub fn add(&self, by: u32) -> Self {
        Self {
            writer: self.writer,
            clock: self.clock + u64::from(by),
        }
    }

    #[must_use]
    pub fn precedes(&self, next: &Self) -> bool {
        self.writer == next.writer && self.clock + 1 == next.clock
    }
}
