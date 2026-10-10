use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::{
    value::{ConvexError, Value},
    wire::QueryId,
};

/// What one run of a query or mutation returned.
#[derive(Clone, PartialEq)]
pub enum FunctionResult {
    Value(Value),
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
pub struct SubscriberId(pub(crate) QueryId, pub(crate) usize);

impl SubscriberId {
    /// The query on the wire this subscriber shares with every other subscriber to the same
    /// function and arguments.
    #[must_use]
    pub const fn query(self) -> QueryId {
        self.0
    }
}

impl FunctionResult {
    /// A digest of the result: two results with one digest are one result.
    fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        match self {
            Self::Value(value) => {
                hash.update([0]);
                hash.update(value.encode());
            }
            Self::ErrorMessage(message) => {
                hash.update([1]);
                hash.update(message.as_bytes());
            }
            Self::ConvexError(error) => {
                hash.update([2]);
                hash.update(error.message.len().to_le_bytes());
                hash.update(error.message.as_bytes());
                hash.update(error.data.encode());
            }
        }
        hash.finalize().into()
    }
}

/// A query's latest result: whole, or, once its one reader has taken it up, only its digest,
/// which still tells an unchanged answer from a new one.
#[derive(Debug)]
enum Held {
    Whole(FunctionResult),
    Taken([u8; 32]),
}

impl Held {
    fn holds(&self, result: &FunctionResult) -> bool {
        match self {
            Self::Whole(held) => held == result,
            Self::Taken(digest) => *digest == result.digest(),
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
        match self.held(subscriber)? {
            (_, Held::Whole(result)) => Some(result),
            (_, Held::Taken(_)) => None,
        }
    }

    /// The stamp of the subscriber's latest result: a reader that kept the stamp it took up knows
    /// a new result by it, never by comparing results.
    #[must_use]
    pub fn stamp(&self, subscriber: &SubscriberId) -> Option<u64> {
        self.held(subscriber).map(|(stamp, _)| *stamp)
    }

    fn held(&self, subscriber: &SubscriberId) -> Option<&(u64, Held)> {
        if !self.subscribers.contains(subscriber) {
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

    /// Holds `result` as the query's latest. A result equal to the one held keeps its stamp: a
    /// new connection's query set is answered again from scratch, and an unchanged answer is no
    /// new result.
    pub(crate) fn write(&mut self, query: QueryId, result: FunctionResult) {
        if self
            .results
            .get(&query)
            .is_some_and(|(_, held)| held.holds(&result))
        {
            return;
        }
        self.stamps += 1;
        self.stamped.insert(self.stamps, query);
        if let Some((before, _)) = self
            .results
            .insert(query, (self.stamps, Held::Whole(result)))
        {
            self.stamped.remove(&before);
        }
    }

    /// Keeps only the digest of the query's result, which its reader took up: the stamp stays,
    /// and the result is no longer read.
    pub(crate) fn settle(&mut self, query: QueryId) {
        if let Some((_, held)) = self.results.get_mut(&query) {
            if let Held::Whole(result) = held {
                *held = Held::Taken(result.digest());
            }
        }
    }

    /// Drops the query's result, handing it over while it is whole.
    pub(crate) fn remove(&mut self, query: QueryId) -> Option<FunctionResult> {
        let (stamp, held) = self.results.remove(&query)?;
        self.stamped.remove(&stamp);
        match held {
            Held::Whole(result) => Some(result),
            Held::Taken(_) => None,
        }
    }
}
