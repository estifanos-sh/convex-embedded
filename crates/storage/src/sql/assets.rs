use super::core::{
    alias, all, any, delete_where, eq, expr, integer_col, lte, nullable_integer_col,
    nullable_text_col, placeholder, select_where, strict, text_col, write, CREATED_TIME,
    IDENTITY_KEY, LEASE_UNTIL, SHA256, SOURCE, STATE, UPDATED_TIME,
};
use sea_query::{Expr, ExprTrait, Index, Order as SqlOrder, Query, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

const FILES: &str = "__embedded_files";
const UPLOADS: &str = "__embedded_uploads";
const SIZE: &str = "size";
const CONTENT_TYPE: &str = "content_type";
const LOCAL_STORAGE_ID: &str = "local_storage_id";
const OWNER: &str = "owner";

static CREATE_FILES: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(FILES))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(LOCAL_STORAGE_ID))
            .col(text_col(SHA256))
            .col(integer_col(SIZE))
            .col(nullable_text_col(CONTENT_TYPE))
            .col(nullable_text_col(SOURCE))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(LOCAL_STORAGE_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_FILE: LazyLock<String> = LazyLock::new(|| {
    write(
        FILES,
        [
            IDENTITY_KEY,
            LOCAL_STORAGE_ID,
            SHA256,
            SIZE,
            CONTENT_TYPE,
            SOURCE,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        8,
        true,
    )
});
static READ_FILE: LazyLock<String> = LazyLock::new(|| {
    select_where(
        FILES,
        [
            Expr::col(alias(LOCAL_STORAGE_ID)),
            Expr::col(alias(SHA256)),
            Expr::col(alias(SIZE)),
            Expr::col(alias(CONTENT_TYPE)),
            Expr::col(alias(SOURCE)),
            Expr::col(alias(CREATED_TIME)),
            Expr::col(alias(UPDATED_TIME)),
        ],
        [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)],
    )
});
static DELETE_FILE: LazyLock<String> =
    LazyLock::new(|| delete_where(FILES, [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]));
static CLEAR_FILES: LazyLock<String> = LazyLock::new(|| delete_where(FILES, [eq(IDENTITY_KEY)]));

static CREATE_UPLOADS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(UPLOADS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(LOCAL_STORAGE_ID))
            .col(text_col(SHA256))
            .col(integer_col(SIZE))
            .col(nullable_text_col(CONTENT_TYPE))
            .col(text_col(STATE))
            .col(nullable_text_col(OWNER))
            .col(nullable_integer_col(LEASE_UNTIL))
            .col(integer_col(CREATED_TIME))
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(LOCAL_STORAGE_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static PUSH_UPLOAD: LazyLock<String> = LazyLock::new(|| {
    write(
        UPLOADS,
        [
            IDENTITY_KEY,
            LOCAL_STORAGE_ID,
            SHA256,
            SIZE,
            CONTENT_TYPE,
            STATE,
            OWNER,
            LEASE_UNTIL,
            CREATED_TIME,
            UPDATED_TIME,
        ],
        10,
        false,
    )
});
static READ_UPLOADS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    upload_select(&mut query);
    query
        .from(alias(UPLOADS))
        .cond_where(eq(IDENTITY_KEY))
        .order_by(alias(CREATED_TIME), SqlOrder::Asc)
        .order_by(alias(LOCAL_STORAGE_ID), SqlOrder::Asc);
    query.build(SqliteQueryBuilder).0
});
static HAS_UPLOADS: LazyLock<String> =
    LazyLock::new(|| select_where(UPLOADS, [Expr::cust("1")], [eq(IDENTITY_KEY)]));
static READ_UPLOAD_PENDING: LazyLock<String> =
    LazyLock::new(|| format!("SELECT COUNT(*) FROM \"{UPLOADS}\" WHERE \"{IDENTITY_KEY}\" = ?"));
static READ_UPLOAD: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    upload_select(&mut query);
    query
        .from(alias(UPLOADS))
        .cond_where(all([eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]));
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_PENDING_READ: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::select();
    upload_select(&mut query);
    let mut condition = all([eq(IDENTITY_KEY)]);
    condition = condition.add(any([
        expr(eq(STATE)),
        expr(Expr::col(alias(LEASE_UNTIL)).is_null()),
        expr(lte(LEASE_UNTIL)),
    ]));
    query
        .from(alias(UPLOADS))
        .cond_where(condition)
        .order_by(alias(CREATED_TIME), SqlOrder::Asc)
        .order_by(alias(LOCAL_STORAGE_ID), SqlOrder::Asc)
        .limit(1);
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_NEXT_CLAIMED_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    let mut condition = all([eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]);
    condition = condition.add(any([
        expr(eq(STATE)),
        expr(Expr::col(alias(LEASE_UNTIL)).is_null()),
        expr(lte(LEASE_UNTIL)),
    ]));
    query
        .table(alias(UPLOADS))
        .value(alias(STATE), placeholder())
        .value(alias(OWNER), placeholder())
        .value(alias(LEASE_UNTIL), placeholder())
        .value(alias(UPDATED_TIME), placeholder())
        .cond_where(condition);
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_CLAIMED_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(UPLOADS))
        .value(alias(LEASE_UNTIL), placeholder())
        .value(alias(UPDATED_TIME), placeholder())
        .cond_where(all([
            eq(IDENTITY_KEY),
            eq(LOCAL_STORAGE_ID),
            eq(OWNER),
            eq(STATE),
        ]));
    query.build(SqliteQueryBuilder).0
});
static UPLOAD_LEASE_PENDING_WRITE: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(UPLOADS))
        .value(alias(STATE), placeholder())
        .value(alias(OWNER), Expr::cust("NULL"))
        .value(alias(LEASE_UNTIL), Expr::cust("NULL"))
        .value(alias(UPDATED_TIME), placeholder())
        .cond_where(all([eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID), eq(OWNER)]));
    query.build(SqliteQueryBuilder).0
});
static DELETE_UPLOAD: LazyLock<String> =
    LazyLock::new(|| delete_where(UPLOADS, [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID)]));
static COMPLETE_UPLOAD: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        UPLOADS,
        [eq(IDENTITY_KEY), eq(LOCAL_STORAGE_ID), eq(OWNER), eq(STATE)],
    )
});
static CLEAR_UPLOADS: LazyLock<String> =
    LazyLock::new(|| delete_where(UPLOADS, [eq(IDENTITY_KEY)]));

pub(crate) fn create_files() -> &'static str {
    &CREATE_FILES
}

pub(crate) fn write_file() -> &'static str {
    &WRITE_FILE
}

pub(crate) fn read_file() -> &'static str {
    &READ_FILE
}

pub(crate) fn delete_file() -> &'static str {
    &DELETE_FILE
}

pub(crate) fn clear_files() -> &'static str {
    &CLEAR_FILES
}

pub(crate) fn create_uploads() -> &'static str {
    &CREATE_UPLOADS
}

pub(crate) fn write_upload() -> &'static str {
    &PUSH_UPLOAD
}

pub(crate) fn read_uploads() -> &'static str {
    &READ_UPLOADS
}

pub(crate) fn uploads_has() -> &'static str {
    &HAS_UPLOADS
}

pub(crate) fn read_upload_pending() -> &'static str {
    &READ_UPLOAD_PENDING
}

pub(crate) fn read_upload() -> &'static str {
    &READ_UPLOAD
}

pub(crate) fn upload_lease_pending_read() -> &'static str {
    &UPLOAD_LEASE_PENDING_READ
}

pub(crate) fn upload_lease_next_claimed_write() -> &'static str {
    &UPLOAD_LEASE_NEXT_CLAIMED_WRITE
}

pub(crate) fn upload_lease_claimed_write() -> &'static str {
    &UPLOAD_LEASE_CLAIMED_WRITE
}

pub(crate) fn upload_lease_pending_write() -> &'static str {
    &UPLOAD_LEASE_PENDING_WRITE
}

pub(crate) fn delete_upload() -> &'static str {
    &DELETE_UPLOAD
}

pub(crate) fn complete_upload() -> &'static str {
    &COMPLETE_UPLOAD
}

pub(crate) fn clear_uploads() -> &'static str {
    &CLEAR_UPLOADS
}

fn upload_select(query: &mut sea_query::SelectStatement) {
    query
        .expr(Expr::col(alias(LOCAL_STORAGE_ID)))
        .expr(Expr::col(alias(SHA256)))
        .expr(Expr::col(alias(SIZE)))
        .expr(Expr::col(alias(CONTENT_TYPE)))
        .expr(Expr::col(alias(STATE)))
        .expr(Expr::col(alias(OWNER)))
        .expr(Expr::col(alias(LEASE_UNTIL)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)));
}
