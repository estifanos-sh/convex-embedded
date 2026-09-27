use super::values;

pub(crate) const CREATE_PROJECTIONS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_projections\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"current_rev_id\" TEXT NOT \
NULL, \"server_document_id\" TEXT NOT NULL, \"projection_hash\" TEXT NOT NULL, \
\"rev_root_id\" TEXT, \"rev_node_id\" TEXT, \"server_base\" TEXT, \"server_row\" TEXT, \
\"updated_time_ms\" INTEGER NOT NULL, \"logical_clock\" REAL NOT NULL, PRIMARY KEY \
(\"identity_key\", \"table_name\", \"document_id\") ) STRICT";
pub(crate) const CREATE_PROJECTIONS_SERVER_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_projections__server\" ON \
\"__embedded_projections\" (\"identity_key\", \"table_name\", \"server_document_id\")";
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
pub(crate) const CREATE_MEMBERSHIPS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_memberships\" ( \"identity_key\" TEXT NOT NULL, \
\"subscription\" TEXT NOT NULL, \"table_name\" TEXT NOT NULL, \"server_document_id\" TEXT \
NOT NULL, \"range_lower\" TEXT, \"range_upper\" TEXT, \"range_order\" TEXT, PRIMARY KEY \
(\"identity_key\", \"subscription\", \"table_name\", \"server_document_id\") ) STRICT";
pub(crate) const CREATE_MEMBERSHIPS_ROW_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_memberships__row\" ON \"__embedded_memberships\" \
(\"identity_key\", \"table_name\", \"server_document_id\")";
pub(crate) fn write_memberships(count: usize) -> String {
    let values = values("(?, ?, ?, ?, NULL, NULL, NULL)", count);
    format!(
        "\
INSERT INTO __embedded_memberships (identity_key, subscription, table_name, \
server_document_id, range_lower, range_upper, range_order) VALUES {values}"
    )
}
pub(crate) const CREATE_RESULTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_results\" ( \"key\" TEXT NOT NULL, \"function\" TEXT \
NOT NULL, \"args\" TEXT NOT NULL, \"identity\" TEXT NOT NULL, \"schemahash\" TEXT NOT NULL, \
\"modulehash\" TEXT NOT NULL, \"skeleton\" BLOB NOT NULL, \"paths\" BLOB NOT NULL, \
\"skeletonhash\" TEXT NOT NULL, \"clock\" REAL NOT NULL, PRIMARY KEY (\"key\") ) STRICT";
