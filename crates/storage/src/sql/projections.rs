use super::values;

pub(crate) const CREATE_PROJECTIONS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_projections\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"current_rev_id\" TEXT NOT \
NULL, \"server_document_id\" TEXT NOT NULL, \"projection_hash\" TEXT NOT NULL, \
\"rev_root_id\" TEXT, \"rev_node_id\" TEXT, \"server_base\" TEXT, \"server_row\" TEXT, \
\"updated_time_ms\" INTEGER NOT NULL, \"logical_clock\" REAL NOT NULL, PRIMARY KEY \
(\"identity_key\", \"table_name\", \"document_id\") ) STRICT";
pub(crate) const CREATE_PROJECTIONS_SERVER_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"idx__embedded_projections__server\" ON \
\"__embedded_projections\" (\"identity_key\", \"table_name\", \"server_document_id\")";
pub(crate) const WRITE_PROJECTION: &str = "\
REPLACE INTO \"__embedded_projections\" (\"identity_key\", \"table_name\", \"document_id\", \
\"current_rev_id\", \"server_document_id\", \"projection_hash\", \"rev_root_id\", \
\"rev_node_id\", \"server_base\", \"server_row\", \"updated_time_ms\", \"logical_clock\") \
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_PROJECTION: &str = "\
SELECT \"current_rev_id\", \"server_document_id\", \"projection_hash\", \"rev_root_id\", \
\"rev_node_id\", \"server_base\", \"server_row\", \"updated_time_ms\", \"logical_clock\" \
FROM \"__embedded_projections\" INDEXED BY sqlite_autoindex___embedded_projections_1 WHERE \
\"identity_key\" = ? AND \"table_name\" = ? AND \"document_id\" = ?";
/// One projection clock per requested row, so a page read does not re-query the projection head
/// once per row.
pub(crate) fn read_page_versions(count: usize) -> String {
    let values = values("?", count);
    format!(
        "\
SELECT \"document_id\", \"logical_clock\" FROM \"__embedded_projections\" INDEXED BY \
sqlite_autoindex___embedded_projections_1 WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"document_id\" IN ({values})"
    )
}
pub(crate) const DELETE_PROJECTION_ROW: &str = "\
DELETE FROM \"__embedded_projections\" INDEXED BY sqlite_autoindex___embedded_projections_1 \
WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \"document_id\" = ?";
pub(crate) const CLEAR_PROJECTIONS: &str =
    "DELETE FROM \"__embedded_projections\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_MEMBERSHIPS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_memberships\" ( \"identity_key\" TEXT NOT NULL, \
\"subscription\" TEXT NOT NULL, \"table_name\" TEXT NOT NULL, \"server_document_id\" TEXT \
NOT NULL, \"range_lower\" TEXT, \"range_upper\" TEXT, \"range_order\" TEXT, PRIMARY KEY \
(\"identity_key\", \"subscription\", \"table_name\", \"server_document_id\") ) STRICT";
pub(crate) const CREATE_MEMBERSHIPS_ROW_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"idx__embedded_memberships__row\" ON \"__embedded_memberships\" \
(\"identity_key\", \"table_name\", \"server_document_id\")";
pub(crate) const READ_MEMBERSHIP: &str = "\
SELECT \"table_name\", \"server_document_id\" FROM \"__embedded_memberships\" WHERE \
\"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) fn read_result_projections(count: usize) -> String {
    let values = values("?", count);
    format!(
        "\
SELECT table_name, server_document_id, document_id, current_rev_id, projection_hash, \
rev_root_id, rev_node_id, server_base, server_row, logical_clock, updated_time_ms FROM \
__embedded_projections WHERE identity_key = ? AND table_name = ? AND server_document_id IN \
({values}) ORDER BY server_document_id"
    )
}
pub(crate) const COUNT_TABLE_PROJECTIONS: &str =
    "SELECT COUNT(*) FROM __embedded_projections WHERE identity_key = ? AND table_name = ?";
pub(crate) const READ_TABLE_PROJECTIONS: &str = "\
SELECT table_name, server_document_id, document_id, current_rev_id, projection_hash, \
rev_root_id, rev_node_id, server_base, server_row, logical_clock, updated_time_ms FROM \
__embedded_projections WHERE identity_key = ? AND table_name = ? ORDER BY server_document_id";
pub(crate) fn write_memberships(count: usize) -> String {
    let values = values("(?, ?, ?, ?, NULL, NULL, NULL)", count);
    format!(
        "\
INSERT INTO __embedded_memberships (identity_key, subscription, table_name, \
server_document_id, range_lower, range_upper, range_order) VALUES {values}"
    )
}
pub(crate) const READ_SUBSCRIPTIONS: &str =
    "SELECT DISTINCT \"subscription\" FROM \"__embedded_memberships\" WHERE \"identity_key\" = ?";
pub(crate) const WRITE_MEMBERSHIP: &str = "\
REPLACE INTO \"__embedded_memberships\" (\"identity_key\", \"subscription\", \"table_name\", \
\"server_document_id\", \"range_lower\", \"range_upper\", \"range_order\") VALUES (?, ?, ?, \
?, ?, ?, ?)";
pub(crate) const DELETE_SUBSCRIPTION_MEMBERSHIP: &str =
    "DELETE FROM \"__embedded_memberships\" WHERE \"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const MEMBERSHIP_HAS_ROW: &str = "\
SELECT 1 FROM \"__embedded_memberships\" WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"server_document_id\" = ?";
pub(crate) const CLEAR_MEMBERSHIPS: &str =
    "DELETE FROM \"__embedded_memberships\" WHERE \"identity_key\" = ?";
pub(crate) const READ_MEMBERSHIP_SUBSCRIPTIONS_FOR_ROW: &str = "\
SELECT \"subscription\" FROM \"__embedded_memberships\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"server_document_id\" = ?";
pub(crate) const READ_MEMBERSHIP_RANGE: &str = "\
SELECT \"range_lower\", \"range_upper\", \"range_order\" FROM \"__embedded_memberships\" \
WHERE \"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const CREATE_RESULTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_results\" ( \"key\" TEXT NOT NULL, \"function\" TEXT \
NOT NULL, \"args\" TEXT NOT NULL, \"identity\" TEXT NOT NULL, \"schemahash\" TEXT NOT NULL, \
\"modulehash\" TEXT NOT NULL, \"skeleton\" BLOB NOT NULL, \"paths\" BLOB NOT NULL, \
\"skeletonhash\" TEXT NOT NULL, \"clock\" REAL NOT NULL, PRIMARY KEY (\"key\") ) STRICT";
pub(crate) const WRITE_RESULT: &str = "\
REPLACE INTO \"__embedded_results\" (\"key\", \"function\", \"args\", \"identity\", \
\"schemahash\", \"modulehash\", \"skeleton\", \"paths\", \"skeletonhash\", \"clock\") VALUES \
(?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_RESULT: &str = "\
SELECT \"function\", \"args\", \"schemahash\", \"modulehash\", \"skeleton\", \"paths\", \
\"skeletonhash\", \"clock\" FROM \"__embedded_results\" WHERE \"key\" = ?";
pub(crate) const READ_RESULT_WRITE_GATE: &str =
    "SELECT \"skeletonhash\", \"paths\" FROM \"__embedded_results\" WHERE \"key\" = ?";
pub(crate) const READ_RESULT_PATHS: &str =
    "SELECT \"key\", \"paths\" FROM \"__embedded_results\" WHERE \"identity\" = ?";
pub(crate) const RESULT_STALE_READ: &str = "\
SELECT \"key\", \"schemahash\", \"modulehash\" FROM \"__embedded_results\" WHERE \
\"identity\" = ?";
pub(crate) const DELETE_RESULT: &str = "DELETE FROM \"__embedded_results\" WHERE \"key\" = ?";
pub(crate) const CLEAR_RESULTS: &str = "DELETE FROM \"__embedded_results\" WHERE \"identity\" = ?";
pub(crate) const READ_PROJECTION_BY_SERVER: &str = "\
SELECT \"document_id\" FROM \"__embedded_projections\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"server_document_id\" = ?";
pub(crate) const READ_PROJECTION_HEAD_BY_SERVER: &str = "\
SELECT \"document_id\", \"current_rev_id\", \"projection_hash\", \"rev_root_id\", \
\"rev_node_id\", \"server_base\", \"server_row\", \"updated_time_ms\", \"logical_clock\" \
FROM \"__embedded_projections\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"server_document_id\" = ?";
pub(crate) fn write_projections(count: usize) -> String {
    let values = values("(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", count);
    format!(
        "\
INSERT INTO __embedded_projections (identity_key, table_name, document_id, current_rev_id, \
server_document_id, projection_hash, rev_root_id, rev_node_id, server_base, server_row, \
updated_time_ms, logical_clock) VALUES {values}"
    )
}
