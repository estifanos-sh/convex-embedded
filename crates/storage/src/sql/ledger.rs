pub(crate) const META: &str = "__embedded_meta";

pub(crate) const CREATE_COMMITS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_commits\" ( \"identity_key\" TEXT NOT NULL, \
\"commit_seq\" INTEGER NOT NULL, \"source\" TEXT NOT NULL, \"mutation_id\" TEXT, \
\"changed_tables\" TEXT NOT NULL, PRIMARY KEY (\"identity_key\", \"commit_seq\") ) STRICT";
pub(crate) const CREATE_COMMITS_MUTATION_INDEX: &str = "\
CREATE UNIQUE INDEX IF NOT EXISTS \"ux__embedded_commits__mutation\" ON \
\"__embedded_commits\" (\"identity_key\", \"mutation_id\") WHERE \"mutation_id\" IS NOT NULL";
pub(crate) const CREATE_META: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_meta\" ( \"identity_key\" TEXT NOT NULL, \"key\" \
TEXT NOT NULL, \"value\" TEXT NOT NULL, PRIMARY KEY (\"identity_key\", \"key\") ) STRICT";
pub(crate) const READ_META: &str =
    "SELECT \"value\" FROM \"__embedded_meta\" WHERE \"identity_key\" = ? AND \"key\" = ?";
pub(crate) const WRITE_META: &str =
    "REPLACE INTO \"__embedded_meta\" (\"identity_key\", \"key\", \"value\") VALUES (?, ?, ?)";
pub(crate) const WRITE_COMMIT: &str = "\
INSERT INTO \"__embedded_commits\" (\"identity_key\", \"commit_seq\", \"source\", \
\"mutation_id\", \"changed_tables\") VALUES (?, ?, ?, ?, ?)";
pub(crate) const MAX_COMMIT_SEQ: &str = "\
SELECT MAX(seq) FROM (SELECT COALESCE(MAX(commit_seq), 0) AS seq FROM __embedded_commits \
WHERE identity_key = ? UNION ALL SELECT COALESCE(MAX(updated_commit_seq), 0) AS seq FROM \
__embedded_dirty_heads WHERE identity_key = ? UNION ALL SELECT COALESCE(MAX(commit_seq), 0) \
AS seq FROM __embedded_mutations WHERE identity_key = ? UNION ALL SELECT \
COALESCE(MAX(commit_seq), 0) AS seq FROM __embedded_remote WHERE identity_key = ? AND \
watermark >= 'push_envelope:' AND watermark < 'push_envelope;')";
pub(crate) const COMMIT_HAS: &str =
    "SELECT 1 FROM \"__embedded_commits\" WHERE \"identity_key\" = ? AND \"commit_seq\" = ?";
pub(crate) const DIRTY_HEAD_COMMIT_HAS: &str = "\
SELECT 1 FROM \"__embedded_dirty_heads\" WHERE \"identity_key\" = ? AND \
\"updated_commit_seq\" = ?";
pub(crate) const MUTATION_COMMIT_HAS: &str =
    "SELECT 1 FROM \"__embedded_mutations\" WHERE \"identity_key\" = ? AND \"commit_seq\" = ?";
pub(crate) const DELETE_COMMITS: &str =
    "DELETE FROM \"__embedded_commits\" WHERE \"identity_key\" = ? AND \"commit_seq\" <= ?";
pub(crate) const CLEAR_COMMITS: &str =
    "DELETE FROM \"__embedded_commits\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_MUTATIONS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_mutations\" ( \"identity_key\" TEXT NOT NULL, \
\"mutation_id\" TEXT NOT NULL, \"name\" TEXT NOT NULL, \"args\" TEXT NOT NULL, \"status\" \
TEXT NOT NULL, \"result\" TEXT, \"error\" TEXT, \"commit_seq\" INTEGER, PRIMARY KEY \
(\"identity_key\", \"mutation_id\") ) STRICT";
pub(crate) const WRITE_MUTATION: &str = "\
INSERT INTO \"__embedded_mutations\" (\"identity_key\", \"mutation_id\", \"name\", \"args\", \
\"status\") VALUES (?, ?, ?, ?, ?)";
pub(crate) const WRITE_COMMITTED_MUTATION_OK: &str = "\
INSERT INTO \"__embedded_mutations\" (\"identity_key\", \"mutation_id\", \"name\", \"args\", \
\"status\", \"result\", \"commit_seq\") VALUES (?, ?, ?, ?, ?, ?, ?)";
pub(crate) const WRITE_FAILED_MUTATION: &str = "\
INSERT INTO \"__embedded_mutations\" (\"identity_key\", \"mutation_id\", \"name\", \"args\", \
\"status\", \"result\", \"error\", \"commit_seq\") VALUES (?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const READ_MUTATION: &str = "\
SELECT \"mutation_id\", \"status\", \"result\", \"error\", \"commit_seq\" FROM \
\"__embedded_mutations\" WHERE \"identity_key\" = ? AND \"mutation_id\" = ?";
pub(crate) const READ_MUTATION_CALL: &str = "\
SELECT \"name\", \"args\" FROM \"__embedded_mutations\" WHERE \"identity_key\" = ? AND \
\"mutation_id\" = ?";
pub(crate) const FAIL_MUTATION: &str = "\
UPDATE \"__embedded_mutations\" SET \"status\" = ?, \"error\" = ?, \"result\" = NULL, \
\"commit_seq\" = NULL WHERE \"identity_key\" = ? AND \"mutation_id\" = ? AND \"status\" <> ?";
pub(crate) const COMMIT_MUTATION: &str = "\
UPDATE \"__embedded_mutations\" SET \"status\" = ?, \"result\" = ?, \"error\" = NULL, \
\"commit_seq\" = ? WHERE \"identity_key\" = ? AND \"mutation_id\" = ? AND \"status\" = ?";
pub(crate) const DELETE_MUTATIONS: &str = "\
DELETE FROM \"__embedded_mutations\" WHERE \"identity_key\" = ? AND \"commit_seq\" IS NOT \
NULL AND \"commit_seq\" <= ?";
pub(crate) const CLEAR_MUTATIONS: &str =
    "DELETE FROM \"__embedded_mutations\" WHERE \"identity_key\" = ?";
pub(crate) const CREATE_BLOBS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_blobs\" ( \"identity_key\" TEXT NOT NULL, \"key\" \
TEXT NOT NULL, \"bytes\" BLOB NOT NULL, PRIMARY KEY (\"identity_key\", \"key\") ) STRICT";
pub(crate) const READ_BLOB: &str =
    "SELECT \"bytes\" FROM \"__embedded_blobs\" WHERE \"identity_key\" = ? AND \"key\" = ?";
pub(crate) const WRITE_BLOB: &str =
    "REPLACE INTO \"__embedded_blobs\" (\"identity_key\", \"key\", \"bytes\") VALUES (?, ?, ?)";
pub(crate) const DELETE_BLOB: &str =
    "DELETE FROM \"__embedded_blobs\" WHERE \"identity_key\" = ? AND \"key\" = ?";
pub(crate) const CLEAR_BLOBS: &str = "DELETE FROM \"__embedded_blobs\" WHERE \"identity_key\" = ?";
