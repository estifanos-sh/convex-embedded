pub(crate) mod assets;
pub(crate) mod bootstrap;
pub(crate) mod documents;
pub(crate) mod ledger;
pub(crate) mod merge_state;
pub(crate) mod projections;
pub(crate) mod replication;
pub(crate) mod revisions;
pub(crate) mod schedules;

pub(crate) const READ_CAP: usize = 32_768;

pub(crate) const DEFAULT_READ_PAGE: usize = 1_024;

/// A page size as the SQL `LIMIT` it binds to.
pub(crate) fn page_limit(page_size: usize) -> Result<i64, crate::error::StorageError> {
    i64::try_from(page_size).map_err(|_| {
        crate::error::StorageError::Unsatisfiable(
            "page size exceeds the SQL limit range".to_owned(),
        )
    })
}

/// `unit` repeated `count` times as one comma-separated list. Callers chunk their value list so
/// the statement never exceeds the engine's variable limit.
fn values(unit: &str, count: usize) -> String {
    std::iter::repeat_n(unit, count)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(feature = "testkit")]
pub mod testkit;
