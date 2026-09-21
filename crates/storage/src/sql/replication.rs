use super::values;

pub(super) const REPLICAS: &str = "__embedded_replicas";

pub(crate) const CREATE_REPLICAS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_replicas\" ( \"identity_key\" TEXT NOT NULL, \
\"replica_id\" BLOB NOT NULL, PRIMARY KEY (\"identity_key\") ) STRICT";
pub(crate) const CLEAR_REPLICAS: &str =
    "DELETE FROM \"__embedded_replicas\" WHERE \"identity_key\" = ?";
pub(crate) const READ_REPLICA: &str =
    "SELECT \"replica_id\" FROM \"__embedded_replicas\" WHERE \"identity_key\" = ?";
pub(crate) const READ_REPLICAS_AFTER: &str = "\
SELECT identity_key, replica_id FROM __embedded_replicas WHERE identity_key > ? ORDER BY \
identity_key LIMIT ?";
pub(crate) const WRITE_REPLICA: &str =
    "REPLACE INTO \"__embedded_replicas\" (\"identity_key\", \"replica_id\") VALUES (?, ?)";
pub(crate) const CREATE_ID_MAPPINGS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_id_mappings\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"local_id\" TEXT NOT NULL, \"convex_id\" TEXT, \"state\" TEXT \
NOT NULL, \"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, \
PRIMARY KEY (\"identity_key\", \"table_name\", \"local_id\") ) STRICT";
pub(crate) const CREATE_ID_MAPPINGS_CONVEX_INDEX: &str = "\
CREATE UNIQUE INDEX IF NOT EXISTS \"ux__embedded_id_mappings__convex\" ON \
\"__embedded_id_mappings\" (\"identity_key\", \"table_name\", \"convex_id\") WHERE \
\"convex_id\" IS NOT NULL AND \"state\" <> 'deleted'";
pub(crate) const WRITE_ID_MAPPING: &str = "\
REPLACE INTO \"__embedded_id_mappings\" (\"identity_key\", \"table_name\", \"local_id\", \
\"convex_id\", \"state\", \"created_time_ms\", \"updated_time_ms\") VALUES (?, ?, ?, ?, ?, \
?, ?)";
pub(crate) const READ_ID_MAPPING: &str = "\
SELECT \"table_name\", \"local_id\", \"convex_id\", \"state\", \"created_time_ms\", \
\"updated_time_ms\" FROM \"__embedded_id_mappings\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"local_id\" = ?";
pub(crate) const READ_ID_MAPPINGS: &str = "\
SELECT \"table_name\", \"local_id\", \"convex_id\", \"state\", \"created_time_ms\", \
\"updated_time_ms\" FROM \"__embedded_id_mappings\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? ORDER BY \"created_time_ms\" ASC, \"local_id\" ASC";
pub(crate) const READ_ID_MAPPING_BY_CONVEX_ID: &str = "\
SELECT \"table_name\", \"local_id\", \"convex_id\", \"state\", \"created_time_ms\", \
\"updated_time_ms\" FROM \"__embedded_id_mappings\" WHERE \"identity_key\" = ? AND \
\"table_name\" = ? AND \"convex_id\" = ? AND \"state\" <> ?";
pub(crate) const CREATE_ID_MAPPINGS_DELETED_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_id_mappings__convex_deleted\" ON \
\"__embedded_id_mappings\" (\"identity_key\", \"table_name\", \"convex_id\") WHERE \
\"convex_id\" IS NOT NULL AND \"state\" = 'deleted'";
pub(crate) const READ_DELETED_ID_MAPPINGS_BY_CONVEX_ID: &str = "\
SELECT \"table_name\", \"local_id\", \"convex_id\", \"state\", \"created_time_ms\", \
\"updated_time_ms\" FROM \"__embedded_id_mappings\" INDEXED BY \
ix__embedded_id_mappings__convex_deleted WHERE \"identity_key\" = ? AND \"table_name\" = ? \
AND \"convex_id\" = ? AND \"convex_id\" IS NOT NULL AND (\"state\" = 'deleted') ORDER BY \
\"created_time_ms\" ASC, \"local_id\" ASC";
pub(crate) const DELETE_ID_MAPPING: &str = "\
DELETE FROM \"__embedded_id_mappings\" WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"local_id\" = ?";
pub(crate) const CLEAR_ID_MAPPINGS: &str =
    "DELETE FROM \"__embedded_id_mappings\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_REMOTE: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_remote\" ( \"identity_key\" TEXT NOT NULL, \
\"watermark\" TEXT NOT NULL, \"commit_seq\" INTEGER NOT NULL, \"cursor\" TEXT, \
\"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \"watermark\") ) STRICT";
pub(crate) const READ_REMOTE_CURSOR: &str = "\
SELECT \"cursor\" FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" = \
?";
pub(crate) const READ_REMOTE_COMMIT_SEQ: &str = "\
SELECT \"commit_seq\" FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \
\"watermark\" = ?";
pub(crate) const REMOTE_PROGRESS_HAS: &str = "\
SELECT 1 FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" LIKE ? AND \
\"cursor\" IS NOT NULL LIMIT 1";
pub(crate) const WRITE_REMOTE_CURSOR: &str = "\
REPLACE INTO \"__embedded_remote\" (\"identity_key\", \"watermark\", \"commit_seq\", \
\"cursor\", \"updated_time_ms\") VALUES (?, ?, ?, ?, ?)";
pub(crate) const DELETE_REMOTE_CURSOR: &str =
    "DELETE FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" = ?";
pub(crate) const READ_REMOTE_PUSH_ENVELOPES: &str = "\
SELECT \"watermark\", \"cursor\", \"commit_seq\" FROM \"__embedded_remote\" WHERE \
\"identity_key\" = ? AND \"watermark\" >= ? AND \"watermark\" < ? AND \"cursor\" IS NOT NULL \
ORDER BY \"commit_seq\" ASC, \"watermark\" ASC";
pub(crate) const READ_REMOTE_PENDING: &str = "\
SELECT COUNT(*) FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" >= ? \
AND \"watermark\" < ? AND \"cursor\" IS NOT NULL";
pub(crate) const CLEAR_REMOTE: &str =
    "DELETE FROM \"__embedded_remote\" WHERE \"identity_key\" = ?";
pub(crate) fn write_id_mappings(count: usize) -> String {
    let values = values("(?, ?, ?, ?, ?, ?, ?)", count);
    format!(
        "\
INSERT INTO __embedded_id_mappings (identity_key, table_name, local_id, convex_id, state, \
created_time_ms, updated_time_ms) VALUES {values}"
    )
}
pub(crate) const REMOTE_SEED_HAS_STATE: &str = "\
SELECT EXISTS(SELECT 1 FROM __embedded_projections WHERE identity_key = ? LIMIT 1) OR \
EXISTS(SELECT 1 FROM __embedded_id_mappings WHERE identity_key = ? LIMIT 1) OR EXISTS(SELECT \
1 FROM __embedded_dirty_heads WHERE identity_key = ? LIMIT 1)";
