pub(crate) mod assets;
pub(crate) mod bootstrap;
pub(crate) mod core;
pub(crate) mod merge_state;
pub(crate) mod documents;
pub(crate) mod ledger;
pub(crate) mod projections;
pub(crate) mod replication;
pub(crate) mod revisions;
pub(crate) mod schedules;

pub const READ_CAP: usize = 32_768;

pub const DEFAULT_READ_PAGE: usize = 1_024;
