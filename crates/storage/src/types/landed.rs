//! docs/spec/storage/layout.md, Mirror

use std::sync::Arc;

use value::DocId;

use super::{Changed, QueuedPush};

/// docs/spec/sync/push.yaml, Sent
#[derive(Debug, Clone)]
pub struct Committed {
    pub changed: Changed,
    pub record: Arc<QueuedPush>,
}

pub type CommitSeq = u64;

/// docs/spec/queries.yaml, Shown
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsent {
    pub first: Option<CommitSeq>,
    pub through: CommitSeq,
}

pub struct Answered<'a> {
    pub through: value::Version,
    pub live: &'a dyn Fn(value::QueryKey) -> bool,
    /// docs/spec/sync/pages.yaml, Applied
    pub refused: &'a dyn Fn(value::QueryKey) -> bool,
    /// docs/spec/sync/peers.yaml, Switched
    pub switches: &'a dyn Fn(value::QueryKey) -> bool,
}

#[derive(Debug, Clone, Default)]
pub struct Released {
    pub writes: Vec<CommitSeq>,
    pub rows: Vec<DocId>,
    pub committed: Vec<super::CommitResult>,
    pub hidden: std::collections::BTreeMap<value::QueryKey, super::page::Request>,
}
