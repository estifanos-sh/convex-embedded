use std::collections::{BTreeMap, BTreeSet};

use super::{
    value::{ConvexError, Value},
    wire::QueryId,
};

/// What one run of a query or mutation returned.
#[derive(Clone, PartialEq, Eq)]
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

/// The latest result of each subscribed query, read by subscriber.
#[derive(Debug, Default)]
pub struct QueryResults {
    pub(crate) results: BTreeMap<QueryId, FunctionResult>,
    pub(crate) subscribers: BTreeSet<SubscriberId>,
}

impl QueryResults {
    #[must_use]
    pub fn get(&self, subscriber: &SubscriberId) -> Option<&FunctionResult> {
        if !self.subscribers.contains(subscriber) {
            return None;
        }
        self.results.get(&subscriber.0)
    }
}
