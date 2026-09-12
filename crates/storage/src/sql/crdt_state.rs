use super::core::{
    alias, blob_col, delete_where, eq, integer_col, nullable_text_col, real_col, select_where,
    strict, text_col, write, BYTES, CREATED_TIME, DOCUMENT_ID, FRONTIER, IDENTITY_KEY, KIND,
    LOGICAL_CLOCK, SHA256, STATUS, TABLE_NAME, UPDATED_TIME,
};
use sea_query::{Asterisk, Expr, ExprTrait, Index, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

pub(super) const CRDT_MANIFEST: &str = "__embedded_crdt_manifest";
const CRDT_CHANGE_VERSIONS: &str = "__embedded_crdt_change_versions";
const CRDT_REFUSALS: &str = "__embedded_crdt_refusals";
pub(super) const CRDT_EFFECTS: &str = "__embedded_crdt_effects";
pub(super) const CRDT_CHECKPOINT: &str = "__embedded_crdt_checkpoint";
const LOCAL_FIELDS: &str = "__embedded_local_fields";
const ACTOR_ID: &str = "actor_id";
const EFFECT_ID: &str = "effect_id";
const INTENT_JSON: &str = "intent_json";
const APPEND_CURSOR: &str = "append_cursor";
const EPOCH: &str = "epoch";
const MANIFEST_VERSION: &str = "manifest_version";
const ACCEPTED_FRONTIER: &str = "accepted_frontier";
const ACCEPTED_CURSOR: &str = "accepted_cursor";
const CHECKPOINT_HASH: &str = "checkpoint_hash";
const CHECKPOINT_CURSOR: &str = "checkpoint_cursor";
const AFTER_IMAGE: &str = "after_image";
const ITEMS: &str = "items";
const ITEM_COUNT: &str = "item_count";
const ITEM_BYTES: &str = "item_bytes";
const RESET: &str = "reset";
const GROUP_ID: &str = "group_id";
const REJECTION_CODE: &str = "rejection_code";
const CAUSE_CODE: &str = "cause_code";
const CAUSE_MESSAGE: &str = "cause_message";
const FIELD: &str = "field";
const VALUE_JSON: &str = "value_json";

static CREATE_LOCAL_FIELDS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(LOCAL_FIELDS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(text_col(VALUE_JSON))
            .col(real_col(LOGICAL_CLOCK))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static READ_LOCAL_FIELDS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        LOCAL_FIELDS,
        [Expr::col(alias(FIELD)), Expr::col(alias(VALUE_JSON))],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
    )
});
static WRITE_LOCAL_FIELD: LazyLock<String> = LazyLock::new(|| {
    write(
        LOCAL_FIELDS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            VALUE_JSON,
            LOGICAL_CLOCK,
        ],
        6,
        true,
    )
});
static DELETE_LOCAL_FIELD: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        LOCAL_FIELDS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
    )
});
static DELETE_LOCAL_FIELDS_ROW: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        LOCAL_FIELDS,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
    )
});
static CLEAR_LOCAL_FIELDS: LazyLock<String> =
    LazyLock::new(|| delete_where(LOCAL_FIELDS, [eq(IDENTITY_KEY)]));
static REKEY_LOCAL_FIELDS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "INSERT OR IGNORE INTO {LOCAL_FIELDS} ({IDENTITY_KEY}, {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {VALUE_JSON}, {LOGICAL_CLOCK}) \
         SELECT {IDENTITY_KEY}, {TABLE_NAME}, ?, {FIELD}, {VALUE_JSON}, {LOGICAL_CLOCK} FROM {LOCAL_FIELDS} \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ?"
    )
});
static CREATE_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_MANIFEST))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(text_col(KIND))
            .col(integer_col(EPOCH))
            .col(integer_col(MANIFEST_VERSION))
            .col(blob_col(FRONTIER))
            .col(blob_col(ACCEPTED_FRONTIER))
            .col(text_col(ACCEPTED_CURSOR).null())
            .col(text_col(CHECKPOINT_HASH).null())
            .col(text_col(CHECKPOINT_CURSOR).null())
            .col(integer_col(UPDATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_MANIFEST,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            KIND,
            EPOCH,
            MANIFEST_VERSION,
            FRONTIER,
            ACCEPTED_FRONTIER,
            ACCEPTED_CURSOR,
            CHECKPOINT_HASH,
            CHECKPOINT_CURSOR,
            UPDATED_TIME,
        ],
        13,
        true,
    )
});
static READ_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    select_where(
        CRDT_MANIFEST,
        [
            Expr::col(alias(KIND)),
            Expr::col(alias(EPOCH)),
            Expr::col(alias(MANIFEST_VERSION)),
            Expr::col(alias(FRONTIER)),
            Expr::col(alias(ACCEPTED_FRONTIER)),
            Expr::col(alias(ACCEPTED_CURSOR)),
            Expr::col(alias(CHECKPOINT_HASH)),
            Expr::col(alias(CHECKPOINT_CURSOR)),
        ],
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
    )
});
static READ_CRDT_MANIFESTS_AFTER: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {KIND}, {EPOCH}, {MANIFEST_VERSION}, {FRONTIER}, {ACCEPTED_FRONTIER}, {ACCEPTED_CURSOR}, {CHECKPOINT_HASH}, {CHECKPOINT_CURSOR} \
         FROM {CRDT_MANIFEST} WHERE {IDENTITY_KEY} = ? AND ({TABLE_NAME} > ? OR ({TABLE_NAME} = ? AND ({DOCUMENT_ID} > ? OR ({DOCUMENT_ID} = ? AND {FIELD} > ?)))) \
         ORDER BY {TABLE_NAME}, {DOCUMENT_ID}, {FIELD} LIMIT ?"
    )
});
static DELETE_CRDT_MANIFEST: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        CRDT_MANIFEST,
        [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
    )
});
static CLEAR_CRDT_MANIFEST: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_MANIFEST, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_CHANGE_VERSIONS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_CHANGE_VERSIONS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(text_col(KIND))
            .col(integer_col(EPOCH))
            .col(integer_col(MANIFEST_VERSION))
            .col(blob_col(AFTER_IMAGE).null())
            .col(blob_col(ITEMS))
            .col(integer_col(ITEM_COUNT))
            .col(integer_col(ITEM_BYTES))
            .col(integer_col(RESET))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(MANIFEST_VERSION)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_CHANGE_VERSION: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_CHANGE_VERSIONS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            KIND,
            EPOCH,
            MANIFEST_VERSION,
            AFTER_IMAGE,
            ITEMS,
            ITEM_COUNT,
            ITEM_BYTES,
            RESET,
        ],
        12,
        false,
    )
});
static WRITE_CRDT_CHANGE_AFTER_IMAGE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "UPDATE {CRDT_CHANGE_VERSIONS} SET {AFTER_IMAGE} = ? \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {MANIFEST_VERSION} = ?"
    )
});
static READ_CRDT_CHANGE_BASELINE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT 1 FROM {CRDT_CHANGE_VERSIONS} \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? \
         AND {AFTER_IMAGE} IS NOT NULL LIMIT 1"
    )
});
static READ_CRDT_CHANGE_VERSIONS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {KIND}, {EPOCH}, {MANIFEST_VERSION}, {AFTER_IMAGE}, {ITEMS}, {ITEM_COUNT}, {ITEM_BYTES}, {RESET} \
         FROM {CRDT_CHANGE_VERSIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {MANIFEST_VERSION} >= ? \
         ORDER BY {MANIFEST_VERSION} LIMIT ?"
    )
});
static DELETE_CRDT_CHANGE_VERSIONS_BEFORE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "DELETE FROM {CRDT_CHANGE_VERSIONS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {MANIFEST_VERSION} < ?"
    )
});
static CLEAR_CRDT_CHANGE_VERSIONS: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_CHANGE_VERSIONS, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_REFUSALS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_REFUSALS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(integer_col(EPOCH))
            .col(blob_col(GROUP_ID))
            .col(text_col(EFFECT_ID))
            .col(text_col(REJECTION_CODE))
            .col(nullable_text_col(CAUSE_CODE))
            .col(text_col(CAUSE_MESSAGE))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(EPOCH))
                    .col(alias(GROUP_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_REFUSAL: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_REFUSALS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            EPOCH,
            GROUP_ID,
            EFFECT_ID,
            REJECTION_CODE,
            CAUSE_CODE,
            CAUSE_MESSAGE,
        ],
        10,
        true,
    )
});
static READ_CRDT_REFUSALS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {GROUP_ID}, {EFFECT_ID}, {REJECTION_CODE}, {CAUSE_CODE}, {CAUSE_MESSAGE} FROM {CRDT_REFUSALS} \
         WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? \
         ORDER BY {GROUP_ID} DESC"
    )
});
static COUNT_CRDT_REFUSALS: LazyLock<String> = LazyLock::new(|| {
    select_where(
        CRDT_REFUSALS,
        [Expr::col(Asterisk).count()],
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
        ],
    )
});
static DELETE_CRDT_REFUSAL: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        CRDT_REFUSALS,
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
            eq(GROUP_ID),
        ],
    )
});
static DELETE_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    delete_where(
        CRDT_EFFECTS,
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
            eq(EFFECT_ID),
        ],
    )
});
static CLEAR_CRDT_REFUSALS: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_REFUSALS, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_EFFECTS: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_EFFECTS))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(integer_col(EPOCH))
            .col(text_col(EFFECT_ID))
            .col(text_col(ACTOR_ID).null())
            .col(text_col(KIND))
            .col(text_col(SHA256))
            .col(text_col(INTENT_JSON).null())
            .col(text_col(STATUS))
            .col(text_col(APPEND_CURSOR).null())
            .col(blob_col(BYTES))
            .col(integer_col(CREATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(EPOCH))
                    .col(alias(EFFECT_ID)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static CREATE_CRDT_EFFECTS_CURSOR_INDEX: LazyLock<String> = LazyLock::new(|| {
    Index::create()
        .if_not_exists()
        .name("__embedded_crdt_effects_cursor")
        .table(alias(CRDT_EFFECTS))
        .col(alias(IDENTITY_KEY))
        .col(alias(TABLE_NAME))
        .col(alias(DOCUMENT_ID))
        .col(alias(FIELD))
        .col(alias(EPOCH))
        .col(alias(APPEND_CURSOR))
        .to_string(SqliteQueryBuilder)
});
static WRITE_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_EFFECTS,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            EPOCH,
            EFFECT_ID,
            ACTOR_ID,
            KIND,
            SHA256,
            INTENT_JSON,
            STATUS,
            APPEND_CURSOR,
            BYTES,
            CREATED_TIME,
        ],
        14,
        false,
    )
});
static READ_CRDT_EFFECTS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {EFFECT_ID}, {ACTOR_ID}, {KIND}, {SHA256}, {INTENT_JSON}, {STATUS}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? \
         AND ({CREATED_TIME} > ? OR ({CREATED_TIME} = ? AND {EFFECT_ID} > ?)) \
         ORDER BY {CREATED_TIME}, {EFFECT_ID} LIMIT ?"
    )
});
static READ_CRDT_EFFECT_BY_ID: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {EFFECT_ID}, {ACTOR_ID}, {KIND}, {SHA256}, {INTENT_JSON}, {STATUS}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {EFFECT_ID} = ?"
    )
});
static READ_CRDT_EFFECTS_AFTER_GLOBAL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH}, {EFFECT_ID}, {ACTOR_ID}, {KIND}, {SHA256}, {INTENT_JSON}, {STATUS}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND ({TABLE_NAME} > ? OR ({TABLE_NAME} = ? AND ({DOCUMENT_ID} > ? OR ({DOCUMENT_ID} = ? AND ({FIELD} > ? OR ({FIELD} = ? AND ({EPOCH} > ? OR ({EPOCH} = ? AND {EFFECT_ID} > ?)))))))) \
         ORDER BY {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH}, {EFFECT_ID} LIMIT ?"
    )
});
static HAS_CRDT_PENDING: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT 1 FROM {CRDT_EFFECTS} WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {STATUS} = 'pending' LIMIT 1"
    )
});
static SETTLE_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "UPDATE {CRDT_EFFECTS} SET {STATUS} = ?, {APPEND_CURSOR} = ? WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {EFFECT_ID} = ? AND {STATUS} = 'pending'"
    )
});
static REJECT_CRDT_EFFECT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "UPDATE {CRDT_EFFECTS} SET {STATUS} = 'rejected' WHERE {IDENTITY_KEY} = ? AND {TABLE_NAME} = ? AND {DOCUMENT_ID} = ? AND {FIELD} = ? AND {EPOCH} = ? AND {EFFECT_ID} = ? AND {STATUS} = 'pending'"
    )
});
static CLEAR_CRDT_EFFECTS: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_EFFECTS, [eq(IDENTITY_KEY)]));

static CREATE_CRDT_CHECKPOINT: LazyLock<String> = LazyLock::new(|| {
    strict(
        &Table::create()
            .table(alias(CRDT_CHECKPOINT))
            .if_not_exists()
            .col(text_col(IDENTITY_KEY))
            .col(text_col(TABLE_NAME))
            .col(text_col(DOCUMENT_ID))
            .col(text_col(FIELD))
            .col(integer_col(EPOCH))
            .col(text_col(KIND))
            .col(text_col(SHA256))
            .col(text_col(APPEND_CURSOR).null())
            .col(blob_col(BYTES))
            .col(integer_col(CREATED_TIME))
            .primary_key(
                Index::create()
                    .col(alias(IDENTITY_KEY))
                    .col(alias(TABLE_NAME))
                    .col(alias(DOCUMENT_ID))
                    .col(alias(FIELD))
                    .col(alias(EPOCH)),
            )
            .to_string(SqliteQueryBuilder),
    )
});
static WRITE_CRDT_CHECKPOINT: LazyLock<String> = LazyLock::new(|| {
    write(
        CRDT_CHECKPOINT,
        [
            IDENTITY_KEY,
            TABLE_NAME,
            DOCUMENT_ID,
            FIELD,
            EPOCH,
            KIND,
            SHA256,
            APPEND_CURSOR,
            BYTES,
            CREATED_TIME,
        ],
        10,
        true,
    )
});
static READ_CRDT_CHECKPOINT: LazyLock<String> = LazyLock::new(|| {
    select_where(
        CRDT_CHECKPOINT,
        [
            Expr::col(alias(KIND)),
            Expr::col(alias(SHA256)),
            Expr::col(alias(APPEND_CURSOR)),
            Expr::col(alias(BYTES)),
            Expr::col(alias(CREATED_TIME)),
        ],
        [
            eq(IDENTITY_KEY),
            eq(TABLE_NAME),
            eq(DOCUMENT_ID),
            eq(FIELD),
            eq(EPOCH),
        ],
    )
});
static READ_CRDT_CHECKPOINTS_AFTER: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH}, {KIND}, {SHA256}, {APPEND_CURSOR}, {BYTES}, {CREATED_TIME} \
         FROM {CRDT_CHECKPOINT} WHERE {IDENTITY_KEY} = ? AND ({TABLE_NAME} > ? OR ({TABLE_NAME} = ? AND ({DOCUMENT_ID} > ? OR ({DOCUMENT_ID} = ? AND ({FIELD} > ? OR ({FIELD} = ? AND {EPOCH} > ?)))))) \
         ORDER BY {TABLE_NAME}, {DOCUMENT_ID}, {FIELD}, {EPOCH} LIMIT ?"
    )
});
static CLEAR_CRDT_CHECKPOINT: LazyLock<String> =
    LazyLock::new(|| delete_where(CRDT_CHECKPOINT, [eq(IDENTITY_KEY)]));

pub(crate) fn create_crdt_manifest() -> &'static str {
    &CREATE_CRDT_MANIFEST
}

pub(crate) fn create_crdt_change_versions() -> &'static str {
    &CREATE_CRDT_CHANGE_VERSIONS
}

pub(crate) fn create_crdt_refusals() -> &'static str {
    &CREATE_CRDT_REFUSALS
}

pub(crate) fn create_crdt_effects() -> &'static str {
    &CREATE_CRDT_EFFECTS
}

pub(crate) fn create_crdt_effects_cursor_index() -> &'static str {
    &CREATE_CRDT_EFFECTS_CURSOR_INDEX
}

pub(crate) fn create_crdt_checkpoint() -> &'static str {
    &CREATE_CRDT_CHECKPOINT
}

pub(crate) fn write_crdt_manifest() -> &'static str {
    &WRITE_CRDT_MANIFEST
}

pub(crate) fn read_crdt_manifest() -> &'static str {
    &READ_CRDT_MANIFEST
}

pub(crate) fn read_crdt_manifests_after() -> &'static str {
    &READ_CRDT_MANIFESTS_AFTER
}

pub(crate) fn delete_crdt_manifest() -> &'static str {
    &DELETE_CRDT_MANIFEST
}

pub(crate) fn clear_crdt_manifest() -> &'static str {
    &CLEAR_CRDT_MANIFEST
}

pub(crate) fn write_crdt_change_version() -> &'static str {
    &WRITE_CRDT_CHANGE_VERSION
}

pub(crate) fn write_crdt_change_after_image() -> &'static str {
    &WRITE_CRDT_CHANGE_AFTER_IMAGE
}

pub(crate) fn read_crdt_change_baseline() -> &'static str {
    &READ_CRDT_CHANGE_BASELINE
}

pub(crate) fn read_crdt_change_versions() -> &'static str {
    &READ_CRDT_CHANGE_VERSIONS
}

pub(crate) fn delete_crdt_change_versions_before() -> &'static str {
    &DELETE_CRDT_CHANGE_VERSIONS_BEFORE
}

pub(crate) fn clear_crdt_change_versions() -> &'static str {
    &CLEAR_CRDT_CHANGE_VERSIONS
}

pub(crate) fn write_crdt_refusal() -> &'static str {
    &WRITE_CRDT_REFUSAL
}

pub(crate) fn read_crdt_refusals() -> &'static str {
    &READ_CRDT_REFUSALS
}

pub(crate) fn count_crdt_refusals() -> &'static str {
    &COUNT_CRDT_REFUSALS
}

pub(crate) fn delete_crdt_refusal() -> &'static str {
    &DELETE_CRDT_REFUSAL
}

pub(crate) fn delete_crdt_effect() -> &'static str {
    &DELETE_CRDT_EFFECT
}

pub(crate) fn clear_crdt_refusals() -> &'static str {
    &CLEAR_CRDT_REFUSALS
}

pub(crate) fn write_crdt_effect() -> &'static str {
    &WRITE_CRDT_EFFECT
}

pub(crate) fn read_crdt_effects() -> &'static str {
    &READ_CRDT_EFFECTS
}

pub(crate) fn read_crdt_effect_by_id() -> &'static str {
    &READ_CRDT_EFFECT_BY_ID
}

pub(crate) fn read_crdt_effects_after_global() -> &'static str {
    &READ_CRDT_EFFECTS_AFTER_GLOBAL
}

pub(crate) fn has_crdt_pending() -> &'static str {
    &HAS_CRDT_PENDING
}

pub(crate) fn settle_crdt_effect() -> &'static str {
    &SETTLE_CRDT_EFFECT
}

pub(crate) fn reject_crdt_effect() -> &'static str {
    &REJECT_CRDT_EFFECT
}

pub(crate) fn clear_crdt_effects() -> &'static str {
    &CLEAR_CRDT_EFFECTS
}

pub(crate) fn write_crdt_checkpoint() -> &'static str {
    &WRITE_CRDT_CHECKPOINT
}

pub(crate) fn read_crdt_checkpoint() -> &'static str {
    &READ_CRDT_CHECKPOINT
}

pub(crate) fn read_crdt_checkpoints_after() -> &'static str {
    &READ_CRDT_CHECKPOINTS_AFTER
}

pub(crate) fn clear_crdt_checkpoint() -> &'static str {
    &CLEAR_CRDT_CHECKPOINT
}

pub(crate) fn create_local_fields() -> &'static str {
    &CREATE_LOCAL_FIELDS
}

pub(crate) fn read_local_fields() -> &'static str {
    &READ_LOCAL_FIELDS
}

pub(crate) fn write_local_field() -> &'static str {
    &WRITE_LOCAL_FIELD
}

pub(crate) fn delete_local_field() -> &'static str {
    &DELETE_LOCAL_FIELD
}

pub(crate) fn delete_local_fields_row() -> &'static str {
    &DELETE_LOCAL_FIELDS_ROW
}

pub(crate) fn clear_local_fields() -> &'static str {
    &CLEAR_LOCAL_FIELDS
}

pub(crate) fn rekey_local_fields() -> &'static str {
    &REKEY_LOCAL_FIELDS
}
