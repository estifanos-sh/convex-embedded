use super::core::{
    alias, all, blob_col, delete_where, eq, integer_col, nullable_text_col, real_col, select_where,
    strict, text_col, write, CREATED_TIME, DOCUMENT_ID, FRONTIER, IDENTITY_KEY, LOGICAL_CLOCK,
    REV_NODE_ID, REV_ROOT_ID, SERVER_BASE, SERVER_DOCUMENT_ID, STATUS, TABLE_NAME,
    UPDATED_COMMIT_SEQ, UPDATED_TIME,
};
use super::projections::PROJECTIONS;
use sea_query::{Expr, Index, Order as SqlOrder, Query, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

const REVS: &str = "__embedded_revs";
pub(super) const DIRTY_HEADS: &str = "__embedded_dirty_heads";
const REV_ID: &str = "rev_id";
const SNAPSHOT: &str = "snapshot";
const BASE_PROJECTION_HASH: &str = "base_projection_hash";
const SERVER_REV_ID: &str = "server_rev_id";
const BASE_ROOT_ID: &str = "base_root_id";
const BASE_NODE_ID: &str = "base_node_id";
const OPERATION: &str = "operation";
const PARENT: &str = "parent";
const FIRST_COMMIT_SEQ: &str = "first_commit_seq";

/// The statements over the revisions tables.
#[derive(Clone, Copy)]
pub(crate) struct Revisions;

impl Revisions {
    pub(crate) fn create_revs(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(REVS))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(TABLE_NAME))
                    .col(text_col(DOCUMENT_ID))
                    .col(text_col(REV_ID))
                    .col(blob_col(SNAPSHOT))
                    .col(blob_col(FRONTIER))
                    .col(text_col(STATUS))
                    .col(nullable_text_col(PARENT))
                    .col(nullable_text_col(SERVER_REV_ID))
                    .col(nullable_text_col(REV_ROOT_ID))
                    .col(nullable_text_col(REV_NODE_ID))
                    .col(nullable_text_col(BASE_ROOT_ID))
                    .col(nullable_text_col(BASE_NODE_ID))
                    .col(integer_col(CREATED_TIME))
                    .col(integer_col(UPDATED_TIME))
                    .primary_key(
                        Index::create()
                            .col(alias(IDENTITY_KEY))
                            .col(alias(TABLE_NAME))
                            .col(alias(DOCUMENT_ID))
                            .col(alias(REV_ID)),
                    )
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn create_dirty_heads(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(DIRTY_HEADS))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(TABLE_NAME))
                    .col(text_col(DOCUMENT_ID))
                    .col(text_col(OPERATION))
                    .col(integer_col(FIRST_COMMIT_SEQ))
                    .col(integer_col(UPDATED_COMMIT_SEQ))
                    .col(integer_col(CREATED_TIME))
                    .col(integer_col(UPDATED_TIME))
                    .col(nullable_text_col(SERVER_DOCUMENT_ID))
                    .col(nullable_text_col(BASE_PROJECTION_HASH))
                    .col(nullable_text_col(BASE_ROOT_ID))
                    .col(nullable_text_col(BASE_NODE_ID))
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

    pub(crate) fn create_dirty_heads_seq_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .if_not_exists()
                .name("ix__embedded_dirty_heads__seq")
                .table(alias(DIRTY_HEADS))
                .col(alias(IDENTITY_KEY))
                .col(alias(UPDATED_COMMIT_SEQ))
                .col(alias(TABLE_NAME))
                .col(alias(DOCUMENT_ID))
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn write_dirty_head_from_projection(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            format!(
            "INSERT INTO {DIRTY_HEADS} \
             ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {OPERATION}, {FIRST_COMMIT_SEQ}, \
              {UPDATED_COMMIT_SEQ}, {CREATED_TIME}, {UPDATED_TIME}, {SERVER_DOCUMENT_ID}, \
              {BASE_PROJECTION_HASH}, {BASE_ROOT_ID}, {BASE_NODE_ID}, {LOGICAL_CLOCK}) \
             SELECT ?, ?, ?, ?, ?, ?, ?, ?, \
              projection.{SERVER_DOCUMENT_ID}, projection.{SERVER_BASE}, projection.{REV_ROOT_ID}, projection.{REV_NODE_ID}, ? \
             FROM (SELECT 1) \
             LEFT JOIN ( \
              SELECT {SERVER_DOCUMENT_ID}, {SERVER_BASE}, {REV_ROOT_ID}, {REV_NODE_ID} \
              FROM {PROJECTIONS} \
              WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? \
             ) AS projection ON 1 = 1 \
             WHERE 1 = 1 \
             ON CONFLICT({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}) DO UPDATE SET \
             {OPERATION} = excluded.{OPERATION}, \
             {UPDATED_COMMIT_SEQ} = excluded.{UPDATED_COMMIT_SEQ}, \
             {UPDATED_TIME} = excluded.{UPDATED_TIME}, \
             {SERVER_DOCUMENT_ID} = excluded.{SERVER_DOCUMENT_ID}, \
             {BASE_PROJECTION_HASH} = excluded.{BASE_PROJECTION_HASH}, \
             {BASE_ROOT_ID} = excluded.{BASE_ROOT_ID}, \
             {BASE_NODE_ID} = excluded.{BASE_NODE_ID}, \
             {LOGICAL_CLOCK} = excluded.{LOGICAL_CLOCK}"
        )
        });
        &SQL
    }

    pub(crate) fn write_dirty_head_fresh(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            format!(
                "INSERT INTO {DIRTY_HEADS} \
             ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {OPERATION}, {FIRST_COMMIT_SEQ}, \
              {UPDATED_COMMIT_SEQ}, {CREATED_TIME}, {UPDATED_TIME}, {LOGICAL_CLOCK}) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}) DO UPDATE SET \
             {OPERATION} = excluded.{OPERATION}, \
             {UPDATED_COMMIT_SEQ} = excluded.{UPDATED_COMMIT_SEQ}, \
             {UPDATED_TIME} = excluded.{UPDATED_TIME}, \
             {LOGICAL_CLOCK} = excluded.{LOGICAL_CLOCK}"
            )
        });
        &SQL
    }

    pub(crate) fn read_dirty_heads(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .expr(Expr::col(alias(TABLE_NAME)))
                .expr(Expr::col(alias(DOCUMENT_ID)))
                .expr(Expr::col(alias(OPERATION)))
                .expr(Expr::col(alias(FIRST_COMMIT_SEQ)))
                .expr(Expr::col(alias(UPDATED_COMMIT_SEQ)))
                .expr(Expr::col(alias(CREATED_TIME)))
                .expr(Expr::col(alias(UPDATED_TIME)))
                .expr(Expr::col(alias(SERVER_DOCUMENT_ID)))
                .expr(Expr::col(alias(BASE_PROJECTION_HASH)))
                .expr(Expr::col(alias(BASE_ROOT_ID)))
                .expr(Expr::col(alias(BASE_NODE_ID)))
                .expr(Expr::col(alias(LOGICAL_CLOCK)))
                .from(alias(DIRTY_HEADS))
                .cond_where(eq(IDENTITY_KEY))
                .order_by(alias(UPDATED_COMMIT_SEQ), SqlOrder::Asc)
                .order_by(alias(TABLE_NAME), SqlOrder::Asc)
                .order_by(alias(DOCUMENT_ID), SqlOrder::Asc);
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn read_dirty_head(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .expr(Expr::col(alias(TABLE_NAME)))
                .expr(Expr::col(alias(DOCUMENT_ID)))
                .expr(Expr::col(alias(OPERATION)))
                .expr(Expr::col(alias(FIRST_COMMIT_SEQ)))
                .expr(Expr::col(alias(UPDATED_COMMIT_SEQ)))
                .expr(Expr::col(alias(CREATED_TIME)))
                .expr(Expr::col(alias(UPDATED_TIME)))
                .expr(Expr::col(alias(SERVER_DOCUMENT_ID)))
                .expr(Expr::col(alias(BASE_PROJECTION_HASH)))
                .expr(Expr::col(alias(BASE_ROOT_ID)))
                .expr(Expr::col(alias(BASE_NODE_ID)))
                .expr(Expr::col(alias(LOGICAL_CLOCK)))
                .from(alias(DIRTY_HEADS))
                .cond_where(eq(IDENTITY_KEY))
                .cond_where(eq(TABLE_NAME))
                .cond_where(eq(DOCUMENT_ID));
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn dirty_head_has(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                DIRTY_HEADS,
                [Expr::cust("1")],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn dirty_heads_has(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| select_where(DIRTY_HEADS, [Expr::cust("1")], [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn delete_dirty_head(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            delete_where(
                DIRTY_HEADS,
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn clear_dirty_heads(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(DIRTY_HEADS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn write_rev(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                REVS,
                [
                    IDENTITY_KEY,
                    TABLE_NAME,
                    DOCUMENT_ID,
                    REV_ID,
                    SNAPSHOT,
                    FRONTIER,
                    STATUS,
                    PARENT,
                    SERVER_REV_ID,
                    REV_ROOT_ID,
                    REV_NODE_ID,
                    BASE_ROOT_ID,
                    BASE_NODE_ID,
                    CREATED_TIME,
                    UPDATED_TIME,
                ],
                15,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn read_rev(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                REVS,
                [
                    Expr::col(alias(TABLE_NAME)),
                    Expr::col(alias(DOCUMENT_ID)),
                    Expr::col(alias(REV_ID)),
                    Expr::col(alias(SNAPSHOT)),
                    Expr::col(alias(FRONTIER)),
                    Expr::col(alias(STATUS)),
                    Expr::col(alias(PARENT)),
                    Expr::col(alias(SERVER_REV_ID)),
                    Expr::col(alias(REV_ROOT_ID)),
                    Expr::col(alias(REV_NODE_ID)),
                    Expr::col(alias(BASE_ROOT_ID)),
                    Expr::col(alias(BASE_NODE_ID)),
                    Expr::col(alias(UPDATED_TIME)),
                ],
                [
                    eq(IDENTITY_KEY),
                    eq(TABLE_NAME),
                    eq(DOCUMENT_ID),
                    eq(REV_ID),
                ],
            )
        });
        &SQL
    }

    #[cfg(any(debug_assertions, test, feature = "testkit"))]
    pub(crate) fn read_rev_frontiers(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .expr(Expr::col(alias(TABLE_NAME)))
                .expr(Expr::col(alias(DOCUMENT_ID)))
                .expr(Expr::col(alias(REV_ID)))
                .expr(Expr::col(alias(FRONTIER)))
                .from(alias(REVS))
                .cond_where(eq(IDENTITY_KEY))
                .order_by(alias(TABLE_NAME), SqlOrder::Asc)
                .order_by(alias(DOCUMENT_ID), SqlOrder::Asc)
                .order_by(alias(REV_ID), SqlOrder::Asc);
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn read_document_revs(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .expr(Expr::col(alias(REV_ID)))
                .expr(Expr::col(alias(SNAPSHOT)))
                .expr(Expr::col(alias(FRONTIER)))
                .expr(Expr::col(alias(STATUS)))
                .expr(Expr::col(alias(PARENT)))
                .expr(Expr::col(alias(SERVER_REV_ID)))
                .expr(Expr::col(alias(REV_ROOT_ID)))
                .expr(Expr::col(alias(REV_NODE_ID)))
                .expr(Expr::col(alias(BASE_ROOT_ID)))
                .expr(Expr::col(alias(BASE_NODE_ID)))
                .expr(Expr::col(alias(UPDATED_TIME)))
                .from(alias(REVS))
                .cond_where(all([eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)]))
                .order_by(alias(UPDATED_TIME), SqlOrder::Desc)
                .order_by(alias(REV_ID), SqlOrder::Desc);
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn delete_rev(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            delete_where(
                REVS,
                [
                    eq(IDENTITY_KEY),
                    eq(TABLE_NAME),
                    eq(DOCUMENT_ID),
                    eq(REV_ID),
                ],
            )
        });
        &SQL
    }

    pub(crate) fn clear_revs(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| delete_where(REVS, [eq(IDENTITY_KEY)]));
        &SQL
    }
}
