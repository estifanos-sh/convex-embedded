pub(crate) const CREATE_FILES: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_files\" ( \"identity_key\" TEXT NOT NULL, \
\"local_storage_id\" TEXT NOT NULL, \"sha256\" TEXT NOT NULL, \"size\" INTEGER NOT NULL, \
\"content_type\" TEXT, \"source\" TEXT, \"created_time_ms\" INTEGER NOT NULL, \
\"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \"local_storage_id\") ) \
STRICT";
pub(crate) const WRITE_FILE: &str = "\
REPLACE INTO \"__embedded_files\" (\"identity_key\", \"local_storage_id\", \"sha256\", \
\"size\", \"content_type\", \"source\", \"created_time_ms\", \"updated_time_ms\") VALUES (?, \
?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_FILE: &str = "\
SELECT \"local_storage_id\", \"sha256\", \"size\", \"content_type\", \"source\", \
\"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_files\" WHERE \"identity_key\" = \
? AND \"local_storage_id\" = ?";
pub(crate) const DELETE_FILE: &str =
    "DELETE FROM \"__embedded_files\" WHERE \"identity_key\" = ? AND \"local_storage_id\" = ?";
pub(crate) const CLEAR_FILES: &str = "DELETE FROM \"__embedded_files\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_UPLOADS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_uploads\" ( \"identity_key\" TEXT NOT NULL, \
\"local_storage_id\" TEXT NOT NULL, \"sha256\" TEXT NOT NULL, \"size\" INTEGER NOT NULL, \
\"content_type\" TEXT, \"state\" TEXT NOT NULL, \"owner\" TEXT, \"lease_until_ms\" INTEGER, \
\"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY \
(\"identity_key\", \"local_storage_id\") ) STRICT";
pub(crate) const WRITE_UPLOAD: &str = "\
INSERT INTO \"__embedded_uploads\" (\"identity_key\", \"local_storage_id\", \"sha256\", \
\"size\", \"content_type\", \"state\", \"owner\", \"lease_until_ms\", \"created_time_ms\", \
\"updated_time_ms\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_UPLOADS: &str = "\
SELECT \"local_storage_id\", \"sha256\", \"size\", \"content_type\", \"state\", \"owner\", \
\"lease_until_ms\", \"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_uploads\" \
WHERE \"identity_key\" = ? ORDER BY \"created_time_ms\" ASC, \"local_storage_id\" ASC";
pub(crate) const UPLOADS_HAS: &str =
    "SELECT 1 FROM \"__embedded_uploads\" WHERE \"identity_key\" = ?";
pub(crate) const READ_UPLOAD_PENDING: &str =
    "SELECT COUNT(*) FROM \"__embedded_uploads\" WHERE \"identity_key\" = ?";
pub(crate) const READ_UPLOAD: &str = "\
SELECT \"local_storage_id\", \"sha256\", \"size\", \"content_type\", \"state\", \"owner\", \
\"lease_until_ms\", \"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_uploads\" \
WHERE \"identity_key\" = ? AND \"local_storage_id\" = ?";
pub(crate) const UPLOAD_LEASE_PENDING_READ: &str = "\
SELECT \"local_storage_id\", \"sha256\", \"size\", \"content_type\", \"state\", \"owner\", \
\"lease_until_ms\", \"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_uploads\" \
WHERE \"identity_key\" = ? AND (\"state\" = ? OR \"lease_until_ms\" IS NULL OR \
\"lease_until_ms\" <= ?) ORDER BY \"created_time_ms\" ASC, \"local_storage_id\" ASC LIMIT ?";
pub(crate) const UPLOAD_LEASE_NEXT_CLAIMED_WRITE: &str = "\
UPDATE \"__embedded_uploads\" SET \"state\" = ?, \"owner\" = ?, \"lease_until_ms\" = ?, \
\"updated_time_ms\" = ? WHERE \"identity_key\" = ? AND \"local_storage_id\" = ? AND \
(\"state\" = ? OR \"lease_until_ms\" IS NULL OR \"lease_until_ms\" <= ?)";
pub(crate) const UPLOAD_LEASE_CLAIMED_WRITE: &str = "\
UPDATE \"__embedded_uploads\" SET \"lease_until_ms\" = ?, \"updated_time_ms\" = ? WHERE \
\"identity_key\" = ? AND \"local_storage_id\" = ? AND \"owner\" = ? AND \"state\" = ?";
pub(crate) const UPLOAD_LEASE_PENDING_WRITE: &str = "\
UPDATE \"__embedded_uploads\" SET \"state\" = ?, \"owner\" = NULL, \"lease_until_ms\" = \
NULL, \"updated_time_ms\" = ? WHERE \"identity_key\" = ? AND \"local_storage_id\" = ? AND \
\"owner\" = ?";
pub(crate) const DELETE_UPLOAD: &str =
    "DELETE FROM \"__embedded_uploads\" WHERE \"identity_key\" = ? AND \"local_storage_id\" = ?";
pub(crate) const COMPLETE_UPLOAD: &str = "\
DELETE FROM \"__embedded_uploads\" WHERE \"identity_key\" = ? AND \"local_storage_id\" = ? \
AND \"owner\" = ? AND \"state\" = ?";
pub(crate) const CLEAR_UPLOADS: &str =
    "DELETE FROM \"__embedded_uploads\" WHERE \"identity_key\" = ?";
