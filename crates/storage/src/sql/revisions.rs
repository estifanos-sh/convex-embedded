pub(crate) const CREATE_REVS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_revs\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"rev_id\" TEXT NOT NULL, \
\"snapshot\" BLOB NOT NULL, \"frontier\" BLOB NOT NULL, \"status\" TEXT NOT NULL, \"parent\" \
TEXT, \"server_rev_id\" TEXT, \"rev_root_id\" TEXT, \"rev_node_id\" TEXT, \"base_root_id\" \
TEXT, \"base_node_id\" TEXT, \"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" \
INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \"table_name\", \"document_id\", \
\"rev_id\") ) STRICT";
pub(crate) const CREATE_DIRTY_HEADS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_dirty_heads\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"document_id\" TEXT NOT NULL, \"operation\" TEXT NOT NULL, \
\"first_commit_seq\" INTEGER NOT NULL, \"updated_commit_seq\" INTEGER NOT NULL, \
\"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, \
\"server_document_id\" TEXT, \"base_projection_hash\" TEXT, \"base_root_id\" TEXT, \
\"base_node_id\" TEXT, \"logical_clock\" REAL NOT NULL, PRIMARY KEY (\"identity_key\", \
\"table_name\", \"document_id\") ) STRICT";
pub(crate) const CREATE_DIRTY_HEADS_SEQ_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_dirty_heads__seq\" ON \"__embedded_dirty_heads\" \
(\"identity_key\", \"updated_commit_seq\", \"table_name\", \"document_id\")";
pub(crate) const WRITE_DIRTY_HEAD_FROM_PROJECTION: &str = "\
INSERT INTO __embedded_dirty_heads (identity_key, table_name, document_id, operation, \
first_commit_seq, updated_commit_seq, created_time_ms, updated_time_ms, server_document_id, \
base_projection_hash, base_root_id, base_node_id, logical_clock) SELECT ?, ?, ?, ?, ?, ?, ?, \
?, projection.server_document_id, projection.server_base, projection.rev_root_id, \
projection.rev_node_id, ? FROM (SELECT 1) LEFT JOIN ( SELECT server_document_id, \
server_base, rev_root_id, rev_node_id FROM __embedded_projections WHERE identity_key = ? AND \
table_name = ? AND document_id = ? ) AS projection ON 1 = 1 WHERE 1 = 1 ON \
CONFLICT(identity_key, table_name, document_id) DO UPDATE SET operation = \
excluded.operation, updated_commit_seq = excluded.updated_commit_seq, updated_time_ms = \
excluded.updated_time_ms, server_document_id = excluded.server_document_id, \
base_projection_hash = excluded.base_projection_hash, base_root_id = excluded.base_root_id, \
base_node_id = excluded.base_node_id, logical_clock = excluded.logical_clock";
pub(crate) const WRITE_DIRTY_HEAD_FRESH: &str = "\
INSERT INTO __embedded_dirty_heads (identity_key, table_name, document_id, operation, \
first_commit_seq, updated_commit_seq, created_time_ms, updated_time_ms, logical_clock) \
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(identity_key, table_name, document_id) DO \
UPDATE SET operation = excluded.operation, updated_commit_seq = excluded.updated_commit_seq, \
updated_time_ms = excluded.updated_time_ms, logical_clock = excluded.logical_clock";
pub(crate) const READ_DIRTY_HEADS: &str = "\
SELECT \"table_name\", \"document_id\", \"operation\", \"first_commit_seq\", \
\"updated_commit_seq\", \"created_time_ms\", \"updated_time_ms\", \"server_document_id\", \
\"base_projection_hash\", \"base_root_id\", \"base_node_id\", \"logical_clock\" FROM \
\"__embedded_dirty_heads\" WHERE \"identity_key\" = ? ORDER BY \"updated_commit_seq\" ASC, \
\"table_name\" ASC, \"document_id\" ASC";
pub(crate) const READ_DIRTY_HEAD: &str = "\
SELECT \"table_name\", \"document_id\", \"operation\", \"first_commit_seq\", \
\"updated_commit_seq\", \"created_time_ms\", \"updated_time_ms\", \"server_document_id\", \
\"base_projection_hash\", \"base_root_id\", \"base_node_id\", \"logical_clock\" FROM \
\"__embedded_dirty_heads\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ?";
pub(crate) const DIRTY_HEAD_HAS: &str = "\
SELECT 1 FROM \"__embedded_dirty_heads\" WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"document_id\" = ?";
pub(crate) const DIRTY_HEADS_HAS: &str =
    "SELECT 1 FROM \"__embedded_dirty_heads\" WHERE \"identity_key\" = ?";
pub(crate) const DELETE_DIRTY_HEAD: &str = "\
DELETE FROM \"__embedded_dirty_heads\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ?";
pub(crate) const CLEAR_DIRTY_HEADS: &str =
    "DELETE FROM \"__embedded_dirty_heads\" WHERE \"identity_key\" = ?";
pub(crate) const WRITE_REV: &str = "\
REPLACE INTO \"__embedded_revs\" (\"identity_key\", \"table_name\", \"document_id\", \
\"rev_id\", \"snapshot\", \"frontier\", \"status\", \"parent\", \"server_rev_id\", \
\"rev_root_id\", \"rev_node_id\", \"base_root_id\", \"base_node_id\", \"created_time_ms\", \
\"updated_time_ms\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_REV: &str = "\
SELECT \"table_name\", \"document_id\", \"rev_id\", \"snapshot\", \"frontier\", \"status\", \
\"parent\", \"server_rev_id\", \"rev_root_id\", \"rev_node_id\", \"base_root_id\", \
\"base_node_id\", \"updated_time_ms\" FROM \"__embedded_revs\" WHERE \"identity_key\" = ? \
AND \"table_name\" = ? AND \"document_id\" = ? AND \"rev_id\" = ?";
pub(crate) const READ_REV_FRONTIERS: &str = "\
SELECT \"table_name\", \"document_id\", \"rev_id\", \"frontier\" FROM \"__embedded_revs\" \
WHERE \"identity_key\" = ? ORDER BY \"table_name\" ASC, \"document_id\" ASC, \"rev_id\" ASC";
pub(crate) const READ_DOCUMENT_REVS: &str = "\
SELECT \"rev_id\", \"snapshot\", \"frontier\", \"status\", \"parent\", \"server_rev_id\", \
\"rev_root_id\", \"rev_node_id\", \"base_root_id\", \"base_node_id\", \"updated_time_ms\" \
FROM \"__embedded_revs\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ? ORDER BY \"updated_time_ms\" DESC, \"rev_id\" DESC";
pub(crate) const DELETE_REV: &str = "\
DELETE FROM \"__embedded_revs\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"document_id\" = ? AND \"rev_id\" = ?";
pub(crate) const CLEAR_REVS: &str = "DELETE FROM \"__embedded_revs\" WHERE \"identity_key\" = ?";
