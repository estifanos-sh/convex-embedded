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

/// A plan written by hand for a statement outside the SQL subset the log-structured engine reads
/// (`crate::kv::sql`); `crate::kv::plan` carries each out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    MaxCommitSeq,
    DirtyHeadFromProjection,
    RekeyLocalFields,
    DeleteOriginGenerationPage,
    DeleteOriginKindPage,
    DeleteUnreachablePayloadPage,
    HasUnreachablePayload,
    ReadUnresolvedPageAttempt,
}

/// A statement the store runs on either backend: its SQL, and the plan that does its work over
/// the log-structured engine.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stmt {
    pub(crate) sql: &'static str,
    #[cfg_attr(
        not(feature = "lsm"),
        expect(dead_code, reason = "the SQL backend runs the statement's SQL")
    )]
    pub(crate) plan: Plan,
}

impl Stmt {
    pub(crate) const fn new(sql: &'static str, plan: Plan) -> Self {
        Self { sql, plan }
    }
}

/// The plan of a statement built for one table or one shape of arguments.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Built {
    /// A document page: its rows, up to the limit parameter.
    Page(documents::Scan),
    /// How many documents a scan's bounds hold.
    Count(documents::Scan),
}

/// A statement built for one table or one shape of arguments.
#[derive(Clone, Debug)]
pub(crate) struct Dynamic {
    pub(crate) sql: String,
    #[cfg_attr(
        not(feature = "lsm"),
        expect(dead_code, reason = "the SQL backend runs the statement's SQL")
    )]
    pub(crate) plan: Built,
}

impl Dynamic {
    pub(crate) const fn new(sql: String, plan: Built) -> Self {
        Self { sql, plan }
    }
}

/// A statement's plan as the log-structured engine reads it.
#[cfg(feature = "lsm")]
#[derive(Clone, Copy, Debug)]
pub(crate) enum PlanRef<'a> {
    Plan(Plan),
    Built(&'a Built),
    /// SQL alone, which the engine reads.
    Raw,
}

/// What a driver runs: SQL for the SQL backend, a plan for the log-structured one.
pub(crate) trait Query {
    fn sql(&self) -> &str;
    #[cfg(feature = "lsm")]
    fn plan(&self) -> PlanRef<'_>;
}

impl Query for Stmt {
    fn sql(&self) -> &str {
        self.sql
    }

    #[cfg(feature = "lsm")]
    fn plan(&self) -> PlanRef<'_> {
        PlanRef::Plan(self.plan)
    }
}

impl Query for &Dynamic {
    fn sql(&self) -> &str {
        &self.sql
    }

    #[cfg(feature = "lsm")]
    fn plan(&self) -> PlanRef<'_> {
        PlanRef::Built(&self.plan)
    }
}

impl Query for &str {
    fn sql(&self) -> &str {
        self
    }

    #[cfg(feature = "lsm")]
    fn plan(&self) -> PlanRef<'_> {
        PlanRef::Raw
    }
}

impl Query for &String {
    fn sql(&self) -> &str {
        self
    }

    #[cfg(feature = "lsm")]
    fn plan(&self) -> PlanRef<'_> {
        PlanRef::Raw
    }
}
