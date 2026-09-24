pub(crate) const CREATE_SCHEDULES: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_schedules\" ( \"identity_key\" TEXT NOT NULL, \
\"job_id\" TEXT NOT NULL, \"kind\" TEXT NOT NULL, \"name\" TEXT NOT NULL, \"args\" TEXT NOT \
NULL, \"due_time_ms\" INTEGER NOT NULL, \"state\" TEXT NOT NULL, \"lease_until_ms\" INTEGER, \
\"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY \
(\"identity_key\", \"job_id\") ) STRICT";
pub(crate) const WRITE_SCHEDULE: &str = "\
REPLACE INTO \"__embedded_schedules\" (\"identity_key\", \"job_id\", \"kind\", \"name\", \
\"args\", \"due_time_ms\", \"state\", \"lease_until_ms\", \"created_time_ms\", \
\"updated_time_ms\") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const SCHEDULE_LEASE_READ: &str = "\
SELECT \"job_id\", \"kind\", \"name\", \"args\", \"due_time_ms\", \"state\", \
\"lease_until_ms\", \"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_schedules\" \
WHERE \"identity_key\" = ? AND ((\"state\" = ? AND \"due_time_ms\" <= ?) OR (\"state\" = ? \
AND \"lease_until_ms\" < ?)) ORDER BY \"due_time_ms\" ASC, \"job_id\" ASC";
pub(crate) const READ_SCHEDULES: &str = "\
SELECT \"job_id\", \"kind\", \"name\", \"args\", \"due_time_ms\", \"state\", \
\"lease_until_ms\", \"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_schedules\" \
WHERE \"identity_key\" = ? ORDER BY \"due_time_ms\" ASC, \"job_id\" ASC";
pub(crate) const READ_SCHEDULE: &str = "\
SELECT \"job_id\", \"kind\", \"name\", \"args\", \"due_time_ms\", \"state\", \
\"lease_until_ms\", \"created_time_ms\", \"updated_time_ms\" FROM \"__embedded_schedules\" \
INDEXED BY sqlite_autoindex___embedded_schedules_1 WHERE \"identity_key\" = ? AND \"job_id\" \
= ?";
pub(crate) const WRITE_SCHEDULE_STATE: &str = "\
UPDATE \"__embedded_schedules\" SET \"state\" = ?, \"updated_time_ms\" = ?, \
\"lease_until_ms\" = ? WHERE \"identity_key\" = ? AND \"job_id\" = ? AND \"state\" = ?";
pub(crate) const WRITE_SCHEDULE_LEASE: &str = "\
UPDATE \"__embedded_schedules\" SET \"state\" = ?, \"updated_time_ms\" = ?, \
\"lease_until_ms\" = ? WHERE \"identity_key\" = ? AND \"job_id\" = ? AND ((\"state\" = ? AND \
\"due_time_ms\" <= ?) OR (\"state\" = ? AND \"lease_until_ms\" < ?))";
pub(crate) const CREATE_SCHEDULES_STATE_INDEX: &str = "\
CREATE INDEX \"ix__embedded_schedules__by_state_due\" ON \"__embedded_schedules\" \
(\"identity_key\", \"state\", \"due_time_ms\", \"lease_until_ms\")";
pub(crate) const SCHEDULE_NEXT_STATE_DUE: &str = "\
SELECT MIN(\"due_time_ms\") FROM \"__embedded_schedules\" WHERE \"identity_key\" = ? AND \
\"state\" = ?";
pub(crate) const SCHEDULE_NEXT_STATE_LEASE: &str = "\
SELECT MIN(\"lease_until_ms\") FROM \"__embedded_schedules\" WHERE \"identity_key\" = ? AND \
\"state\" = ?";
pub(crate) const CLEAR_SCHEDULES: &str =
    "DELETE FROM \"__embedded_schedules\" WHERE \"identity_key\" = ?";
