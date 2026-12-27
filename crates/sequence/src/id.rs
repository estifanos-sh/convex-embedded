//! docs/spec/fields/ids.yaml, Writer, Owner, Counter

use value::{Domain, Hasher};

pub const WRITER: usize = 17;
/// docs/spec/fields/ids.yaml, Writer
const REPLICA: u8 = 0x03;
/// docs/spec/fields/ids.yaml, Writer
const DEPLOYMENT: u8 = 0x02;
/// docs/spec/runtime/limits/fields.yaml, Counter
pub const SAFE: u64 = (1 << 53) - 1;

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
}
