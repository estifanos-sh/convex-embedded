pub(crate) mod assets;

/// A page size as the SQL `LIMIT` it binds to.
pub(crate) fn page_limit(page_size: usize) -> Result<i64, crate::error::StorageError> {
    i64::try_from(page_size).map_err(|_| {
        crate::error::StorageError::Unsatisfiable(
            "page size exceeds the SQL limit range".to_owned(),
        )
    })
}
pub(crate) mod bootstrap;
pub(crate) mod core;
pub(crate) mod documents;
pub(crate) mod ledger;
pub(crate) mod merge_state;
pub(crate) mod projections;
pub(crate) mod replication;
pub(crate) mod revisions;
pub(crate) mod schedules;

pub const READ_CAP: usize = 32_768;

pub const DEFAULT_READ_PAGE: usize = 1_024;

/// The store's SQL, one receiver per table group.
#[derive(Clone, Copy)]
pub(crate) struct Sql;

impl Sql {
    pub(crate) const fn assets(self) -> assets::Assets {
        assets::Assets
    }

    pub(crate) const fn ledger(self) -> ledger::Ledger {
        ledger::Ledger
    }

    pub(crate) const fn merge_state(self) -> merge_state::MergeState {
        merge_state::MergeState
    }

    pub(crate) const fn projections(self) -> projections::Projections {
        projections::Projections
    }

    pub(crate) const fn replication(self) -> replication::Replication {
        replication::Replication
    }

    pub(crate) const fn revisions(self) -> revisions::Revisions {
        revisions::Revisions
    }

    pub(crate) const fn schedules(self) -> schedules::Schedules {
        schedules::Schedules
    }

    pub(crate) const fn documents(self) -> documents::Documents {
        documents::Documents
    }
}
