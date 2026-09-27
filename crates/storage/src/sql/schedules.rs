pub(crate) const CREATE_SCHEDULES: &str = "\
CREATE TABLE IF NOT EXISTS \"__embedded_schedules\" ( \"identity_key\" TEXT NOT NULL, \
\"job_id\" TEXT NOT NULL, \"kind\" TEXT NOT NULL, \"name\" TEXT NOT NULL, \"args\" TEXT NOT \
NULL, \"due_time_ms\" INTEGER NOT NULL, \"state\" TEXT NOT NULL, \"lease_until_ms\" INTEGER, \
\"created_time_ms\" INTEGER NOT NULL, \"updated_time_ms\" INTEGER NOT NULL, PRIMARY KEY \
(\"identity_key\", \"job_id\") ) STRICT";
pub(crate) const CREATE_SCHEDULES_STATE_INDEX: &str = "\
CREATE INDEX \"ix__embedded_schedules__by_state_due\" ON \"__embedded_schedules\" \
(\"identity_key\", \"state\", \"due_time_ms\", \"lease_until_ms\")";
