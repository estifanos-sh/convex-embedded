use super::core::{
    alias, all, blob_col, delete_where, eq, integer_col, lte, ne, nullable_integer_col,
    nullable_text_col, placeholder, select_where, strict, text_col, write, ARGS, BYTES, COMMIT_SEQ,
    IDENTITY_KEY, KEY, NAME, SOURCE, STATUS, UPDATED_COMMIT_SEQ, WATERMARK,
};
use super::replication::REMOTE;
use super::revisions::DIRTY_HEADS;
use sea_query::{ConditionalStatement, Expr, ExprTrait, Index, Query, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

const COMMITS: &str = "__embedded_commits";
const META: &str = "__embedded_meta";
pub(crate) const META_TABLE: &str = META;
const MUTATIONS: &str = "__embedded_mutations";
const BLOBS: &str = "__embedded_blobs";
const MUTATION_ID: &str = "mutation_id";
const CHANGED_TABLES: &str = "changed_tables";
const RESULT: &str = "result";
const ERROR: &str = "error";
const VALUE: &str = "value";

static CREATE_COMMITS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(COMMITS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(integer_col(COMMIT_SEQ))
            .col(text_col(SOURCE))
            .col(nullable_text_col(MUTATION_ID))
            .col(text_col(CHANGED_TABLES))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(COMMIT_SEQ)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_COMMITS_MUTATION_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .unique()
        .if_not_exists()
        .name("ux__embedded_commits__mutation")
        .table(alias(COMMITS))
        .col(alias(IDENTITY_KEY))
        .col(alias(MUTATION_ID))
        .and_where(Expr::col(alias(MUTATION_ID)).is_not_null())
        .to_string(SqliteQueryBuilder)
});
static CREATE_META: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(META))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(KEY))
            .col(text_col(VALUE))
            .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(KEY)))
            .to_string(SqliteQueryBuilder),
    )
});
static READ_META: LazyLock<String> =
    LazyLock::new(|| select_where(META, [Expr::col(alias(VALUE))], [eq(IDENTITY_KEY), eq(KEY)]));
static WRITE_META: LazyLock<String> =
    LazyLock::new(|| write(META, [IDENTITY_KEY, KEY, VALUE], 3, true));
static WRITE_COMMIT: LazyLock<String> = LazyLock::new(|| {
    write(
        COMMITS,
        [
            IDENTITY_KEY,
            COMMIT_SEQ,
            SOURCE,
            MUTATION_ID,
            CHANGED_TABLES,
        ],
        5,
        false,
    )
});
static MAX_COMMIT_SEQ: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT MAX(seq) FROM (\
         SELECT COALESCE(MAX({COMMIT_SEQ}), 0) AS seq FROM {COMMITS} WHERE {IDENTITY_KEY} = ? \
         UNION ALL SELECT COALESCE(MAX({UPDATED_COMMIT_SEQ}), 0) AS seq FROM {DIRTY_HEADS} WHERE {IDENTITY_KEY} = ? \
         UNION ALL SELECT COALESCE(MAX({COMMIT_SEQ}), 0) AS seq FROM {MUTATIONS} WHERE {IDENTITY_KEY} = ? \
         UNION ALL SELECT COALESCE(MAX({COMMIT_SEQ}), 0) AS seq FROM {REMOTE} WHERE {IDENTITY_KEY} = ? \
         AND {WATERMARK} >= 'push_envelope:' AND {WATERMARK} < 'push_envelope;')"
    )
});
static COMMIT_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        COMMITS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(COMMIT_SEQ)],
    )
});
static DIRTY_HEAD_COMMIT_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        DIRTY_HEADS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(UPDATED_COMMIT_SEQ)],
    )
});
static MUTATION_COMMIT_EXISTS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MUTATIONS,
        [Expr::cust("1")],
        [eq(IDENTITY_KEY), eq(COMMIT_SEQ)],
    )
});
static DELETE_COMMITS: LazyLock<String> =
    LazyLock::new(|| delete_where(COMMITS, [eq(IDENTITY_KEY), lte(COMMIT_SEQ)]));
static CLEAR_COMMITS: LazyLock<String> =
    LazyLock::new(|| delete_where(COMMITS, [eq(IDENTITY_KEY)]));

static CREATE_MUTATIONS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(MUTATIONS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(MUTATION_ID))
            .col(text_col(NAME))
            .col(text_col(ARGS))
            .col(text_col(STATUS))
            .col(nullable_text_col(RESULT))
            .col(nullable_text_col(ERROR))
            .col(nullable_integer_col(COMMIT_SEQ))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(MUTATION_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_MUTATION: LazyLock<String> = LazyLock::new(|| {
    write(
        MUTATIONS,
        [IDENTITY_KEY, MUTATION_ID, NAME, ARGS, STATUS],
        5,
        false,
    )
});
static WRITE_COMMITTED_MUTATION_OK: LazyLock<String> = LazyLock::new(|| {
    write(
        MUTATIONS,
        [
            IDENTITY_KEY,
            MUTATION_ID,
            NAME,
            ARGS,
            STATUS,
            RESULT,
            COMMIT_SEQ,
        ],
        7,
        false,
    )
});
static WRITE_FAILED_MUTATION: LazyLock<String> = LazyLock::new(|| {
    write(
        MUTATIONS,
        [
            IDENTITY_KEY,
            MUTATION_ID,
            NAME,
            ARGS,
            STATUS,
            RESULT,
            ERROR,
            COMMIT_SEQ,
        ],
        8,
        false,
    )
});
static READ_MUTATION: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MUTATIONS,
        [
            Expr::col(alias(MUTATION_ID)),
            Expr::col(alias(STATUS)),
            Expr::col(alias(RESULT)),
            Expr::col(alias(ERROR)),
            Expr::col(alias(COMMIT_SEQ)),
        ],
        [eq(IDENTITY_KEY), eq(MUTATION_ID)],
    )
});
static READ_MUTATION_CALL: LazyLock<String> = LazyLock::new(|| {
    select_where(
        MUTATIONS,
        [Expr::col(alias(NAME)), Expr::col(alias(ARGS))],
        [eq(IDENTITY_KEY), eq(MUTATION_ID)],
    )
});
static FAIL_MUTATION: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(MUTATIONS))
        .value(alias(STATUS), placeholder())
        .value(alias(ERROR), placeholder())
        .value(alias(RESULT), Expr::cust("NULL"))
        .value(alias(COMMIT_SEQ), Expr::cust("NULL"))
        .cond_where(all([eq(IDENTITY_KEY), eq(MUTATION_ID), ne(STATUS)]));
    query.build(SqliteQueryBuilder).0
});
static COMMIT_MUTATION: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::update();
    query
        .table(alias(MUTATIONS))
        .value(alias(STATUS), placeholder())
        .value(alias(RESULT), placeholder())
        .value(alias(ERROR), Expr::cust("NULL"))
        .value(alias(COMMIT_SEQ), placeholder())
        .cond_where(all([eq(IDENTITY_KEY), eq(MUTATION_ID), eq(STATUS)]));
    query.build(SqliteQueryBuilder).0
});
static DELETE_MUTATIONS: LazyLock<String> = LazyLock::new(|| {
    let mut query = Query::delete();
    query.from_table(alias(MUTATIONS)).cond_where(all([
        eq(IDENTITY_KEY),
        Expr::col(alias(COMMIT_SEQ)).is_not_null(),
        lte(COMMIT_SEQ),
    ]));
    query.build(SqliteQueryBuilder).0
});
static CLEAR_MUTATIONS: LazyLock<String> =
    LazyLock::new(|| delete_where(MUTATIONS, [eq(IDENTITY_KEY)]));

static CREATE_BLOBS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(BLOBS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(KEY))
            .col(blob_col(BYTES))
            .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(KEY)))
            .to_string(SqliteQueryBuilder),
    )
});
static READ_BLOB: LazyLock<String> = LazyLock::new(|| {
    select_where(
        BLOBS,
        [Expr::col(alias(BYTES))],
        [eq(IDENTITY_KEY), eq(KEY)],
    )
});
static WRITE_BLOB: LazyLock<String> =
    LazyLock::new(|| write(BLOBS, [IDENTITY_KEY, KEY, BYTES], 3, true));
static DELETE_BLOB: LazyLock<String> =
    LazyLock::new(|| delete_where(BLOBS, [eq(IDENTITY_KEY), eq(KEY)]));
static CLEAR_BLOBS: LazyLock<String> = LazyLock::new(|| delete_where(BLOBS, [eq(IDENTITY_KEY)]));

pub(crate) fn create_commits() -> &'static str {
    &CREATE_COMMITS
}

pub(crate) fn create_commits_mutation_index() -> &'static str {
    &CREATE_COMMITS_MUTATION_INDEX
}

pub(crate) fn create_meta() -> &'static str {
    &CREATE_META
}

pub(crate) fn read_meta() -> &'static str {
    &READ_META
}

pub(crate) fn write_meta() -> &'static str {
    &WRITE_META
}

pub(crate) fn write_commit() -> &'static str {
    &WRITE_COMMIT
}

pub(crate) fn max_commit_seq() -> &'static str {
    &MAX_COMMIT_SEQ
}

pub(crate) fn commit_has() -> &'static str {
    &COMMIT_EXISTS
}

pub(crate) fn dirty_head_commit_has() -> &'static str {
    &DIRTY_HEAD_COMMIT_EXISTS
}

pub(crate) fn mutation_commit_has() -> &'static str {
    &MUTATION_COMMIT_EXISTS
}

pub(crate) fn delete_commits() -> &'static str {
    &DELETE_COMMITS
}

pub(crate) fn clear_commits() -> &'static str {
    &CLEAR_COMMITS
}

pub(crate) fn create_mutations() -> &'static str {
    &CREATE_MUTATIONS
}

pub(crate) fn write_mutation() -> &'static str {
    &WRITE_MUTATION
}

pub(crate) fn write_committed_mutation_ok() -> &'static str {
    &WRITE_COMMITTED_MUTATION_OK
}

pub(crate) fn write_failed_mutation() -> &'static str {
    &WRITE_FAILED_MUTATION
}

pub(crate) fn read_mutation() -> &'static str {
    &READ_MUTATION
}

pub(crate) fn read_mutation_call() -> &'static str {
    &READ_MUTATION_CALL
}

pub(crate) fn fail_mutation() -> &'static str {
    &FAIL_MUTATION
}

pub(crate) fn commit_mutation() -> &'static str {
    &COMMIT_MUTATION
}

pub(crate) fn delete_mutations() -> &'static str {
    &DELETE_MUTATIONS
}

pub(crate) fn clear_mutations() -> &'static str {
    &CLEAR_MUTATIONS
}

pub(crate) fn create_blobs() -> &'static str {
    &CREATE_BLOBS
}

pub(crate) fn read_blob() -> &'static str {
    &READ_BLOB
}

pub(crate) fn write_blob() -> &'static str {
    &WRITE_BLOB
}

pub(crate) fn delete_blob() -> &'static str {
    &DELETE_BLOB
}

pub(crate) fn clear_blobs() -> &'static str {
    &CLEAR_BLOBS
}
