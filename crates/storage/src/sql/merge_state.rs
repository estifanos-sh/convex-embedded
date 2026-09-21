use super::core::{
    alias, any_in, blob_col, delete_where, eq, integer_col, real_col, select_where, strict,
    text_col, write, BYTES, CREATED_TIME, DOCUMENT_ID, FRONTIER, IDENTITY_KEY, KIND, LOGICAL_CLOCK,
    SHA256, STATUS, TABLE_NAME, UPDATED_TIME,
};
use sea_query::{Expr, Index, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

pub(super) const MERGE_MANIFEST: &str = "__embedded_merge_manifest";
const MERGE_CHANGE_VERSIONS: &str = "__embedded_merge_change_versions";
pub(super) const MERGE_EFFECTS: &str = "__embedded_merge_effects";
pub(super) const MERGE_CHECKPOINT: &str = "__embedded_merge_checkpoint";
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
const HELD: &str = "held";
const AFTER_IMAGE: &str = "after_image";
const ITEMS: &str = "items";
const ITEM_COUNT: &str = "item_count";
const ITEM_BYTES: &str = "item_bytes";
const RESET: &str = "reset";
const FIELD: &str = "field";
const VALUE_JSON: &str = "value_json";

/// The statements over the merge state tables.
#[derive(Clone, Copy)]
pub(crate) struct MergeState;

impl MergeState {
    pub(crate) fn create_manifest(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(MERGE_MANIFEST))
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
                    .col(integer_col(HELD))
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
        &SQL
    }

    pub(crate) fn create_change_versions(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(MERGE_CHANGE_VERSIONS))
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
        &SQL
    }

    pub(crate) fn create_effects(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(MERGE_EFFECTS))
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
        &SQL
    }

    pub(crate) fn create_effects_cursor_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .if_not_exists()
                .name("__embedded_merge_effects_cursor")
                .table(alias(MERGE_EFFECTS))
                .col(alias(IDENTITY_KEY))
                .col(alias(TABLE_NAME))
                .col(alias(DOCUMENT_ID))
                .col(alias(FIELD))
                .col(alias(EPOCH))
                .col(alias(APPEND_CURSOR))
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn create_checkpoint(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(MERGE_CHECKPOINT))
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
        &SQL
    }

    pub(crate) fn write_manifest(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                MERGE_MANIFEST,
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
                    HELD,
                ],
                14,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn read_manifest(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                MERGE_MANIFEST,
                [
                    Expr::col(alias(KIND)),
                    Expr::col(alias(EPOCH)),
                    Expr::col(alias(MANIFEST_VERSION)),
                    Expr::col(alias(FRONTIER)),
                    Expr::col(alias(ACCEPTED_FRONTIER)),
                    Expr::col(alias(ACCEPTED_CURSOR)),
                    Expr::col(alias(CHECKPOINT_HASH)),
                    Expr::col(alias(CHECKPOINT_CURSOR)),
                    Expr::col(alias(HELD)),
                ],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
            )
        });
        &SQL
    }

    pub(crate) fn read_manifests_after(self) -> &'static str {
        "SELECT table_name, document_id, field, kind, epoch, manifest_version, frontier, accepted_frontier, accepted_cursor, checkpoint_hash, checkpoint_cursor, held FROM __embedded_merge_manifest WHERE identity_key = ? AND (table_name > ? OR (table_name = ? AND (document_id > ? OR (document_id = ? AND field > ?)))) ORDER BY table_name, document_id, field LIMIT ?"
    }

    /// Every manifest for the requested rows of one table, so materializing a page reads the manifest
    /// table once instead of once per row and field.
    pub(crate) fn read_page_manifests(self, count: usize) -> String {
        select_where(
            MERGE_MANIFEST,
            [
                Expr::col(alias(DOCUMENT_ID)),
                Expr::col(alias(FIELD)),
                Expr::col(alias(KIND)),
                Expr::col(alias(EPOCH)),
                Expr::col(alias(MANIFEST_VERSION)),
                Expr::col(alias(FRONTIER)),
                Expr::col(alias(ACCEPTED_FRONTIER)),
                Expr::col(alias(ACCEPTED_CURSOR)),
                Expr::col(alias(CHECKPOINT_HASH)),
                Expr::col(alias(CHECKPOINT_CURSOR)),
                Expr::col(alias(HELD)),
            ],
            [eq(IDENTITY_KEY), eq(TABLE_NAME), any_in(DOCUMENT_ID, count)],
        )
    }

    pub(crate) fn delete_manifest(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            delete_where(
                MERGE_MANIFEST,
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
            )
        });
        &SQL
    }

    pub(crate) fn clear_manifest(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(MERGE_MANIFEST, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn write_change_version(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                MERGE_CHANGE_VERSIONS,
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
        &SQL
    }

    pub(crate) fn write_change_after_image(self) -> &'static str {
        "UPDATE __embedded_merge_change_versions SET after_image = ? WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND manifest_version = ?"
    }

    pub(crate) fn read_change_baseline(self) -> &'static str {
        "SELECT 1 FROM __embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND after_image IS NOT NULL LIMIT 1"
    }

    pub(crate) fn read_change_versions(self) -> &'static str {
        "SELECT kind, epoch, manifest_version, after_image, items, item_count, reset FROM __embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND manifest_version >= ? ORDER BY manifest_version LIMIT ?"
    }

    pub(crate) fn read_change_retention(self) -> &'static str {
        "SELECT manifest_version, item_bytes FROM __embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND manifest_version >= ? ORDER BY manifest_version DESC LIMIT ?"
    }

    pub(crate) fn delete_change_versions_before(self) -> &'static str {
        "DELETE FROM __embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND manifest_version < ?"
    }

    pub(crate) fn clear_change_versions(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(MERGE_CHANGE_VERSIONS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn write_effect(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                MERGE_EFFECTS,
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
        &SQL
    }

    pub(crate) fn read_effects(self) -> &'static str {
        "SELECT effect_id, actor_id, kind, sha256, intent_json, status, append_cursor, bytes, created_time_ms FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND (created_time_ms > ? OR (created_time_ms = ? AND effect_id > ?)) ORDER BY created_time_ms, effect_id LIMIT ?"
    }

    pub(crate) fn read_effect_by_id(self) -> &'static str {
        "SELECT effect_id, actor_id, kind, sha256, intent_json, status, append_cursor, bytes, created_time_ms FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ?"
    }

    pub(crate) fn read_effects_after_global(self) -> &'static str {
        "SELECT table_name, document_id, field, epoch, effect_id, actor_id, kind, sha256, intent_json, status, append_cursor, bytes, created_time_ms FROM __embedded_merge_effects WHERE identity_key = ? AND (table_name > ? OR (table_name = ? AND (document_id > ? OR (document_id = ? AND (field > ? OR (field = ? AND (epoch > ? OR (epoch = ? AND effect_id > ?)))))))) ORDER BY table_name, document_id, field, epoch, effect_id LIMIT ?"
    }

    pub(crate) fn read_pending_payloads(self) -> &'static str {
        "SELECT bytes FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND status = 'pending'"
    }

    pub(crate) fn has_pending(self) -> &'static str {
        "SELECT 1 FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND status = 'pending' LIMIT 1"
    }

    pub(crate) fn settle_effect(self) -> &'static str {
        "UPDATE __embedded_merge_effects SET status = ?, append_cursor = ? WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ? AND status IN ('pending', 'accepted')"
    }

    pub(crate) fn accept_effect(self) -> &'static str {
        "UPDATE __embedded_merge_effects SET status = 'accepted' WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ? AND status = 'pending'"
    }

    pub(crate) fn reject_effect(self) -> &'static str {
        "UPDATE __embedded_merge_effects SET status = 'rejected' WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ? AND status = 'pending'"
    }

    pub(crate) fn clear_effects(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(MERGE_EFFECTS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn write_checkpoint(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                MERGE_CHECKPOINT,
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
        &SQL
    }

    pub(crate) fn read_checkpoint(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                MERGE_CHECKPOINT,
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
        &SQL
    }

    pub(crate) fn read_checkpoints_after(self) -> &'static str {
        "SELECT table_name, document_id, field, epoch, kind, sha256, append_cursor, bytes, created_time_ms FROM __embedded_merge_checkpoint WHERE identity_key = ? AND (table_name > ? OR (table_name = ? AND (document_id > ? OR (document_id = ? AND (field > ? OR (field = ? AND epoch > ?)))))) ORDER BY table_name, document_id, field, epoch LIMIT ?"
    }

    pub(crate) fn clear_checkpoint(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(MERGE_CHECKPOINT, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn create_local_fields(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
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
        &SQL
    }

    pub(crate) fn read_local_fields(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            select_where(
                LOCAL_FIELDS,
                [Expr::col(alias(FIELD)), Expr::col(alias(VALUE_JSON))],
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
            )
        });
        &SQL
    }

    /// Every device field for the requested rows of one table, so a page read issues one statement
    /// instead of one per row.
    pub(crate) fn read_page_local_fields(self, count: usize) -> String {
        select_where(
            LOCAL_FIELDS,
            [
                Expr::col(alias(DOCUMENT_ID)),
                Expr::col(alias(FIELD)),
                Expr::col(alias(VALUE_JSON)),
            ],
            [eq(IDENTITY_KEY), eq(TABLE_NAME), any_in(DOCUMENT_ID, count)],
        )
    }

    pub(crate) fn write_local_field(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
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
        &SQL
    }

    pub(crate) fn delete_local_field(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            delete_where(
                LOCAL_FIELDS,
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID), eq(FIELD)],
            )
        });
        &SQL
    }

    pub(crate) fn delete_local_fields_row(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            delete_where(
                LOCAL_FIELDS,
                [eq(IDENTITY_KEY), eq(TABLE_NAME), eq(DOCUMENT_ID)],
            )
        });
        &SQL
    }

    pub(crate) fn clear_local_fields(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(LOCAL_FIELDS, [eq(IDENTITY_KEY)]));
        &SQL
    }

    pub(crate) fn rekey_local_fields(self) -> &'static str {
        "INSERT OR IGNORE INTO __embedded_local_fields (identity_key, table_name, document_id, field, value_json, logical_clock) SELECT identity_key, table_name, ?, field, value_json, logical_clock FROM __embedded_local_fields WHERE identity_key = ? AND table_name = ? AND document_id = ?"
    }
}
