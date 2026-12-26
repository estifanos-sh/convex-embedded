//! docs/spec/fields/log.yaml

use sequence::Writer;

#[derive(Default)]
pub(super) struct Filed {
    pub(super) moved: bool,
    pub(super) stalled: bool,
    pub(super) answered: bool,
}

pub(super) enum Debtor {
    Current(u64),
    Retired(Writer),
}

/// docs/spec/storage/layout.md, Documents
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::store) enum Stored {
    Maybe,
    Never,
}
