use super::{Plan, Stmt};
pub(super) const REPLICAS: &str = "__embedded_replicas";

pub(crate) const CREATE_REPLICAS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_replicas\" ( \"identity_key\" TEXT NOT NULL, \
\"replica_id\" BLOB NOT NULL, PRIMARY KEY (\"identity_key\") ) STRICT";
pub(crate) const CREATE_ID_MAPPINGS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_id_mappings\" ( \"identity_key\" TEXT NOT NULL, \
\"table_name\" TEXT NOT NULL, \"local_id\" TEXT NOT NULL, \"convex_id\" TEXT, \"state\" TEXT \
NOT NULL, \"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, \
PRIMARY KEY (\"identity_key\", \"table_name\", \"local_id\") ) STRICT";
pub(crate) const CREATE_ID_MAPPINGS_CONVEX_INDEX: &str = "\
CREATE UNIQUE INDEX IF NOT EXISTS \"ux__embedded_id_mappings__convex\" ON \
\"__embedded_id_mappings\" (\"identity_key\", \"table_name\", \"convex_id\") WHERE \
\"convex_id\" IS NOT NULL AND \"state\" <> 'deleted'";
pub(crate) const CREATE_ID_MAPPINGS_DELETED_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS \"ix__embedded_id_mappings__convex_deleted\" ON \
\"__embedded_id_mappings\" (\"identity_key\", \"table_name\", \"convex_id\") WHERE \
\"convex_id\" IS NOT NULL AND \"state\" = 'deleted'";
pub(crate) const CREATE_REMOTE: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_remote\" ( \"identity_key\" TEXT NOT NULL, \
\"watermark\" TEXT NOT NULL, \"commit_seq\" INTEGER NOT NULL, \"cursor\" TEXT, \
\"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \"watermark\") ) STRICT";
pub(crate) const CREATE_REMOTE_PAGE_RECEIPTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_remote_page_receipts\" ( \"identity_key\" TEXT NOT NULL, \
\"subscription\" TEXT NOT NULL, \"page_id\" TEXT NOT NULL, \
PRIMARY KEY (\"identity_key\", \"subscription\") ) STRICT";
pub(crate) const CREATE_REMOTE_PAGE_ATTEMPTS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_remote_page_attempts\" ( \"identity_key\" TEXT NOT NULL, \
\"subscription\" TEXT NOT NULL, \"page_id\" TEXT NOT NULL, \"previous_page_id\" TEXT, \
\"opened_by\" BLOB NOT NULL, \"ready_to_repull\" INTEGER NOT NULL, \
PRIMARY KEY (\"identity_key\", \"subscription\") ) STRICT";
