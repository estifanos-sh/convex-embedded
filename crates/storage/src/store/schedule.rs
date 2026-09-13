use super::{
    lock, optional_int_at, row_to_scheduled_job, schedule_lease_params, sql, text_value,
    EmbeddedStore, IdMapping, IdMappingContent, ScheduledJob, ScheduledState, StorageError, Value,
    SCHEDULE_LEASE_MS,
};

impl EmbeddedStore {
    pub fn schedule_write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.schedule_write_unlocked(job)?;
            self.origin_schedule_write_unlocked(job)
        })
    }

    pub(super) fn schedule_write_unlocked(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.driver.execute(
            sql::schedules::write_schedule(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(job.job_id.clone()),
                text_value(job.kind.as_str().to_owned()),
                text_value(job.name.clone()),
                text_value(job.args.clone()),
                Value::from_i64(job.due_time),
                text_value(job.state.as_str().to_owned()),
                job.state.lease_until().map_or(Value::Null, Value::from_i64),
                Value::from_i64(job.created_time),
                Value::from_i64(job.updated_time),
            ],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn schedule_lease_read(&self, now_ms: i64) -> Result<Vec<ScheduledJob>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::schedules::schedule_lease_read(),
            schedule_lease_params(&self.identity_key.clone(), now_ms),
            |row| {
                out.push(row_to_scheduled_job(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// The next instant the scheduler pump has anything to do: the earliest `due_time` still
    /// pending, or the earliest expiring lease of a running job, whichever comes first. `None`
    /// means no job is actionable and the pump can park.
    ///
    /// This exists so the pump stops reading the whole table to learn one timestamp. Terminal rows
    /// are never removed — they are durable status the devtools scheduler view and the remote
    /// completion path both read — so the table only grows, and a full read made every pump cycle
    /// cost the store's whole scheduling history while holding the global operation lock.
    /// Both statements seek `ix__embedded_schedules__by_state_due`, so the cost tracks the
    /// actionable set rather than the lifetime job count.
    ///
    /// A running lease answers one millisecond after it expires, matching `schedule_lease_read`,
    /// which reclaims a lease only once `lease_until_ms` is strictly behind the clock.
    pub fn schedule_wake_read(&self) -> Result<Option<i64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let pending = self.schedule_next_bound_unlocked(
            sql::schedules::schedule_next_state_due(),
            ScheduledState::PENDING,
        )?;
        let running = self
            .schedule_next_bound_unlocked(
                sql::schedules::schedule_next_state_lease(),
                ScheduledState::RUNNING,
            )?
            .map(|lease| lease.saturating_add(1));
        Ok(match (pending, running) {
            (Some(pending), Some(running)) => Some(pending.min(running)),
            (pending, running) => pending.or(running),
        })
    }

    pub(super) fn schedule_next_bound_unlocked(
        &self,
        statement: &str,
        state: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.driver
            .run_row(
                statement,
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(state.to_owned()),
                ],
                |row| optional_int_at(row, 0),
            )
            .map(Option::flatten)
    }

    pub fn schedule_read(&self) -> Result<Vec<ScheduledJob>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::schedules::read_schedules(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                out.push(row_to_scheduled_job(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn schedule_lease_write(&self, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let mut candidates = Vec::new();
            self.driver.run_rows(
                sql::schedules::schedule_lease_read(),
                schedule_lease_params(&self.identity_key.clone(), now_ms),
                |row| {
                    candidates.push(row_to_scheduled_job(row)?);
                    Ok(())
                },
            )?;
            let lease_until = now_ms.saturating_add(SCHEDULE_LEASE_MS);
            for candidate in candidates {
                self.driver.execute(
                    sql::schedules::write_schedule_lease(),
                    vec![
                        text_value(ScheduledState::RUNNING.to_owned()),
                        Value::from_i64(now_ms),
                        Value::from_i64(lease_until),
                        text_value(self.identity_key.clone()),
                        text_value(candidate.job_id.clone()),
                        text_value(ScheduledState::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        text_value(ScheduledState::RUNNING.to_owned()),
                        Value::from_i64(now_ms),
                    ],
                )?;
                if self.driver.changes() > 0 {
                    let updated = ScheduledJob {
                        state: ScheduledState::Running { lease_until },
                        updated_time: now_ms,
                        ..candidate
                    };
                    self.origin_schedule_write_unlocked(&updated)?;
                    return Ok(Some(updated));
                }
            }
            Ok(None)
        })
    }

    pub fn schedule_complete(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Complete,
            now_ms,
        )? {
            return Ok(Some(job));
        }
        self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Complete,
            now_ms,
        )
    }

    pub(super) fn schedule_remote_complete_unlocked(
        &self,
        mappings: &[crate::types::RemoteScheduleMapping],
        now_ms: i64,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let table = "_scheduled_functions";
        let mut completed = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let job_id = &mapping.local_id;
            let convex_id = &mapping.server_id;
            let existing_mapping = self.id_read_unlocked(table, job_id)?;
            if let Some(mapping) = &existing_mapping {
                if mapping.convex_id() != Some(convex_id) {
                    return Err(StorageError::Unsatisfiable(
                        "local schedule id is already bound to a different hosted id".to_owned(),
                    ));
                }
            }

            let current = self.driver.run_row(
                sql::schedules::read_schedule(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(job_id.clone()),
                ],
                row_to_scheduled_job,
            )?;
            let Some(current) = current else {
                return Err(StorageError::Unsatisfiable(
                    "remote schedule completion references an unknown local job".to_owned(),
                ));
            };
            match &current.state {
                ScheduledState::Pending | ScheduledState::Running { .. } => {
                    self.driver.execute(
                        sql::schedules::write_schedule_state(),
                        vec![
                            text_value(ScheduledState::Complete.as_str().to_owned()),
                            Value::from_i64(now_ms),
                            Value::Null,
                            text_value(self.identity_key.clone()),
                            text_value(job_id.clone()),
                            text_value(current.state.as_str().to_owned()),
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
                self.id_write_unlocked(&mapping)?;
                self.origin_id_mapping_write_unlocked(&mapping)?;
            }
            let job = self
                .driver
                .run_row(
                    sql::schedules::read_schedule(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(job_id.clone()),
                    ],
                    row_to_scheduled_job,
                )?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("completed remote schedule disappeared".to_owned())
                })?;
            self.origin_schedule_write_unlocked(&job)?;
            completed.push(job);
        }
        Ok(completed)
    }

    pub fn schedule_fail(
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
            return Ok(Some(job));
        }
        self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
        )
    }

    pub(super) fn schedule_fail_unlocked(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state_unlocked(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Failed,
            now_ms,
        )? {
            self.origin_schedule_write_unlocked(&job)?;
            return Ok(Some(job));
        }
        let job = self.schedule_state_unlocked(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
        )?;
        if let Some(job) = &job {
            self.origin_schedule_write_unlocked(job)?;
        }
        Ok(job)
    }

    pub fn schedule_cancel(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Canceled,
            now_ms,
        )? {
            return Ok(Some(job));
        }
        if self
            .id_read("_scheduled_functions", job_id)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned))
            .is_some()
        {
            return self.schedule_state(
                job_id,
                ScheduledState::COMPLETE,
                ScheduledState::Canceled,
                now_ms,
            );
        }
        Ok(None)
    }

    pub(super) fn schedule_state(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let updated = self.schedule_state_unlocked(job_id, expected, state, now_ms)?;
            if let Some(updated) = &updated {
                self.origin_schedule_write_unlocked(updated)?;
            }
            Ok(updated)
        })
    }

    pub(super) fn schedule_state_unlocked(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.driver.execute(
            sql::schedules::write_schedule_state(),
            vec![
                text_value(state.as_str().to_owned()),
                Value::from_i64(now_ms),
                Value::Null,
                text_value(self.identity_key.clone()),
                text_value(job_id.to_owned()),
                text_value(expected.to_owned()),
            ],
        )?;
        if self.driver.changes() == 0 {
            return Ok(None);
        }
        self.driver.run_row(
            sql::schedules::read_schedule(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(job_id.to_owned()),
            ],
            row_to_scheduled_job,
        )
    }
}
