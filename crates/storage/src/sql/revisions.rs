use super::{Plan, Stmt};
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
