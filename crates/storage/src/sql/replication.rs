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
\"updated_time_ms\" FROM \"__embedded_id_mappings\" INDEXED BY \
ux__embedded_id_mappings__convex WHERE \"identity_key\" = ? AND \"table_name\" = ? AND \
\"convex_id\" = ? AND \"convex_id\" IS NOT NULL AND \"state\" <> 'deleted'";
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
/// Queued pushes by the commit they carry, so a field's pending groups find their own push without
/// reading the queue.
pub(crate) const CREATE_REMOTE_QUEUED_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_remote__queued\" ON \"__embedded_remote\" \
(\"identity_key\", \"commit_seq\", \"updated_time_ms\") WHERE \"cursor\" IS NOT NULL";
pub(crate) const READ_REMOTE_CURSOR: &str = "\
SELECT \"cursor\" FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" = \
?";
pub(crate) const READ_REMOTE_COMMIT_SEQ: &str = "\
SELECT \"commit_seq\" FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \
\"watermark\" = ?";
pub(crate) const WRITE_REMOTE_CURSOR: &str = "\
REPLACE INTO \"__embedded_remote\" (\"identity_key\", \"watermark\", \"commit_seq\", \
\"cursor\", \"updated_time_ms\") VALUES (?, ?, ?, ?, ?)";
pub(crate) const DELETE_REMOTE_CURSOR: &str =
    "DELETE FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" = ?";
pub(crate) const READ_REMOTE_PUSH_ENVELOPE: &str = "\
SELECT \"commit_seq\", \"cursor\" FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \
\"watermark\" = ?";
pub(crate) const READ_REMOTE_PUSH_ENVELOPES: &str = "\
SELECT \"watermark\", \"cursor\", \"commit_seq\" FROM \"__embedded_remote\" WHERE \
\"identity_key\" = ? AND \"watermark\" >= ? AND \"watermark\" < ? AND \"cursor\" IS NOT NULL \
ORDER BY \"commit_seq\" ASC, \"watermark\" ASC";
pub(crate) const READ_REMOTE_PENDING: &str = "\
SELECT COUNT(*) FROM \"__embedded_remote\" WHERE \"identity_key\" = ? AND \"watermark\" >= ? \
AND \"watermark\" < ? AND \"cursor\" IS NOT NULL";
pub(crate) const CLEAR_REMOTE: &str =
    "DELETE FROM \"__embedded_remote\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_REMOTE_PAGE_RECEIPTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_remote_page_receipts\" ( \"identity_key\" TEXT NOT NULL, \
\"subscription\" TEXT NOT NULL, \"page_id\" TEXT NOT NULL, \
PRIMARY KEY (\"identity_key\", \"subscription\") ) STRICT";
pub(crate) const READ_REMOTE_PAGE_RECEIPT: &str = "\
SELECT \"page_id\" FROM \"__embedded_remote_page_receipts\" WHERE \
\"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const WRITE_REMOTE_PAGE_RECEIPT: &str = "\
INSERT INTO \"__embedded_remote_page_receipts\" (\"identity_key\", \"subscription\", \
\"page_id\") VALUES (?, ?, ?) ON CONFLICT (\"identity_key\", \"subscription\") \
DO UPDATE SET \"page_id\" = excluded.\"page_id\"";
pub(crate) const DELETE_REMOTE_PAGE_RECEIPT: &str = "\
DELETE FROM \"__embedded_remote_page_receipts\" WHERE \"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const CLEAR_REMOTE_PAGE_RECEIPTS: &str = "\
DELETE FROM \"__embedded_remote_page_receipts\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_REMOTE_PAGE_ATTEMPTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_remote_page_attempts\" ( \"identity_key\" TEXT NOT NULL, \
\"subscription\" TEXT NOT NULL, \"page_id\" TEXT NOT NULL, \"previous_page_id\" TEXT, \
\"opened_by\" BLOB NOT NULL, \"ready_to_repull\" INTEGER NOT NULL, \
PRIMARY KEY (\"identity_key\", \"subscription\") ) STRICT";
pub(crate) const READ_REMOTE_PAGE_ATTEMPT: &str = "\
SELECT \"subscription\", \"page_id\", \"previous_page_id\", \"opened_by\", \"ready_to_repull\" FROM \"__embedded_remote_page_attempts\" WHERE \
\"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const READ_REMOTE_PAGE_ATTEMPTS: &str = "\
SELECT \"subscription\", \"page_id\", \"previous_page_id\", \"opened_by\", \"ready_to_repull\" FROM \
\"__embedded_remote_page_attempts\" WHERE \"identity_key\" = ? AND \"subscription\" > ? ORDER BY \"subscription\" LIMIT ?";
pub(crate) const READ_UNRESOLVED_REMOTE_PAGE_ATTEMPT: &str = "\
SELECT a.\"subscription\", a.\"page_id\", a.\"previous_page_id\", a.\"opened_by\", a.\"ready_to_repull\" FROM \
\"__embedded_remote_page_attempts\" AS a LEFT JOIN \"__embedded_remote_page_receipts\" AS r \
ON r.\"identity_key\" = a.\"identity_key\" AND r.\"subscription\" = a.\"subscription\" \
WHERE a.\"identity_key\" = ? AND (r.\"page_id\" IS NULL OR r.\"page_id\" <> a.\"page_id\") \
ORDER BY a.\"subscription\" LIMIT 1";
pub(crate) const WRITE_REMOTE_PAGE_ATTEMPT: &str = "\
INSERT INTO \"__embedded_remote_page_attempts\" (\"identity_key\", \"subscription\", \
\"page_id\", \"previous_page_id\", \"opened_by\", \"ready_to_repull\") VALUES (?, ?, ?, ?, ?, 0) \
ON CONFLICT (\"identity_key\", \"subscription\") DO UPDATE SET \
\"page_id\" = excluded.\"page_id\", \"previous_page_id\" = excluded.\"previous_page_id\", \
\"opened_by\" = excluded.\"opened_by\", \"ready_to_repull\" = 0";
pub(crate) const READY_REMOTE_PAGE_ATTEMPT: &str = "\
UPDATE \"__embedded_remote_page_attempts\" SET \"opened_by\" = ?, \"ready_to_repull\" = 1 \
WHERE \"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const DELETE_REMOTE_PAGE_ATTEMPT: &str = "\
DELETE FROM \"__embedded_remote_page_attempts\" WHERE \"identity_key\" = ? AND \"subscription\" = ?";
pub(crate) const CLEAR_REMOTE_PAGE_ATTEMPTS: &str = "\
DELETE FROM \"__embedded_remote_page_attempts\" WHERE \"identity_key\" = ?";
