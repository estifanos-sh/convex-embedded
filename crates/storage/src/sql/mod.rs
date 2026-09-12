//! SeaQuery-backed SQL construction for the Turso storage driver.
//!
//! This module owns every SQL statement shape. It uses `SeaQuery` for schema/query construction,
//! then hands final `SQLite` SQL text plus explicitly ordered Turso bind values to the driver.

pub(crate) mod assets;
pub(crate) mod bootstrap;
pub(crate) mod core;
pub(crate) mod crdt_state;
pub(crate) mod documents;
pub(crate) mod ledger;
pub(crate) mod projections;
pub(crate) mod replication;
pub(crate) mod revisions;
pub(crate) mod schedules;

/// Hard ceiling on rows in one page. Mirrors `READ_CAP` in the TS.
pub const READ_CAP: usize = 32_768;

/// Page size used when `ReadSpec::page_size` is omitted. Mirrors `DEFAULT_READ_PAGE` in the TS.
pub const DEFAULT_READ_PAGE: usize = 1_024;
