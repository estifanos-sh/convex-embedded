use super::{Plan, Stmt};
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
pub(crate) const MAX_COMMIT_SEQ: Stmt = Stmt::new(
    "\
SELECT MAX(seq) FROM (SELECT COALESCE(MAX(commit_seq), 0) AS seq FROM __embedded_commits \
WHERE identity_key = ? UNION ALL SELECT COALESCE(MAX(updated_commit_seq), 0) AS seq FROM \
__embedded_dirty_heads WHERE identity_key = ? UNION ALL SELECT COALESCE(MAX(commit_seq), 0) \
AS seq FROM __embedded_mutations WHERE identity_key = ? UNION ALL SELECT \
COALESCE(MAX(commit_seq), 0) AS seq FROM __embedded_remote WHERE identity_key = ? AND \
watermark >= 'push_envelope:' AND watermark < 'push_envelope;')",
    Plan::MaxCommitSeq,
);
pub(crate) const CREATE_MUTATIONS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_mutations\" ( \"identity_key\" TEXT NOT NULL, \
\"mutation_id\" TEXT NOT NULL, \"name\" TEXT NOT NULL, \"args\" TEXT NOT NULL, \"status\" \
TEXT NOT NULL, \"result\" TEXT, \"error\" TEXT, \"commit_seq\" INTEGER, PRIMARY KEY \
(\"identity_key\", \"mutation_id\") ) STRICT";
pub(crate) const CREATE_BLOBS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_blobs\" ( \"identity_key\" TEXT NOT NULL, \"key\" \
TEXT NOT NULL, \"bytes\" BLOB NOT NULL, PRIMARY KEY (\"identity_key\", \"key\") ) STRICT";
