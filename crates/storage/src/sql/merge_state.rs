use super::values;

pub(super) const MERGE_MANIFEST: &str = "__embedded_merge_manifest";
pub(super) const MERGE_EFFECTS: &str = "__embedded_merge_effects";
pub(super) const MERGE_CHECKPOINT: &str = "__embedded_merge_checkpoint";

pub(crate) const CREATE_MANIFEST: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_manifest\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"kind\" TEXT NOT NULL, \"epoch\" INTEGER NOT NULL, \"manifest_version\" INTEGER NOT NULL, \
\"frontier\" BLOB NOT NULL, \"accepted_frontier\" BLOB NOT NULL, \"accepted_cursor\" TEXT \
NULL, \"checkpoint_hash\" TEXT NULL, \"checkpoint_cursor\" TEXT NULL, \"updated_time_ms\" \
INTEGER NOT NULL, \"held\" INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \"table_name\", \
\"document_id\", \"field\") ) STRICT";
pub(crate) const CREATE_CHANGE_VERSIONS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_change_versions\" ( \"identity_key\" TEXT NOT \
NULL, \"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"kind\" TEXT NOT NULL, \"epoch\" INTEGER NOT NULL, \"manifest_version\" INTEGER NOT NULL, \
\"after_image\" BLOB NULL, \"items\" BLOB NOT NULL, \"item_count\" INTEGER NOT NULL, \
\"item_bytes\" INTEGER NOT NULL, \"reset\" INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \
\"table_name\", \"document_id\", \"field\", \"manifest_version\") ) STRICT";
pub(crate) const CREATE_EFFECTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_effects\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"epoch\" INTEGER NOT NULL, \"effect_id\" TEXT NOT NULL, \"actor_id\" TEXT NULL, \"kind\" \
TEXT NOT NULL, \"sha256\" TEXT NOT NULL, \"intent_json\" TEXT NULL, \"status\" TEXT NOT \
NULL, \"append_cursor\" TEXT NULL, \"bytes\" BLOB NOT NULL, \"created_time_ms\" INTEGER NOT \
NULL, PRIMARY KEY (\"identity_key\", \"table_name\", \"document_id\", \"field\", \"epoch\", \
\"effect_id\") ) STRICT";
pub(crate) const CREATE_CHECKPOINT: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_checkpoint\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"epoch\" INTEGER NOT NULL, \"kind\" TEXT NOT NULL, \"sha256\" TEXT NOT NULL, \
\"append_cursor\" TEXT NULL, \"bytes\" BLOB NOT NULL, \"created_time_ms\" INTEGER NOT NULL, \
PRIMARY KEY (\"identity_key\", \"table_name\", \"document_id\", \"field\", \"epoch\") ) \
STRICT";
pub(crate) const WRITE_MANIFEST: &str = "\
REPLACE INTO \"__embedded_merge_manifest\" (\"identity_key\", \"table_name\", \
\"document_id\", \"field\", \"kind\", \"epoch\", \"manifest_version\", \"frontier\", \
\"accepted_frontier\", \"accepted_cursor\", \"checkpoint_hash\", \"checkpoint_cursor\", \
\"updated_time_ms\", \"held\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_MANIFEST: &str = "\
SELECT \"kind\", \"epoch\", \"manifest_version\", \"frontier\", \"accepted_frontier\", \
\"accepted_cursor\", \"checkpoint_hash\", \"checkpoint_cursor\", \"held\" FROM \
\"__embedded_merge_manifest\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ? AND \"field\" = ?";
pub(crate) const READ_MANIFESTS_AFTER: &str = "\
SELECT table_name, document_id, field, kind, epoch, manifest_version, frontier, \
accepted_frontier, accepted_cursor, checkpoint_hash, checkpoint_cursor, held FROM \
__embedded_merge_manifest WHERE identity_key = ? AND (table_name > ? OR (table_name = ? AND \
(document_id > ? OR (document_id = ? AND field > ?)))) ORDER BY table_name, document_id, \
field LIMIT ?";
/// Every manifest for the requested rows of one table, so materializing a page reads the manifest
/// table once instead of once per row and field.
pub(crate) fn read_page_manifests(count: usize) -> String {
    let values = values("?", count);
    format!(
        "\
SELECT \"document_id\", \"field\", \"kind\", \"epoch\", \"manifest_version\", \"frontier\", \
\"accepted_frontier\", \"accepted_cursor\", \"checkpoint_hash\", \"checkpoint_cursor\", \
\"held\" FROM \"__embedded_merge_manifest\" WHERE \"identity_key\" = ? AND \"table_name\" = \
? AND \"document_id\" IN ({values})"
    )
}
pub(crate) const DELETE_MANIFEST: &str = "\
DELETE FROM \"__embedded_merge_manifest\" WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"document_id\" = ? AND \"field\" = ?";
pub(crate) const CLEAR_MANIFEST: &str =
    "DELETE FROM \"__embedded_merge_manifest\" WHERE \"identity_key\" = ?";
pub(crate) const WRITE_CHANGE_VERSION: &str = "\
INSERT INTO \"__embedded_merge_change_versions\" (\"identity_key\", \"table_name\", \
\"document_id\", \"field\", \"kind\", \"epoch\", \"manifest_version\", \"after_image\", \
\"items\", \"item_count\", \"item_bytes\", \"reset\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
?, ?)";
pub(crate) const WRITE_CHANGE_AFTER_IMAGE: &str = "\
UPDATE __embedded_merge_change_versions SET after_image = ? WHERE identity_key = ? AND \
table_name = ? AND document_id = ? AND field = ? AND manifest_version = ?";
pub(crate) const READ_CHANGE_BASELINE: &str = "\
SELECT 1 FROM __embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND after_image IS NOT NULL LIMIT 1";
pub(crate) const READ_CHANGE_VERSIONS: &str = "\
SELECT kind, epoch, manifest_version, after_image, items, item_count, reset FROM \
__embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND document_id = \
? AND field = ? AND manifest_version >= ? ORDER BY manifest_version LIMIT ?";
pub(crate) const READ_CHANGE_RETENTION: &str = "\
SELECT manifest_version, item_bytes FROM __embedded_merge_change_versions WHERE identity_key \
= ? AND table_name = ? AND document_id = ? AND field = ? AND manifest_version >= ? ORDER BY \
manifest_version DESC LIMIT ?";
pub(crate) const DELETE_CHANGE_VERSIONS_BEFORE: &str = "\
DELETE FROM __embedded_merge_change_versions WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND manifest_version < ?";
pub(crate) const CLEAR_CHANGE_VERSIONS: &str =
    "DELETE FROM \"__embedded_merge_change_versions\" WHERE \"identity_key\" = ?";
pub(crate) const WRITE_EFFECT: &str = "\
INSERT INTO \"__embedded_merge_effects\" (\"identity_key\", \"table_name\", \"document_id\", \
\"field\", \"epoch\", \"effect_id\", \"actor_id\", \"kind\", \"sha256\", \"intent_json\", \
\"status\", \"append_cursor\", \"bytes\", \"created_time_ms\") VALUES (?, ?, ?, ?, ?, ?, ?, \
?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_EFFECTS: &str = "\
SELECT effect_id, actor_id, kind, sha256, intent_json, status, append_cursor, bytes, \
created_time_ms FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND epoch = ? AND (created_time_ms > ? OR (created_time_ms = ? \
AND effect_id > ?)) ORDER BY created_time_ms, effect_id LIMIT ?";
pub(crate) const READ_EFFECT_BY_ID: &str = "\
SELECT effect_id, actor_id, kind, sha256, intent_json, status, append_cursor, bytes, \
created_time_ms FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND epoch = ? AND effect_id = ?";
pub(crate) const READ_EFFECTS_AFTER_GLOBAL: &str = "\
SELECT table_name, document_id, field, epoch, effect_id, actor_id, kind, sha256, \
intent_json, status, append_cursor, bytes, created_time_ms FROM __embedded_merge_effects \
WHERE identity_key = ? AND (table_name > ? OR (table_name = ? AND (document_id > ? OR \
(document_id = ? AND (field > ? OR (field = ? AND (epoch > ? OR (epoch = ? AND effect_id > \
?)))))))) ORDER BY table_name, document_id, field, epoch, effect_id LIMIT ?";
pub(crate) const READ_PENDING_PAYLOADS: &str = "\
SELECT bytes FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND epoch = ? AND status = 'pending'";
pub(crate) const COUNT_EFFECTS: &str = "\
SELECT COUNT(*) FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND epoch = ? AND status = ?";
pub(crate) const COUNT_STRANDED: &str = "\
SELECT COUNT(*) FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND epoch <> ?";
pub(crate) const READ_STRANDED: &str = "\
SELECT epoch, effect_id, status, append_cursor, sha256, bytes FROM __embedded_merge_effects \
WHERE identity_key = ? AND table_name = ? AND document_id = ? AND field = ? AND epoch <> ? \
ORDER BY epoch, created_time_ms, effect_id LIMIT ?";
/// A field's pending groups whose push has been queued since before a horizon: the effect's
/// `created_time_ms` is the commit sequence its push envelope carries.
pub(crate) const COUNT_EXPIRED: &str = "\
SELECT COUNT(*) FROM __embedded_merge_effects AS e WHERE e.identity_key = ? AND e.table_name = \
? AND e.document_id = ? AND e.field = ? AND e.epoch = ? AND e.status = 'pending' AND EXISTS \
(SELECT 1 FROM __embedded_remote AS r INDEXED BY ix__embedded_remote__queued WHERE \
r.identity_key = e.identity_key AND r.commit_seq = e.created_time_ms AND r.cursor IS NOT NULL \
AND r.updated_time_ms < ? AND r.watermark >= ? AND r.watermark < ?)";
pub(crate) const HAS_PENDING: &str = "\
SELECT 1 FROM __embedded_merge_effects WHERE identity_key = ? AND table_name = ? AND \
document_id = ? AND field = ? AND epoch = ? AND status = 'pending' LIMIT 1";
pub(crate) const SETTLE_EFFECT: &str = "\
UPDATE __embedded_merge_effects SET status = ?, append_cursor = ? WHERE identity_key = ? AND \
table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ? AND status \
IN ('pending', 'accepted')";
pub(crate) const ACCEPT_EFFECT: &str = "\
UPDATE __embedded_merge_effects SET status = 'accepted' WHERE identity_key = ? AND \
table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ? AND status \
= 'pending'";
pub(crate) const REJECT_EFFECT: &str = "\
UPDATE __embedded_merge_effects SET status = 'rejected' WHERE identity_key = ? AND \
table_name = ? AND document_id = ? AND field = ? AND epoch = ? AND effect_id = ? AND status \
= 'pending'";
pub(crate) const CLEAR_EFFECTS: &str =
    "DELETE FROM \"__embedded_merge_effects\" WHERE \"identity_key\" = ?";
pub(crate) const WRITE_CHECKPOINT: &str = "\
REPLACE INTO \"__embedded_merge_checkpoint\" (\"identity_key\", \"table_name\", \
\"document_id\", \"field\", \"epoch\", \"kind\", \"sha256\", \"append_cursor\", \"bytes\", \
\"created_time_ms\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_CHECKPOINT: &str = "\
SELECT \"kind\", \"sha256\", \"append_cursor\", \"bytes\", \"created_time_ms\" FROM \
\"__embedded_merge_checkpoint\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ? AND \"field\" = ? AND \"epoch\" = ?";
pub(crate) const READ_CHECKPOINTS_AFTER: &str = "\
SELECT table_name, document_id, field, epoch, kind, sha256, append_cursor, bytes, \
created_time_ms FROM __embedded_merge_checkpoint WHERE identity_key = ? AND (table_name > ? \
OR (table_name = ? AND (document_id > ? OR (document_id = ? AND (field > ? OR (field = ? AND \
epoch > ?)))))) ORDER BY table_name, document_id, field, epoch LIMIT ?";
pub(crate) const CLEAR_CHECKPOINT: &str =
    "DELETE FROM \"__embedded_merge_checkpoint\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_LOCAL_FIELDS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_local_fields\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"value_json\" TEXT NOT NULL, \"logical_clock\" REAL NOT NULL, PRIMARY KEY \
(\"identity_key\", \"table_name\", \"document_id\", \"field\") ) STRICT";
pub(crate) const READ_LOCAL_FIELDS: &str = "\
SELECT \"field\", \"value_json\" FROM \"__embedded_local_fields\" WHERE \"identity_key\" = ? \
AND \"table_name\" = ? AND \"document_id\" = ?";
/// Every device field for the requested rows of one table, so a page read issues one statement
/// instead of one per row.
pub(crate) fn read_page_local_fields(count: usize) -> String {
    let values = values("?", count);
    format!(
        "\
SELECT \"document_id\", \"field\", \"value_json\" FROM \"__embedded_local_fields\" WHERE \
\"identity_key\" = ? AND \"table_name\" = ? AND \"document_id\" IN ({values})"
    )
}
pub(crate) const WRITE_LOCAL_FIELD: &str = "\
REPLACE INTO \"__embedded_local_fields\" (\"identity_key\", \"table_name\", \"document_id\", \
\"field\", \"value_json\", \"logical_clock\") VALUES (?, ?, ?, ?, ?, ?)";
pub(crate) const DELETE_LOCAL_FIELD: &str = "\
DELETE FROM \"__embedded_local_fields\" WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"document_id\" = ? AND \"field\" = ?";
pub(crate) const DELETE_LOCAL_FIELDS_ROW: &str = "\
DELETE FROM \"__embedded_local_fields\" WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"document_id\" = ?";
pub(crate) const CLEAR_LOCAL_FIELDS: &str =
    "DELETE FROM \"__embedded_local_fields\" WHERE \"identity_key\" = ?";
pub(crate) const REKEY_LOCAL_FIELDS: &str = "\
INSERT OR IGNORE INTO __embedded_local_fields (identity_key, table_name, document_id, field, \
value_json, logical_clock) SELECT identity_key, table_name, ?, field, value_json, \
logical_clock FROM __embedded_local_fields WHERE identity_key = ? AND table_name = ? AND \
document_id = ?";
pub(crate) const CREATE_PROJECTION_ROOTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_projection_roots\" ( \"identity_key\" TEXT NOT \
NULL, \"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"container\" TEXT NOT NULL, \"epoch\" INTEGER NOT NULL, \"manifest_version\" INTEGER NOT NULL, \
\"layout\" TEXT NOT NULL, \"cursor\" TEXT NULL, \"root\" TEXT NOT NULL, PRIMARY KEY \
(\"identity_key\", \"table_name\", \"document_id\", \"field\", \"container\") ) STRICT";
pub(crate) const CREATE_PROJECTION_PAGES: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_projection_pages\" ( \"identity_key\" TEXT NOT \
NULL, \"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"digest\" BLOB NOT NULL, \"bytes\" BLOB NOT NULL, PRIMARY KEY (\"identity_key\", \
\"table_name\", \"document_id\", \"field\", \"digest\") ) STRICT";
pub(crate) const WRITE_PROJECTION_ROOT: &str = "\
REPLACE INTO \"__embedded_merge_projection_roots\" (\"identity_key\", \"table_name\", \
\"document_id\", \"field\", \"container\", \"epoch\", \"manifest_version\", \"layout\", \
\"cursor\", \"root\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_PROJECTION_ROOT: &str = "\
SELECT \"epoch\", \"manifest_version\", \"layout\", \"root\" FROM \
\"__embedded_merge_projection_roots\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ? AND \"field\" = ? AND \"container\" = ?";
pub(crate) const WRITE_PROJECTION_PAGE: &str = "\
INSERT OR IGNORE INTO \"__embedded_merge_projection_pages\" (\"identity_key\", \"table_name\", \
\"document_id\", \"field\", \"digest\", \"bytes\") VALUES (?, ?, ?, ?, ?, ?)";
pub(crate) const READ_PROJECTION_PAGE: &str = "\
SELECT \"bytes\" FROM \"__embedded_merge_projection_pages\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"document_id\" = ? AND \"field\" = ? AND \"digest\" = ?";
pub(crate) const DELETE_PROJECTION_PAGE: &str = "\
DELETE FROM \"__embedded_merge_projection_pages\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"document_id\" = ? AND \"field\" = ? AND \"digest\" = ?";
pub(crate) const CREATE_PROJECTION_INDEX: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_merge_projection_index\" ( \"identity_key\" TEXT NOT \
NULL, \"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"insert_id\" TEXT NOT NULL, \"start\" INTEGER NOT NULL, \"label\" TEXT NOT NULL, \"leaf\" \
INTEGER NOT NULL, PRIMARY KEY \
(\"identity_key\", \"table_name\", \"document_id\", \"field\", \"insert_id\", \"start\") ) STRICT";
pub(crate) const CREATE_PROJECTION_INDEX_LABEL: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_merge_projection_index__label\" ON \
\"__embedded_merge_projection_index\" (\"identity_key\", \"table_name\", \"document_id\", \
\"field\", \"label\")";
pub(crate) const WRITE_PROJECTION_INDEX: &str = "\
REPLACE INTO \"__embedded_merge_projection_index\" (\"identity_key\", \"table_name\", \
\"document_id\", \"field\", \"insert_id\", \"start\", \"label\", \"leaf\") VALUES (?, ?, ?, ?, ?, ?, ?, \
?)";
pub(crate) const DELETE_PROJECTION_INDEX_LABEL: &str = "\
DELETE FROM \"__embedded_merge_projection_index\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"document_id\" = ? AND \"field\" = ? AND \"label\" = ?";
pub(crate) const READ_PROJECTION_INDEX: &str = "\
SELECT \"label\", \"leaf\" FROM \"__embedded_merge_projection_index\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"document_id\" = ? AND \"field\" = ? AND \"insert_id\" = ? AND \
\"start\" <= ? ORDER BY \"start\" DESC LIMIT 1";
pub(crate) const DELETE_PROJECTION_INDEX_FIELD: &str = "\
DELETE FROM \"__embedded_merge_projection_index\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"document_id\" = ? AND \"field\" = ?";
