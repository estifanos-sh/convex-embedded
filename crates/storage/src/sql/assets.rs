pub(crate) const CREATE_FILES: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_files\" ( \"identity_key\" TEXT NOT NULL, \
\"local_storage_id\" TEXT NOT NULL, \"sha256\" TEXT NOT NULL, \"size\" INTEGER NOT NULL, \
\"content_type\" TEXT, \"source\" TEXT, \"created_time_ms\" INTEGER NOT NULL, \
\"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY (\"identity_key\", \"local_storage_id\") ) \
STRICT";
pub(crate) const CREATE_UPLOADS: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_uploads\" ( \"identity_key\" TEXT NOT NULL, \
\"local_storage_id\" TEXT NOT NULL, \"sha256\" TEXT NOT NULL, \"size\" INTEGER NOT NULL, \
\"content_type\" TEXT, \"state\" TEXT NOT NULL, \"owner\" TEXT, \"lease_until_ms\" INTEGER, \
\"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY \
(\"identity_key\", \"local_storage_id\") ) STRICT";
