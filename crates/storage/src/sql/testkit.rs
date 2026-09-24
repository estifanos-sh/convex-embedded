//! The statements the crate's plan tests prepare, under the paths the store reads them from.

pub mod bootstrap {
    use std::borrow::Cow;

    #[must_use]
    pub fn generation_sql(input: &str, generation: i64) -> Cow<'_, str> {
        crate::sql::bootstrap::generation_sql(input, generation)
    }
}

pub mod documents {
    use crate::error::StorageError;
    use crate::{CountSpec, TableDef};

    pub struct ReadPlan {
        pub sql: String,
    }

    #[must_use]
    pub fn read_doc(table: &str) -> String {
        crate::sql::documents::read_doc(table)
    }

    #[must_use]
    pub fn delete_doc(table: &str) -> String {
        crate::sql::documents::delete_doc(table)
    }

    pub fn compile_count(spec: &CountSpec, table: &TableDef) -> Result<ReadPlan, StorageError> {
        crate::sql::documents::compile_count(spec, table).map(|plan| ReadPlan { sql: plan.sql })
    }
}

pub mod projections {
    use crate::sql::projections as sql;

    pub const READ_PROJECTION: &str = sql::READ_PROJECTION;
    pub const DELETE_PROJECTION_ROW: &str = sql::DELETE_PROJECTION_ROW;
    pub const READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW: &str =
        sql::READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW;
    pub const READ_PROJECTION_HEAD_BY_SERVER: &str = sql::READ_PROJECTION_HEAD_BY_SERVER;
}

pub mod replication {
    use crate::sql::replication as sql;

    pub const READ_ID_MAPPING_BY_CONVEX_ID: &str = sql::READ_ID_MAPPING_BY_CONVEX_ID;
    pub const READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID: &str =
        sql::READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID;
}

pub mod schedules {
    pub const READ_SCHEDULES: &str = crate::sql::schedules::READ_SCHEDULES;
}

pub mod merge_state {
    pub const COUNT_EXPIRED: &str = crate::sql::merge_state::COUNT_EXPIRED;
}
