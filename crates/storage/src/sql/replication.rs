use super::core::{
    alias, all, blob_col, delete_where, eq, integer_col, ne, nullable_text_col, pin_index,
    select_where, strict, text_col, write, COMMIT_SEQ, CREATED_TIME, IDENTITY_KEY, STATE,
    TABLE_NAME, UPDATED_TIME, WATERMARK,
};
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

static CREATE_REPLICAS: LazyLock<String> = LazyLock::new(|| {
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
static READ_REPLICA: LazyLock<String> =
    LazyLock::new(|| select_where(REPLICAS, [Expr::col(alias(REPLICA_ID))], [eq(IDENTITY_KEY)]));
static READ_REPLICAS_AFTER: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {IDENTITY_KEY}, {REPLICA_ID} FROM {REPLICAS} \
         WHERE {IDENTITY_KEY} > ? ORDER BY {IDENTITY_KEY} LIMIT ?"
    )
});
static WRITE_REPLICA: LazyLock<String> =
    LazyLock::new(|| write(REPLICAS, [IDENTITY_KEY, REPLICA_ID], 2, true));
static CLEAR_REPLICAS: LazyLock<String> =
    LazyLock::new(|| delete_where(REPLICAS, [eq(IDENTITY_KEY)]));

static CREATE_ID_MAPPINGS: LazyLock<String> = LazyLock::new(|| {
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
static CREATE_ID_MAPPINGS_CONVEX_INDEX: LazyLock<String> = LazyLock::new(|| {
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
static CREATE_ID_MAPPINGS_DELETED_INDEX: LazyLock<String> = LazyLock::new(|| {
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
static READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID: LazyLock<String> = LazyLock::new(|| {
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
static WRITE_ID_MAPPING: LazyLock<String> = LazyLock::new(|| {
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
static READ_ID_MAPPING: LazyLock<String> = LazyLock::new(|| {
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
static READ_ID_MAPPINGS: LazyLock<String> = LazyLock::new(|| {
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
static READ_ID_MAPPING_BY_CONVEX_ID: LazyLock<String> = LazyLock::new(|| {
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
static DELETE_ID_MAPPING: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        ID_MAPPINGS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(LOCAL_ID)],
    )
});
static CLEAR_ID_MAPPINGS: LazyLock<String> =
    LazyLock::new(|| delete_where(ID_MAPPINGS, [eq(IDENTITY_KEY)]));

static CREATE_REMOTE: LazyLock<String> = LazyLock::new(|| {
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
static READ_REMOTE_CURSOR: LazyLock<String> = LazyLock::new(|| {
    select_where(
        REMOTE,
        [Expr::col(alias(CURSOR))],
        [eq(IDENTITY_KEY), eq(WATERMARK)],
    )
});
static READ_REMOTE_COMMIT_SEQ: LazyLock<String> = LazyLock::new(|| {
    select_where(
        REMOTE,
        [Expr::col(alias(COMMIT_SEQ))],
        [eq(IDENTITY_KEY), eq(WATERMARK)],
    )
});
static REMOTE_PROGRESS_HAS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT 1 FROM \"{REMOTE}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{WATERMARK}\" LIKE ? AND \"{CURSOR}\" IS NOT NULL LIMIT 1"
    )
});
static WRITE_REMOTE_CURSOR: LazyLock<String> = LazyLock::new(|| {
    write(
        REMOTE,
        [IDENTITY_KEY, WATERMARK, COMMIT_SEQ, CURSOR, UPDATED_TIME],
        5,
        true,
    )
});
static DELETE_REMOTE_CURSOR: LazyLock<String> =
    LazyLock::new(|| delete_where(REMOTE, [eq(IDENTITY_KEY), eq(WATERMARK)]));
static READ_REMOTE_PUSH_ENVELOPES: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT \"{WATERMARK}\", \"{CURSOR}\", \"{COMMIT_SEQ}\" FROM \"{REMOTE}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{WATERMARK}\" >= ? AND \"{WATERMARK}\" < ? AND \"{CURSOR}\" IS NOT NULL ORDER BY \"{COMMIT_SEQ}\" ASC, \"{WATERMARK}\" ASC"
    )
});
static READ_REMOTE_PENDING: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT COUNT(*) FROM \"{REMOTE}\" WHERE \"{IDENTITY_KEY}\" = ? AND \"{WATERMARK}\" >= ? AND \"{WATERMARK}\" < ? AND \"{CURSOR}\" IS NOT NULL"
    )
});
static CLEAR_REMOTE: LazyLock<String> = LazyLock::new(|| delete_where(REMOTE, [eq(IDENTITY_KEY)]));

pub(crate) fn create_replicas() -> &'static str {
    &CREATE_REPLICAS
}

pub(crate) fn clear_replicas() -> &'static str {
    &CLEAR_REPLICAS
}

pub(crate) fn read_replica() -> &'static str {
    &READ_REPLICA
}

pub(crate) fn read_replicas_after() -> &'static str {
    &READ_REPLICAS_AFTER
}

pub(crate) fn write_replica() -> &'static str {
    &WRITE_REPLICA
}

pub(crate) fn create_id_mappings() -> &'static str {
    &CREATE_ID_MAPPINGS
}

pub(crate) fn create_id_mappings_convex_index() -> &'static str {
    &CREATE_ID_MAPPINGS_CONVEX_INDEX
}

pub(crate) fn write_id_mapping() -> &'static str {
    &WRITE_ID_MAPPING
}

pub(crate) fn read_id_mapping() -> &'static str {
    &READ_ID_MAPPING
}

pub(crate) fn read_id_mappings() -> &'static str {
    &READ_ID_MAPPINGS
}

pub(crate) fn read_id_mapping_by_convex_id() -> &'static str {
    &READ_ID_MAPPING_BY_CONVEX_ID
}

pub(crate) fn create_id_mappings_deleted_index() -> &'static str {
    &CREATE_ID_MAPPINGS_DELETED_INDEX
}

pub(crate) fn read_deleted_id_mappings_by_convex_id() -> &'static str {
    &READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID
}

pub(crate) fn delete_id_mapping() -> &'static str {
    &DELETE_ID_MAPPING
}

pub(crate) fn clear_id_mappings() -> &'static str {
    &CLEAR_ID_MAPPINGS
}

pub(crate) fn create_remote() -> &'static str {
    &CREATE_REMOTE
}

pub(crate) fn read_remote_cursor() -> &'static str {
    &READ_REMOTE_CURSOR
}

pub(crate) fn read_remote_commit_seq() -> &'static str {
    &READ_REMOTE_COMMIT_SEQ
}

pub(crate) fn remote_progress_has() -> &'static str {
    &REMOTE_PROGRESS_HAS
}

pub(crate) fn write_remote_cursor() -> &'static str {
    &WRITE_REMOTE_CURSOR
}

pub(crate) fn delete_remote_cursor() -> &'static str {
    &DELETE_REMOTE_CURSOR
}

pub(crate) fn read_remote_push_envelopes() -> &'static str {
    &READ_REMOTE_PUSH_ENVELOPES
}

pub(crate) fn read_remote_pending() -> &'static str {
    &READ_REMOTE_PENDING
}

pub(crate) fn clear_remote() -> &'static str {
    &CLEAR_REMOTE
}

pub(crate) fn write_id_mappings(count: usize) -> String {
    let values = std::iter::repeat_n("(?, ?, ?, ?, ?, ?, ?)", count)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {ID_MAPPINGS} \
         ({IDENTITY_KEY}, {TABLE_NAME}, {LOCAL_ID}, {CONVEX_ID}, {STATE}, \
          {CREATED_TIME}, {UPDATED_TIME}) VALUES {values}"
    )
}

pub(crate) fn remote_seed_has_state() -> &'static str {
    "SELECT \
     EXISTS(SELECT 1 FROM __embedded_projections WHERE identity_key = ? LIMIT 1) OR \
     EXISTS(SELECT 1 FROM __embedded_id_mappings WHERE identity_key = ? LIMIT 1) OR \
     EXISTS(SELECT 1 FROM __embedded_dirty_heads WHERE identity_key = ? LIMIT 1)"
}
