//! Identities (protocol §2.1): a writer is a namespace byte and a 16-byte author id, and a scalar
//! is its writer and the writer's clock.

use sha2::{Digest as _, Sha256};

pub const WRITER: usize = 17;
pub const SCALAR: usize = 25;

/// `H(domain, parts)`: SHA-256 over the length-prefixed domain name, then the parts as framed by
/// the caller (protocol §P1).
pub struct Hash;

impl Hash {
    #[must_use]
    pub fn of(domain: &str, parts: &[&[u8]]) -> [u8; 32] {
        let mut hasher = Sha256::new();
        let name = format!("convex-embedded/proto/{domain}");
        hasher.update(Self::lp(name.as_bytes()));
        for part in parts {
            hasher.update(part);
        }
        hasher.finalize().into()
    }

    /// `lp(x) = u32be(len) ‖ x`.
    #[must_use]
    pub fn lp(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len() + 4);
        out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(bytes);
        out
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Writer(pub [u8; WRITER]);

impl Writer {
    /// A replica's writer: `0x01 ‖ H(author, lp(deployment) ‖ lp(replicaId))[..16]`.
    #[must_use]
    pub fn replica(deployment: &str, replica: &str) -> Self {
        let digest = Hash::of(
            "author",
            &[
                &Hash::lp(deployment.as_bytes()),
                &Hash::lp(replica.as_bytes()),
            ],
        );
        let mut bytes = [0u8; WRITER];
        bytes[0] = 0x01;
        bytes[1..].copy_from_slice(&digest[..16]);
        Self(bytes)
    }

    /// The deployment's writer, under which Head outcomes are named.
    #[must_use]
    pub const fn deployment() -> Self {
        let mut bytes = [0u8; WRITER];
        bytes[0] = 0x02;
        Self(bytes)
    }
}

/// An element: `writer ‖ u64be(clock)`, the clock the writer's replica advances by one for each
/// scalar it inserts, across its records and fields (§2.1, finding 12). Consecutive keystrokes of
/// one writer are id-consecutive, so a typed run is one leaf.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Scalar {
    pub writer: Writer,
    pub clock: u64,
}

impl Scalar {
    #[must_use]
    pub fn bytes(&self) -> [u8; SCALAR] {
        let mut out = [0u8; SCALAR];
        out[..WRITER].copy_from_slice(&self.writer.0);
        out[WRITER..].copy_from_slice(&self.clock.to_be_bytes());
        out
    }

    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SCALAR {
            return None;
        }
        let mut writer = [0u8; WRITER];
        writer.copy_from_slice(&bytes[..WRITER]);
        Some(Self {
            writer: Writer(writer),
            clock: u64::from_be_bytes(bytes[WRITER..].try_into().ok()?),
        })
    }

    /// The scalar `by` clock ticks past this one.
    #[must_use]
    pub fn add(&self, by: u32) -> Self {
        Self {
            writer: self.writer,
            clock: self.clock + u64::from(by),
        }
    }

    /// Whether `next` is the scalar right after this one in its writer's clock.
    #[must_use]
    pub fn precedes(&self, next: &Self) -> bool {
        self.writer == next.writer && self.clock + 1 == next.clock
    }
}
