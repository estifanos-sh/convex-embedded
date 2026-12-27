//! docs/spec/storage/layout.md, Mirror

use std::sync::Arc;

use value::{DocId, TableId};

use super::{QueuedPush, RowChangeOp};

/// docs/spec/runtime/kernel.yaml, Recorded
#[derive(Debug, Clone, Default)]
pub struct Changed {
    pub tables: Vec<TableId>,
    pub rows: Vec<RunChange>,
}

/// docs/spec/runtime/kernel.yaml, Recorded
#[derive(Debug, Clone)]
pub struct RunChange {
    pub op: RowChangeOp,
    pub doc: DocId,
    pub row: Option<value::Value>,
    pub fields: Option<Vec<String>>,
}

/// docs/spec/sync/push.yaml, Sent
#[derive(Debug, Clone)]
pub struct Committed {
    pub changed: Changed,
    pub record: Arc<QueuedPush>,
}

impl FromIterator<(DocId, RowChangeOp)> for Changed {
    fn from_iter<I: IntoIterator<Item = (DocId, RowChangeOp)>>(moved: I) -> Self {
        let mut changed = Self::default();
        for (doc, op) in moved {
            if !changed.tables.contains(&doc.table) {
                changed.tables.push(doc.table);
            }
            changed.rows.push(RunChange {
                op,
                doc,
                row: None,
                fields: None,
            });
        }
        changed
    }
}

pub type CommitSeq = u64;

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
    /// docs/spec/sync/pages.yaml, Hidden
    pub hidden: std::collections::BTreeMap<value::QueryKey, super::page::Request>,
}
