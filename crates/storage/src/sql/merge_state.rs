use super::values;
use super::{Plan, Stmt};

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
pub(crate) const CREATE_LOCAL_FIELDS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_local_fields\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"field\" TEXT NOT NULL, \
\"value_json\" TEXT NOT NULL, \"logical_clock\" REAL NOT NULL, PRIMARY KEY \
(\"identity_key\", \"table_name\", \"document_id\", \"field\") ) STRICT";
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
