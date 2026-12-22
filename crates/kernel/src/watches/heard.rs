//! docs/spec/queries/watches.yaml, Unreturned

use std::collections::BTreeSet;

use storage::RowKey;

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Default)]
pub(super) struct Filed {
    pub(super) results: Vec<u32>,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub(super) moved: BTreeSet<RowKey>,
}
