//! docs/spec/storage/layout.md, Names; docs/spec/storage/ids.md, Spelled

use crate::{Digest, Domain, Hasher, Value};

/// docs/spec/storage/layout.md, Names
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct TableId(u32);

impl TableId {
    #[must_use]
    pub const fn new(ordinal: u32) -> Self {
        Self(ordinal)
    }

    #[must_use]
    pub const fn ordinal(self) -> u32 {
        self.0
    }
}

/// docs/spec/storage/ids.md, Minted, Spelled
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum RowKey {
    Minted([u8; 16]),
    Hosted { number: u32, internal: [u8; 16] },
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct DocId {
    pub table: TableId,
    pub row: RowKey,
}

/// docs/spec/sync/pages.yaml, Held
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct QueryKey(Digest);

impl QueryKey {
    #[must_use]
    pub fn of(path: &str, args: &Value, cursor: Option<&str>) -> Self {
        let mut hash = Hasher::new(Domain::SUBSCRIPTION_KEY);
        hash.bytes(path.as_bytes()).value(args);
        if let Some(cursor) = cursor {
            hash.bytes(cursor.as_bytes());
        }
        Self(hash.finish())
    }

    #[must_use]
    pub const fn from_digest(digest: Digest) -> Self {
        Self(digest)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &Digest {
        &self.0
    }
}

/// docs/spec/sync/keys.yaml, Rooted
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RingId(Digest);

impl RingId {
    #[must_use]
    pub const fn from_digest(digest: Digest) -> Self {
        Self(digest)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &Digest {
        &self.0
    }
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Scope {
    Account(RingId),
    Audience(DocId),
}

/// docs/spec/sync/pages.yaml, Watch
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Version(i64);

impl Version {
    #[must_use]
    pub const fn new(nanos: i64) -> Self {
        Self(nanos)
    }

    #[must_use]
    pub const fn nanos(self) -> i64 {
        self.0
    }
}

/// docs/spec/storage/outbox.md, Batch
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct MutationId(Box<str>);

impl MutationId {
    #[must_use]
    pub fn new(text: impl Into<Box<str>>) -> Self {
        Self(text.into())
    }

    #[must_use]
    pub const fn text(&self) -> &str {
        &self.0
    }
}
