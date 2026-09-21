use super::Scope;
use crate::sql;
use crate::store::{
    text_value, ScheduledJob, ScheduledState, StorageError, Value, SCHEDULE_LEASE_MS,
};

#[derive(Clone, Copy)]
pub struct Schedule<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Schedule<'a> {
    #[must_use]
    pub fn lease(&self) -> Lease<'a> {
        Lease { scope: self.scope }
    }

    pub fn write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.schedule_write(job)?;
                txn.origin_schedule_write(job)
            })
        })
    }

    pub fn wake(&self) -> Result<Option<i64>, StorageError> {
        self.scope.run(|txn| {
            let pending = txn.schedule_next_bound(
                sql::schedules::SCHEDULE_NEXT_STATE_DUE,
                ScheduledState::PENDING,
            )?;
            let running = txn
                .schedule_next_bound(
                    sql::schedules::SCHEDULE_NEXT_STATE_LEASE,
                    ScheduledState::RUNNING,
                )?
                .map(|lease| lease.saturating_add(1));
            Ok(match (pending, running) {
                (Some(pending), Some(running)) => Some(pending.min(running)),
                (pending, running) => pending.or(running),
            })
        })
    }

    pub fn list(&self) -> Result<Vec<ScheduledJob>, StorageError> {
        self.scope.run(|txn| {
            let mut out = Vec::new();
            txn.driver.run_rows(
                sql::schedules::READ_SCHEDULES,
                vec![text_value(txn.identity_key)],
                |row| {
                    out.push(crate::types::ScheduledJob::decode(row)?);
                    Ok(())
                },
            )?;
            Ok(out)
        })
    }

    pub fn complete(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.scope.run(|txn| {
            if let Some(job) = txn.schedule_transition(
                job_id,
                ScheduledState::RUNNING,
                ScheduledState::Complete,
                now_ms,
            )? {
                return Ok(Some(job));
            }
            txn.schedule_transition(
                job_id,
                ScheduledState::PENDING,
                ScheduledState::Complete,
                now_ms,
            )
        })
    }

    pub fn fail(&self, job_id: &str, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        self.scope.run(|txn| {
            if let Some(job) = txn.schedule_transition(
                job_id,
                ScheduledState::RUNNING,
                ScheduledState::Failed,
                now_ms,
            )? {
                return Ok(Some(job));
            }
            txn.schedule_transition(
                job_id,
                ScheduledState::PENDING,
                ScheduledState::Failed,
                now_ms,
            )
        })
    }

    pub fn cancel(&self, job_id: &str, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        self.scope.run(|txn| {
            if let Some(job) = txn.schedule_transition(
                job_id,
                ScheduledState::PENDING,
                ScheduledState::Canceled,
                now_ms,
            )? {
                return Ok(Some(job));
            }
            if txn
                .id_read("_scheduled_functions", job_id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned))
                .is_some()
            {
                return txn.schedule_transition(
                    job_id,
                    ScheduledState::COMPLETE,
                    ScheduledState::Canceled,
                    now_ms,
                );
            }
            Ok(None)
        })
    }
}

#[derive(Clone, Copy)]
pub struct Lease<'a> {
    pub(super) scope: Scope<'a>,
}

impl Lease<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self, now_ms: i64) -> Result<Vec<ScheduledJob>, StorageError> {
        self.scope.run(|txn| {
            let mut out = Vec::new();
            txn.driver.run_rows(
                sql::schedules::SCHEDULE_LEASE_READ,
                schedule_lease_params(&txn.identity_key.read(), now_ms),
                |row| {
                    out.push(crate::types::ScheduledJob::decode(row)?);
                    Ok(())
                },
            )?;
            Ok(out)
        })
    }

    pub fn write(&self, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                let mut candidates = Vec::new();
                txn.driver.run_rows(
                    sql::schedules::SCHEDULE_LEASE_READ,
                    schedule_lease_params(&txn.identity_key.read(), now_ms),
                    |row| {
                        candidates.push(crate::types::ScheduledJob::decode(row)?);
                        Ok(())
                    },
                )?;
                let lease_until = now_ms.saturating_add(SCHEDULE_LEASE_MS);
                for candidate in candidates {
                    txn.driver.execute(
                        sql::schedules::WRITE_SCHEDULE_LEASE,
                        vec![
                            text_value(ScheduledState::RUNNING.to_owned()),
                            Value::from_i64(now_ms),
                            Value::from_i64(lease_until),
                            text_value(txn.identity_key),
                            text_value(&candidate.job_id),
                            text_value(ScheduledState::PENDING.to_owned()),
                            Value::from_i64(now_ms),
                            text_value(ScheduledState::RUNNING.to_owned()),
                            Value::from_i64(now_ms),
                        ],
                    )?;
                    if txn.driver.changes() > 0 {
                        let updated = ScheduledJob {
                            state: ScheduledState::Running { lease_until },
                            updated_time: now_ms,
                            ..candidate
                        };
                        txn.origin_schedule_write(&updated)?;
                        return Ok(Some(updated));
                    }
                }
                Ok(None)
            })
        })
    }
}

fn schedule_lease_params(identity_key: &str, now_ms: i64) -> Vec<Value> {
    vec![
        text_value(identity_key),
        text_value(ScheduledState::PENDING.to_owned()),
        Value::from_i64(now_ms),
        text_value(ScheduledState::RUNNING.to_owned()),
        Value::from_i64(now_ms),
    ]
}
