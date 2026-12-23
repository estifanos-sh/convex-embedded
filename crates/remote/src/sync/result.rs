use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{
    value::{ConvexError, Value},
    wire::QueryId,
};
use crate::{RemoteError, RemoteResult};

/// docs/spec/sync/link.yaml, Decoded
#[derive(Clone, PartialEq, Eq)]
pub struct Returned(::value::Shared);

impl Returned {
    /// docs/spec/sync/link.yaml, Decoded
    pub fn read(text: &str) -> RemoteResult<Self> {
        let shared = storage::json::shared(text)
            .map_err(|error| RemoteError::protocol(&error.to_string()))?;
        #[cfg(feature = "counters")]
        super::CROSSINGS.transcode(shared.bytes().len());
        Ok(Self(shared))
    }

    #[must_use]
    pub fn written(value: &Value) -> Self {
        Self(::value::Shared::from(value))
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    /// docs/spec/sync/link.yaml, Decoded
    #[must_use]
    pub const fn shared(&self) -> &::value::Shared {
        &self.0
    }

    /// docs/spec/sync/link.yaml, Decoded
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

/// docs/spec/sync/link.yaml, Decoded
#[derive(Clone, PartialEq)]
pub enum FunctionResult {
    Value(Returned),
    /// docs/spec/errors/redaction.yaml, Redacted
    ErrorMessage(String),
    /// docs/spec/errors/redaction.yaml, Data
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

/// docs/spec/sync/link.yaml, Results
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubscriberId(pub(crate) QueryId, pub(crate) u32);

impl SubscriberId {
    /// docs/spec/sync/link.yaml, Results
    #[must_use]
    pub const fn query(self) -> QueryId {
        self.0
    }
}

impl FunctionResult {
    /// docs/spec/sync/link.yaml, Decoded
    #[must_use]
    pub fn encoded(&self) -> Option<Vec<u8>> {
        let Self::Value(value) = self else {
            return None;
        };
        #[cfg(feature = "counters")]
        super::CROSSINGS.copy(value.bytes().len());
        Some(value.bytes().to_vec())
    }

    /// docs/spec/sync/link.yaml, Results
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

/// docs/spec/sync/link.yaml, Results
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

/// docs/spec/sync/link.yaml, Results
#[derive(Debug, Default)]
pub struct QueryResults {
    results: BTreeMap<QueryId, (u64, Held)>,
    pub(crate) subscribers: BTreeSet<SubscriberId>,
    stamps: u64,
    /// docs/spec/sync/link.yaml, Results
    stamped: BTreeMap<u64, QueryId>,
    /// docs/spec/sync/link.yaml, Results
    stood: BTreeSet<QueryId>,
}

impl QueryResults {
    #[must_use]
    pub fn get(&self, subscriber: &SubscriberId) -> Option<&FunctionResult> {
        match self.held(*subscriber)? {
            (_, Held::Whole(result, _)) => Some(&**result),
            (_, Held::Taken(_)) => None,
        }
    }

    /// docs/spec/sync/link.yaml, Results
    #[must_use]
    pub fn shared(&self, subscriber: &SubscriberId) -> Option<Arc<FunctionResult>> {
        match self.held(*subscriber)? {
            (_, Held::Whole(result, _)) => Some(Arc::clone(result)),
            (_, Held::Taken(_)) => None,
        }
    }

    /// docs/spec/sync/link.yaml, Results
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

    /// docs/spec/sync/link.yaml, Results
    #[must_use]
    pub const fn latest(&self) -> u64 {
        self.stamps
    }

    /// docs/spec/sync/link.yaml, Results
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

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn write(&mut self, query: QueryId, result: FunctionResult) {
        let digest = result.digest();
        if self
            .results
            .get(&query)
            .is_some_and(|(_, held)| *held.digest() == digest)
        {
            self.stands(query);
            return;
        }
        self.stood.remove(&query);
        self.stamps += 1;
        self.stamped.insert(self.stamps, query);
        if let Some((before, _)) = self
            .results
            .insert(query, (self.stamps, Held::Whole(Arc::new(result), digest)))
        {
            self.stamped.remove(&before);
        }
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn stands(&mut self, query: QueryId) {
        self.stood.insert(query);
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) const fn stood(&self) -> &BTreeSet<QueryId> {
        &self.stood
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn take_stood(&mut self) -> BTreeSet<QueryId> {
        std::mem::take(&mut self.stood)
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn settle(&mut self, query: QueryId) {
        if let Some((_, held)) = self.results.get_mut(&query) {
            *held = Held::Taken(*held.digest());
        }
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn lift(&mut self, query: QueryId) -> Option<FunctionResult> {
        let (_, held) = self.results.get_mut(&query)?;
        let digest = *held.digest();
        match std::mem::replace(held, Held::Taken(digest)) {
            Held::Whole(result, _) => Some(Arc::unwrap_or_clone(result)),
            Held::Taken(_) => None,
        }
    }

    /// docs/spec/sync/link.yaml, Results
    pub(crate) fn remove(&mut self, query: QueryId) -> Option<FunctionResult> {
        let (stamp, held) = self.results.remove(&query)?;
        self.stamped.remove(&stamp);
        self.stood.remove(&query);
        match held {
            Held::Whole(result, _) => Some(Arc::unwrap_or_clone(result)),
            Held::Taken(_) => None,
        }
    }
}
