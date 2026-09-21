use super::core::{
    alias, any_in, blob_col, delete_where, eq, integer_col, nullable_text_col, pin_pk_autoindex,
    real_col, select_where, strict, text_col, write, ARGS, DOCUMENT_ID, IDENTITY_KEY, KEY,
    LOGICAL_CLOCK, REV_NODE_ID, REV_ROOT_ID, SERVER_BASE, SERVER_DOCUMENT_ID, TABLE_NAME,
    UPDATED_TIME,
};
use sea_query::{Expr, Index, Query, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

pub(super) const PROJECTIONS: &str = "__embedded_projections";
const MEMBERSHIPS: &str = "__embedded_memberships";
const RESULTS: &str = "__embedded_results";
const SUBSCRIPTION: &str = "subscription";
const PROJECTION_HASH: &str = "projection_hash";
const SERVER_ROW: &str = "server_row";
const CURRENT_REV_ID: &str = "current_rev_id";
const IDENTITY: &str = "identity";
const FUNCTION: &str = "function";
const SCHEMA_HASH: &str = "schemahash";
const MODULE_HASH: &str = "modulehash";
const SKELETON: &str = "skeleton";
const PATHS: &str = "paths";
const SKELETON_HASH: &str = "skeletonhash";
const CLOCK: &str = "clock";
const RANGE_LOWER: &str = "range_lower";
const RANGE_UPPER: &str = "range_upper";
const RANGE_ORDER: &str = "range_order";

/// The statements over the projections tables.
#[derive(Clone, Copy)]
pub(crate) struct Projections;

impl Projections {
    pub(crate) fn create_projections(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(PROJECTIONS))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(TABLE_NAME))
                    .col(text_col(DOCUMENT_ID))
                    .col(text_col(CURRENT_REV_ID))
                    .col(text_col(SERVER_DOCUMENT_ID))
                    .col(text_col(PROJECTION_HASH))
                    .col(nullable_text_col(REV_ROOT_ID))
                    .col(nullable_text_col(REV_NODE_ID))
                    .col(nullable_text_col(SERVER_BASE))
                    .col(nullable_text_col(SERVER_ROW))
                    .col(integer_col(UPDATED_TIME))
                    .col(real_col(LOGICAL_CLOCK))
                    .primary_key(
                        Index::create()
                            .col(alias(IDENTITY_KEY))
                            .col(alias(TABLE_NAME))
                            .col(alias(DOCUMENT_ID)),
                    )
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn create_projections_server_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .if_not_exists()
                .name("idx__embedded_projections__server")
                .table(alias(PROJECTIONS))
                .col(alias(IDENTITY_KEY))
                .col(alias(TABLE_NAME))
                .col(alias(SERVER_DOCUMENT_ID))
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn write_projection(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                PROJECTIONS,
                [
                    IDENTITY_KEY,
                    TABLE_NAME,
                    DOCUMENT_ID,
                    CURRENT_REV_ID,
                    SERVER_DOCUMENT_ID,
                    PROJECTION_HASH,
                    REV_ROOT_ID,
                    REV_NODE_ID,
                    SERVER_BASE,
                    SERVER_ROW,
                    UPDATED_TIME,
                    LOGICAL_CLOCK,
                ],
                12,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn read_projection(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            pin_pk_autoindex(
                &select_where(
                    PROJECTIONS,
                    [
                        Expr::col(alias(CURRENT_REV_ID)),
                        Expr::col(alias(SERVER_DOCUMENT_ID)),
                        Expr::col(alias(PROJECTION_HASH)),
                        Expr::col(alias(REV_ROOT_ID)),
                        Expr::col(alias(REV_NODE_ID)),
                        Expr::col(alias(SERVER_BASE)),
                        Expr::col(alias(SERVER_ROW)),
                        Expr::col(alias(UPDATED_TIME)),
                        Expr::col(alias(LOGICAL_CLOCK)),
                    ],
                    [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
                ),
                PROJECTIONS,
            )
        });
        &SQL
    }

    /// One projection clock per requested row, so a page read does not re-query the projection head
    /// once per row.
    pub(crate) fn read_page_versions(self, count: usize) -> String {
        pin_pk_autoindex(
            &select_where(
                PROJECTIONS,
                [
                    Expr::col(alias(DOCUMENT_ID)),
                    Expr::col(alias(LOGICAL_CLOCK)),
                ],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), any_in(DOCUMENT_ID, count)],
            ),
            PROJECTIONS,
        )
    }

    pub(crate) fn delete_projection_row(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            pin_pk_autoindex(
                &delete_where(
                    PROJECTIONS,
                    [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
                ),
                PROJECTIONS,
            )
        });
        &SQL
    }

    pub(crate) fn clear_projections(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(PROJECTIONS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn create_memberships(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(MEMBERSHIPS))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(SUBSCRIPTION))
                    .col(text_col(TABLE_NAME))
                    .col(text_col(SERVER_DOCUMENT_ID))
                    .col(nullable_text_col(RANGE_LOWER))
                    .col(nullable_text_col(RANGE_UPPER))
                    .col(nullable_text_col(RANGE_ORDER))
                    .primary_key(
                        Index::create()
                            .col(alias(IDENTITY_KEY))
                            .col(alias(SUBSCRIPTION))
                            .col(alias(TABLE_NAME))
                            .col(alias(SERVER_DOCUMENT_ID)),
                    )
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn create_memberships_row_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .if_not_exists()
                .name("idx__embedded_memberships__row")
                .table(alias(MEMBERSHIPS))
                .col(alias(IDENTITY_KEY))
                .col(alias(TABLE_NAME))
                .col(alias(SERVER_DOCUMENT_ID))
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn read_membership(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                MEMBERSHIPS,
                [
                    Expr::col(alias(TABLE_NAME)),
                    Expr::col(alias(SERVER_DOCUMENT_ID)),
                ],
                [eq(IDENTITY_KEY), eq(SUBSCRIPTION)],
            )
        });
        &SQL
    }

    pub(crate) fn read_result_projections(self, count: usize) -> String {
        let values = std::iter::repeat_n("?", count)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "SELECT {TABLE_NAME}, {SERVER_DOCUMENT_ID}, {DOCUMENT_ID}, \
             {CURRENT_REV_ID}, {PROJECTION_HASH}, {REV_ROOT_ID}, {REV_NODE_ID}, \
             {SERVER_BASE}, {SERVER_ROW}, {LOGICAL_CLOCK}, {UPDATED_TIME} \
             FROM {PROJECTIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? \
             AND {SERVER_DOCUMENT_ID} IN ({values}) \
             ORDER BY {SERVER_DOCUMENT_ID}"
        )
    }

    pub(crate) fn count_table_projections(self) -> &'static str {
        "SELECT COUNT(*) FROM __embedded_projections WHERE identity_key = ? AND table_name = ?"
    }

    pub(crate) fn read_table_projections(self) -> &'static str {
        "SELECT table_name, server_document_id, document_id, current_rev_id, projection_hash, rev_root_id, rev_node_id, server_base, server_row, logical_clock, updated_time_ms FROM __embedded_projections WHERE identity_key = ? AND table_name = ? ORDER BY server_document_id"
    }

    pub(crate) fn write_memberships(self, count: usize) -> String {
        let values = std::iter::repeat_n("(?, ?, ?, ?, NULL, NULL, NULL)", count)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "INSERT INTO {MEMBERSHIPS} \
             ({IDENTITY_KEY}, {SUBSCRIPTION}, {TABLE_NAME}, {SERVER_DOCUMENT_ID}, \
              {RANGE_LOWER}, {RANGE_UPPER}, {RANGE_ORDER}) VALUES {values}"
        )
    }

    pub(crate) fn read_subscriptions(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .distinct()
                .column(alias(SUBSCRIPTION))
                .from(alias(MEMBERSHIPS))
                .cond_where(eq(IDENTITY_KEY));
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn write_membership(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                MEMBERSHIPS,
                [
                    IDENTITY_KEY,
                    SUBSCRIPTION,
                    TABLE_NAME,
                    SERVER_DOCUMENT_ID,
                    RANGE_LOWER,
                    RANGE_UPPER,
                    RANGE_ORDER,
                ],
                7,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn delete_subscription_membership(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(MEMBERSHIPS, [eq(IDENTITY_KEY), eq(SUBSCRIPTION)]));
        &SQL
    }

    pub(crate) fn membership_has_row(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                MEMBERSHIPS,
                [Expr::cust("1")],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn clear_memberships(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(MEMBERSHIPS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn read_membership_subscriptions_for_row(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                MEMBERSHIPS,
                [Expr::col(alias(SUBSCRIPTION))],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn read_membership_range(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                MEMBERSHIPS,
                [
                    Expr::col(alias(RANGE_LOWER)),
                    Expr::col(alias(RANGE_UPPER)),
                    Expr::col(alias(RANGE_ORDER)),
                ],
                [eq(IDENTITY_KEY), eq(SUBSCRIPTION)],
            )
        });
        &SQL
    }

    pub(crate) fn create_results(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(RESULTS))
                    .if_not_exists()
                    .col(text_col(KEY))
                    .col(text_col(FUNCTION))
                    .col(text_col(ARGS))
                    .col(text_col(IDENTITY))
                    .col(text_col(SCHEMA_HASH))
                    .col(text_col(MODULE_HASH))
                    .col(blob_col(SKELETON))
                    .col(blob_col(PATHS))
                    .col(text_col(SKELETON_HASH))
                    .col(real_col(CLOCK))
                    .primary_key(Index::create().col(alias(KEY)))
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn write_result(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                RESULTS,
                [
                    KEY,
                    FUNCTION,
                    ARGS,
                    IDENTITY,
                    SCHEMA_HASH,
                    MODULE_HASH,
                    SKELETON,
                    PATHS,
                    SKELETON_HASH,
                    CLOCK,
                ],
                10,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn read_result(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                RESULTS,
                [
                    Expr::col(alias(FUNCTION)),
                    Expr::col(alias(ARGS)),
                    Expr::col(alias(SCHEMA_HASH)),
                    Expr::col(alias(MODULE_HASH)),
                    Expr::col(alias(SKELETON)),
                    Expr::col(alias(PATHS)),
                    Expr::col(alias(SKELETON_HASH)),
                    Expr::col(alias(CLOCK)),
                ],
                [eq(KEY)],
            )
        });
        &SQL
    }

    pub(crate) fn read_result_write_gate(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                RESULTS,
                [Expr::col(alias(SKELETON_HASH)), Expr::col(alias(PATHS))],
                [eq(KEY)],
            )
        });
        &SQL
    }

    pub(crate) fn read_result_paths(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                RESULTS,
                [Expr::col(alias(KEY)), Expr::col(alias(PATHS))],
                [eq(IDENTITY)],
            )
        });
        &SQL
    }

    pub(crate) fn result_stale_read(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                RESULTS,
                [
                    Expr::col(alias(KEY)),
                    Expr::col(alias(SCHEMA_HASH)),
                    Expr::col(alias(MODULE_HASH)),
                ],
                [eq(IDENTITY)],
            )
        });
        &SQL
    }

    pub(crate) fn delete_result(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| delete_where(RESULTS, [eq(KEY)]));
        &SQL
    }

    pub(crate) fn clear_results(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| delete_where(RESULTS, [eq(IDENTITY)]));
        &SQL
    }

    pub(crate) fn read_projection_by_server(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                PROJECTIONS,
                [Expr::col(alias(DOCUMENT_ID))],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn read_projection_head_by_server(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                PROJECTIONS,
                [
                    Expr::col(alias(DOCUMENT_ID)),
                    Expr::col(alias(CURRENT_REV_ID)),
                    Expr::col(alias(PROJECTION_HASH)),
                    Expr::col(alias(REV_ROOT_ID)),
                    Expr::col(alias(REV_NODE_ID)),
                    Expr::col(alias(SERVER_BASE)),
                    Expr::col(alias(SERVER_ROW)),
                    Expr::col(alias(UPDATED_TIME)),
                    Expr::col(alias(LOGICAL_CLOCK)),
                ],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(SERVER_DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn write_projections(self, count: usize) -> String {
        let values = std::iter::repeat_n("(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", count)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "INSERT INTO {PROJECTIONS} \
             ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {CURRENT_REV_ID}, \
              {SERVER_DOCUMENT_ID}, {PROJECTION_HASH}, {REV_ROOT_ID}, {REV_NODE_ID}, \
              {SERVER_BASE}, {SERVER_ROW}, {UPDATED_TIME}, {LOGICAL_CLOCK}) VALUES {values}"
        )
    }
}
