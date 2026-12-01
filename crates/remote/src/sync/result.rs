use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{
    value::{ConvexError, Value},
    wire::QueryId,
};
use crate::{RemoteError, RemoteResult};

/// A function's value, held as its encoding: read straight from its frame's text
/// ([`storage::json::encode`]), so a watch is answered with it as it is held and a protocol
/// answer is built from it once, never first a tree the next reader transcodes.
#[derive(Clone, PartialEq, Eq)]
pub struct Returned(::value::Shared);

impl Returned {
    /// The value its Convex JSON `text` spells.
    pub fn read(text: &str) -> RemoteResult<Self> {
        let bytes = storage::json::encode(text)
            .map_err(|error| RemoteError::protocol(&error.to_string()))?;
        #[cfg(feature = "counters")]
        super::CROSSINGS.transcode(bytes.len());
        Ok(Self(::value::Shared::new(bytes.into_boxed_slice())))
    }

    #[must_use]
    pub fn written(value: &Value) -> Self {
        Self(::value::Shared::from(value))
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    /// The encoding as the one buffer its parts share: a page's rows are read off it uncopied.
    #[must_use]
    pub const fn shared(&self) -> &::value::Shared {
        &self.0
    }

    /// The value, built as a tree.
    pub fn value(&self) -> RemoteResult<Value> {
        let value = Value::decode(self.bytes())
            .map_err(|refusal| RemoteError::protocol(&refusal.to_string()))?;
        #[cfg(feature = "counters")]
        super::CROSSINGS.transcode(self.bytes().len());
        Ok(value)
    }
}

impl std::fmt::Debug for Returned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match Value::decode(self.bytes()) {
            Ok(value) => value.fmt(f),
            Err(_) => f.write_str("an encoding"),
        }
    }
}

/// What one run of a query or mutation returned.
#[derive(Clone, PartialEq)]
pub enum FunctionResult {
    Value(Returned),
    /// A failure the deployment reports only as text, redacted in production.
    ErrorMessage(String),
    /// An application error the function threw, with its data.
    ConvexError(ConvexError),
}

impl std::fmt::Debug for FunctionResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Value(value) => f.debug_tuple("Value").field(value).finish(),
            Self::ErrorMessage(error) => f.write_str(error),
            Self::ConvexError(error) => f.debug_tuple("ConvexError").field(error).finish(),
        }
    }
}

/// One subscriber to a query: several subscribers to the same function and arguments share one
/// query on the wire.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubscriberId(pub(crate) QueryId, pub(crate) u32);

impl SubscriberId {
    /// The query on the wire this subscriber shares with every other subscriber to the same
    /// function and arguments.
    #[must_use]
    pub const fn query(self) -> QueryId {
        self.0
    }
}

impl FunctionResult {
    /// The value's encoding, as a watch or a call is answered with it; `None` for a failure.
    #[must_use]
    pub fn encoded(&self) -> Option<Vec<u8>> {
        let Self::Value(value) = self else {
            return None;
        };
        #[cfg(feature = "counters")]
        super::CROSSINGS.copy(value.bytes().len());
        Some(value.bytes().to_vec())
    }

    /// A digest of the result: two results with one digest are one result.
    fn digest(&self) -> [u8; 32] {
        let mut hash = value::Hasher::new(value::Domain::FUNCTION_RESULT);
        match self {
            Self::Value(value) => hash.fixed(&[0]).bytes(value.bytes()),
            Self::ErrorMessage(message) => hash.fixed(&[1]).fixed(message.as_bytes()),
            Self::ConvexError(error) => hash
                .fixed(&[2])
                .bytes(error.message.as_bytes())
                .value(&error.data),
        };
        hash.finish()
    }
}

/// A query's latest result with its digest, taken once as it arrives, or, once its one reader
/// has taken it up, only the digest, which still tells an unchanged answer from a new one.
#[derive(Debug)]
enum Held {
    Whole(Arc<FunctionResult>, [u8; 32]),
    Taken([u8; 32]),
}

impl Held {
    const fn digest(&self) -> &[u8; 32] {
        match self {
            Self::Whole(_, digest) | Self::Taken(digest) => digest,
        }
    }
}

/// The latest result of each subscribed query, read by subscriber, each stamped when it changed.
#[derive(Debug, Default)]
pub struct QueryResults {
    results: BTreeMap<QueryId, (u64, Held)>,
    pub(crate) subscribers: BTreeSet<SubscriberId>,
    stamps: u64,
    /// Each held result's query by its stamp, so a reader finds what changed since a stamp it
    /// kept without visiting every query.
    stamped: BTreeMap<u64, QueryId>,
}

impl QueryResults {
    #[must_use]
    pub fn get(&self, subscriber: &SubscriberId) -> Option<&FunctionResult> {
        match self.held(*subscriber)? {
            (_, Held::Whole(result, _)) => Some(&**result),
            (_, Held::Taken(_)) => None,
        }
    }

    /// The subscriber's latest result, shared with every other reader of it: one copy is held
    /// however many hand it on.
    #[must_use]
    pub fn shared(&self, subscriber: &SubscriberId) -> Option<Arc<FunctionResult>> {
        match self.held(*subscriber)? {
            (_, Held::Whole(result, _)) => Some(Arc::clone(result)),
            (_, Held::Taken(_)) => None,
        }
    }

    /// The stamp of the subscriber's latest result: a reader that kept the stamp it took up knows
    /// a new result by it, never by comparing results.
    #[must_use]
    pub fn stamp(&self, subscriber: &SubscriberId) -> Option<u64> {
        self.held(*subscriber).map(|(stamp, _)| *stamp)
    }

    pub(crate) fn holds(&self, query: QueryId) -> bool {
        self.results.contains_key(&query)
    }

    fn held(&self, subscriber: SubscriberId) -> Option<&(u64, Held)> {
        if !self.subscribers.contains(&subscriber) {
            return None;
        }
        self.results.get(&subscriber.0)
    }

    /// The newest stamp any result was given.
    #[must_use]
    pub const fn latest(&self) -> u64 {
        self.stamps
    }

    /// Each query whose held result is newer than `stamp`, in stamp order.
    pub fn since(&self, stamp: u64) -> impl Iterator<Item = QueryId> + '_ {
        self.stamped
            .range(stamp.saturating_add(1)..)
            .map(|(_, query)| *query)
    }

    pub(crate) fn after(&self, stamp: u64) -> impl Iterator<Item = (u64, QueryId)> + '_ {
        self.stamped
            .range(stamp.saturating_add(1)..)
            .map(|(stamp, query)| (*stamp, *query))
    }

    /// Holds `result` as the query's latest. A result equal to the one held keeps its stamp: a
    /// new connection's query set is answered again from scratch, and an unchanged answer is no
    /// new result.
    pub(crate) fn write(&mut self, query: QueryId, result: FunctionResult) {
        let digest = result.digest();
        if self
            .results
            .get(&query)
            .is_some_and(|(_, held)| *held.digest() == digest)
        {
            return;
        }
        self.stamps += 1;
        self.stamped.insert(self.stamps, query);
        if let Some((before, _)) = self
            .results
            .insert(query, (self.stamps, Held::Whole(Arc::new(result), digest)))
        {
            self.stamped.remove(&before);
        }
    }

    /// Keeps only the digest of the query's result, which its reader took up: the stamp stays,
    /// and the result is no longer read.
    pub(crate) fn settle(&mut self, query: QueryId) {
        if let Some((_, held)) = self.results.get_mut(&query) {
            *held = Held::Taken(*held.digest());
        }
    }

    /// Hands over the query's result while it is whole, keeping only its digest.
    pub(crate) fn lift(&mut self, query: QueryId) -> Option<FunctionResult> {
        let (_, held) = self.results.get_mut(&query)?;
        let digest = *held.digest();
        match std::mem::replace(held, Held::Taken(digest)) {
            Held::Whole(result, _) => Some(Arc::unwrap_or_clone(result)),
            Held::Taken(_) => None,
        }
    }

    /// Drops the query's result, handing it over while it is whole.
    pub(crate) fn remove(&mut self, query: QueryId) -> Option<FunctionResult> {
        let (stamp, held) = self.results.remove(&query)?;
        self.stamped.remove(&stamp);
        match held {
            Held::Whole(result, _) => Some(Arc::unwrap_or_clone(result)),
            Held::Taken(_) => None,
        }
    }
}
