use super::core::{
    alias, all, blob_col, delete_where, eq, integer_col, ne, nullable_text_col, pin_index,
    select_where, strict, text_col, write, COMMIT_SEQ, CREATED_TIME, IDENTITY_KEY, STATE,
    TABLE_NAME, UPDATED_TIME, WATERMARK,
};
use super::projections::PROJECTIONS;
use super::revisions::DIRTY_HEADS;
use sea_query::{
    ConditionalStatement, Expr, ExprTrait, Index, Order as SqlOrder, Query, SqliteQueryBuilder,
    Table,
};
use std::sync::LazyLock;

pub(super) const REPLICAS: &str = "__embedded_replicas";
const ID_MAPPINGS: &str = "__embedded_id_mappings";
pub(super) const REMOTE: &str = "__embedded_remote";
const REPLICA_ID: &str = "replica_id";
const LOCAL_ID: &str = "local_id";
const CONVEX_ID: &str = "convex_id";
const CURSOR: &str = "cursor";

/// The statements over the replication tables.
#[derive(Clone, Copy)]
pub(crate) struct Replication;

impl Replication {
    pub(crate) fn create_replicas(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(REPLICAS))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(blob_col(REPLICA_ID))
                    .primary_key(Index::create().col(alias(IDENTITY_KEY)))
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn clear_replicas(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| delete_where(REPLICAS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn read_replica(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(REPLICAS, [Expr::col(alias(REPLICA_ID))], [eq(IDENTITY_KEY)])
        });
        &SQL
    }

    pub(crate) fn read_replicas_after(self) -> &'static str {
        "SELECT identity_key, replica_id FROM __embedded_replicas WHERE identity_key > ? ORDER BY identity_key LIMIT ?"
    }

    pub(crate) fn write_replica(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| write(REPLICAS, [IDENTITY_KEY, REPLICA_ID], 2, true));
        &SQL
    }

    pub(crate) fn create_id_mappings(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(ID_MAPPINGS))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(TABLE_NAME))
                    .col(text_col(LOCAL_ID))
                    .col(nullable_text_col(CONVEX_ID))
                    .col(text_col(STATE))
                    .col(integer_col(CREATED_TIME))
                    .col(integer_col(UPDATED_TIME))
                    .primary_key(
                        Index::create()
                            .col(alias(IDENTITY_KEY))
                            .col(alias(TABLE_NAME))
                            .col(alias(LOCAL_ID)),
                    )
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn create_id_mappings_convex_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .unique()
                .if_not_exists()
                .name("ux__embedded_id_mappings__convex")
                .table(alias(ID_MAPPINGS))
                .col(alias(IDENTITY_KEY))
                .col(alias(TABLE_NAME))
                .col(alias(CONVEX_ID))
                .and_where(
                    all([
                        Expr::col(alias(CONVEX_ID)).is_not_null(),
                        Expr::col(alias(STATE)).ne("deleted"),
                    ])
                    .into(),
                )
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn write_id_mapping(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                ID_MAPPINGS,
                [
                    IDENTITY_KEY,
                    TABLE_NAME,
                    LOCAL_ID,
                    CONVEX_ID,
                    STATE,
                    CREATED_TIME,
                    UPDATED_TIME,
                ],
                7,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn read_id_mapping(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                ID_MAPPINGS,
                [
                    Expr::col(alias(TABLE_NAME)),
                    Expr::col(alias(LOCAL_ID)),
                    Expr::col(alias(CONVEX_ID)),
                    Expr::col(alias(STATE)),
                    Expr::col(alias(CREATED_TIME)),
                    Expr::col(alias(UPDATED_TIME)),
                ],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(LOCAL_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn read_id_mappings(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .expr(Expr::col(alias(TABLE_NAME)))
                .expr(Expr::col(alias(LOCAL_ID)))
                .expr(Expr::col(alias(CONVEX_ID)))
                .expr(Expr::col(alias(STATE)))
                .expr(Expr::col(alias(CREATED_TIME)))
                .expr(Expr::col(alias(UPDATED_TIME)))
                .from(alias(ID_MAPPINGS))
                .cond_where(all([eq(IDENTITY_KEY), eq(TABLE_NAME)]))
                .order_by(alias(CREATED_TIME), SqlOrder::Asc)
                .order_by(alias(LOCAL_ID), SqlOrder::Asc);
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn read_id_mapping_by_convex_id(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                ID_MAPPINGS,
                [
                    Expr::col(alias(TABLE_NAME)),
                    Expr::col(alias(LOCAL_ID)),
                    Expr::col(alias(CONVEX_ID)),
                    Expr::col(alias(STATE)),
                    Expr::col(alias(CREATED_TIME)),
                    Expr::col(alias(UPDATED_TIME)),
                ],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(CONVEX_ID), ne(STATE)],
            )
        });
        &SQL
    }

    pub(crate) fn create_id_mappings_deleted_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .if_not_exists()
                .name("ix__embedded_id_mappings__convex_deleted")
                .table(alias(ID_MAPPINGS))
                .col(alias(IDENTITY_KEY))
                .col(alias(TABLE_NAME))
                .col(alias(CONVEX_ID))
                .and_where(
                    all([
                        Expr::col(alias(CONVEX_ID)).is_not_null(),
                        Expr::col(alias(STATE)).eq("deleted"),
                    ])
                    .into(),
                )
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn read_deleted_id_mappings_by_convex_id(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            query
                .expr(Expr::col(alias(TABLE_NAME)))
                .expr(Expr::col(alias(LOCAL_ID)))
                .expr(Expr::col(alias(CONVEX_ID)))
                .expr(Expr::col(alias(STATE)))
                .expr(Expr::col(alias(CREATED_TIME)))
                .expr(Expr::col(alias(UPDATED_TIME)))
                .from(alias(ID_MAPPINGS))
                .cond_where(all([
                    eq(IDENTITY_KEY),
                    eq(TABLE_NAME),
                    eq(CONVEX_ID),
                    Expr::col(alias(CONVEX_ID)).is_not_null(),
                    Expr::cust("\"state\" = 'deleted'"),
                ]))
                .order_by(alias(CREATED_TIME), SqlOrder::Asc)
                .order_by(alias(LOCAL_ID), SqlOrder::Asc);
            pin_index(
                &query.build(SqliteQueryBuilder).0,
                ID_MAPPINGS,
                "ix__embedded_id_mappings__convex_deleted",
            )
        });
        &SQL
    }

    pub(crate) fn delete_id_mapping(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            delete_where(
                ID_MAPPINGS,
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(LOCAL_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn clear_id_mappings(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(ID_MAPPINGS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn create_remote(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(REMOTE))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(WATERMARK))
                    .col(integer_col(COMMIT_SEQ))
                    .col(nullable_text_col(CURSOR))
                    .col(integer_col(UPDATED_TIME))
                    .primary_key(
                        Index::create()
                            .col(alias(IDENTITY_KEY))
                            .col(alias(WATERMARK)),
                    )
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn read_remote_cursor(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                REMOTE,
                [Expr::col(alias(CURSOR))],
                [eq(IDENTITY_KEY), eq(WATERMARK)],
            )
        });
        &SQL
    }

    pub(crate) fn read_remote_commit_seq(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                REMOTE,
                [Expr::col(alias(COMMIT_SEQ))],
                [eq(IDENTITY_KEY), eq(WATERMARK)],
            )
        });
        &SQL
    }

    pub(crate) fn remote_progress_has(self) -> &'static str {
        "SELECT 1 FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" LIKE ? AND \"cursor\" IS NOT NULL LIMIT 1"
    }

    pub(crate) fn write_remote_cursor(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                REMOTE,
                [IDENTITY_KEY, WATERMARK, COMMIT_SEQ, CURSOR, UPDATED_TIME],
                5,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn delete_remote_cursor(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(REMOTE, [eq(IDENTITY_KEY), eq(WATERMARK)]));
        &SQL
    }

    pub(crate) fn read_remote_push_envelopes(self) -> &'static str {
        "SELECT \"watermark\", \"cursor\", \"commit_seq\" FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" >= ? AND \"watermark\" < ? AND \"cursor\" IS NOT NULL ORDER BY \"commit_seq\" ASC, \"watermark\" ASC"
    }

    pub(crate) fn read_remote_pending(self) -> &'static str {
        "SELECT COUNT(*) FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" >= ? AND \"watermark\" < ? AND \"cursor\" IS NOT NULL"
    }

    pub(crate) fn clear_remote(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| delete_where(REMOTE, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn write_id_mappings(self, count: usize) -> String {
        let values = std::iter::repeat_n("(?, ?, ?, ?, ?, ?, ?)", count)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "INSERT INTO {ID_MAPPINGS} \
             ({IDENTITY_KEY}, {TABLE_NAME}, {LOCAL_ID}, {CONVEX_ID}, {STATE}, \
              {CREATED_TIME}, {UPDATED_TIME}) VALUES {values}"
        )
    }

    pub(crate) fn remote_seed_has_state(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            format!(
                "SELECT \
                 EXISTS(SELECT 1 FROM {PROJECTIONS} WHERE identity_key = ? LIMIT 1) OR \
                 EXISTS(SELECT 1 FROM {ID_MAPPINGS} WHERE identity_key = ? LIMIT 1) OR \
                 EXISTS(SELECT 1 FROM {DIRTY_HEADS} WHERE identity_key = ? LIMIT 1)"
            )
        });
        &SQL
    }
}
