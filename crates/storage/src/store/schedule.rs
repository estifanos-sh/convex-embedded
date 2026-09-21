use super::{
    text_value, IdMapping, IdMappingContent, ScheduledJob, ScheduledState, StorageError, Txn, Value,
};

impl Txn<'_> {
    pub(super) fn schedule_transition(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.atomic(|| {
            let updated = self.schedule_state(job_id, expected, state, now_ms)?;
            if let Some(updated) = &updated {
                self.origin_schedule_write(updated)?;
            }
            Ok(updated)
        })
    }

    pub(super) fn schedule_write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.driver.execute(
            self.sql.schedules().write_schedule(),
            vec![
                text_value(self.identity_key),
                text_value(&job.job_id),
                text_value(job.kind.as_str()),
                text_value(&job.name),
                text_value(&job.args),
                Value::from_i64(job.due_time),
                text_value(job.state.as_str()),
                job.state.lease_until().map_or(Value::Null, Value::from_i64),
                Value::from_i64(job.created_time),
                Value::from_i64(job.updated_time),
            ],
        )
    }

    pub(super) fn schedule_next_bound(
        &self,
        statement: &str,
        state: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.driver
            .run_row(
                statement,
                vec![text_value(self.identity_key), text_value(state)],
                |row| row.optional_int(0),
            )
            .map(Option::flatten)
    }

    pub(super) fn schedule_remote_complete(
        &self,
        mappings: &[crate::types::RemoteScheduleMapping],
        now_ms: i64,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let table = "_scheduled_functions";
        let mut completed = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let job_id = &mapping.local_id;
            let convex_id = &mapping.server_id;
            let existing_mapping = self.id_read(table, job_id)?;
            if let Some(mapping) = &existing_mapping {
                if mapping.convex_id() != Some(convex_id) {
                    return Err(StorageError::Unsatisfiable(
                        "local schedule id is already bound to a different hosted id".to_owned(),
                    ));
                }
            }

            let current = self.driver.run_row(
                self.sql.schedules().read_schedule(),
                vec![text_value(self.identity_key), text_value(job_id)],
                crate::types::ScheduledJob::decode,
            )?;
            let Some(current) = current else {
                return Err(StorageError::Unsatisfiable(
                    "remote schedule completion references an unknown local job".to_owned(),
                ));
            };
            match &current.state {
                ScheduledState::Pending | ScheduledState::Running { .. } => {
                    self.driver.execute(
                        self.sql.schedules().write_schedule_state(),
                        vec![
                            text_value(ScheduledState::Complete.as_str().to_owned()),
                            Value::from_i64(now_ms),
                            Value::Null,
                            text_value(self.identity_key),
                            text_value(job_id),
                            text_value(current.state.as_str()),
                        ],
                    )?;
                    if self.driver.changes() == 0 {
                        return Err(StorageError::Unsatisfiable(
                            "remote schedule state changed during completion".to_owned(),
                        ));
                    }
                }
                ScheduledState::Complete if existing_mapping.is_some() => {}
                ScheduledState::Canceled => {}
                _ => {
                    return Err(StorageError::Unsatisfiable(format!(
                        "cannot remotely complete schedule in {} state",
                        current.state.as_str()
                    )));
                }
            }

            if existing_mapping.is_none() {
                let mapping = IdMapping {
                    table: table.to_owned(),
                    local_id: job_id.clone(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: convex_id.clone(),
                    },
                    created_time: now_ms,
                    updated_time: now_ms,
                };
                self.id_write(&mapping)?;
                self.origin_id_mapping_write(&mapping)?;
            }
            let job = self
                .driver
                .run_row(
                    self.sql.schedules().read_schedule(),
                    vec![text_value(self.identity_key), text_value(job_id)],
                    crate::types::ScheduledJob::decode,
                )?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("completed remote schedule disappeared".to_owned())
                })?;
            self.origin_schedule_write(&job)?;
            completed.push(job);
        }
        Ok(completed)
    }

    pub(super) fn schedule_fail(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Failed,
            now_ms,
        )? {
            self.origin_schedule_write(&job)?;
            return Ok(Some(job));
        }
        let job = self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
        )?;
        if let Some(job) = &job {
            self.origin_schedule_write(job)?;
        }
        Ok(job)
    }

    fn schedule_state(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.driver.execute(
            self.sql.schedules().write_schedule_state(),
            vec![
                text_value(state.as_str()),
                Value::from_i64(now_ms),
                Value::Null,
                text_value(self.identity_key),
                text_value(job_id),
                text_value(expected),
            ],
        )?;
        if self.driver.changes() == 0 {
            return Ok(None);
        }
        self.driver.run_row(
            self.sql.schedules().read_schedule(),
            vec![text_value(self.identity_key), text_value(job_id)],
            crate::types::ScheduledJob::decode,
        )
    }
}
