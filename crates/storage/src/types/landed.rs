//! docs/spec/storage/layout.md, Mirror

use std::sync::Arc;

use value::{DocId, TableId};

use super::{QueuedPush, ResultEntry, RowChangeOp};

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

/// docs/spec/sync/pages.yaml, Watch
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub entry: ResultEntry,
    pub documents: Vec<value::Object>,
}

/// docs/spec/sync/pages.yaml, Watch
#[derive(Debug, Clone)]
pub struct Landed {
    pub changed: Changed,
    pub answer: Arc<Answer>,
    pub at: i64,
}
