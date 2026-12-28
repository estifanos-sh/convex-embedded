pub(crate) mod view;

use super::documents::Carry;
use super::{ScheduledFunctionKind, ScheduledJob, ScheduledState, StorageError, Txn};
use crate::keyspace::Keys;
use crate::keyspace::schedules::SCHEDULED_FUNCTIONS;
use crate::types::{IdMap, IdMappingContent, JobCompletion, Lease};

const TRANSIENT: &str = "Transient error while executing action";

struct Turn<'a> {
    admits: &'a dyn Fn(&ScheduledState) -> bool,
    to: ScheduledState,
    error: Option<&'a str>,
}

impl Turn<'_> {
    fn on(&self, job: ScheduledJob, now_ms: i64) -> Option<ScheduledJob> {
        (self.admits)(&job.state).then(|| ScheduledJob {
            state: self.to,
            updated_time: now_ms,
            error: self.error.map(str::to_owned),
            ..job
        })
    }
}

fn unfinished(state: &ScheduledState) -> bool {
    !state.finished()
}

impl Txn<'_> {
    pub(super) fn schedule_keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>, &str) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| work(keys, &identity))
    }

    #[inline(never)]
    pub(super) fn schedule_write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.changed.borrow_mut().job(&job.job_id);
        self.schedule_keys(&mut |keys, identity| keys.schedule_write(identity, job))
    }

    pub(super) fn schedule_read(&self, job_id: &str) -> Result<Option<ScheduledJob>, StorageError> {
        self.schedule_keys(&mut |keys, identity| keys.schedule_read(identity, job_id))
    }

    fn schedule_turn(
        &self,
        job: Option<ScheduledJob>,
        turn: &Turn<'_>,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let turned = job.and_then(|job| turn.on(job, now_ms));
        if let Some(job) = &turned {
            self.schedule_write(job)?;
        }
        Ok(turned)
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    fn schedule_move(
        &self,
        job: Option<ScheduledJob>,
        turn: &Turn<'_>,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let turned = self.schedule_turn(job, turn, now_ms)?;
        if let Some(job) = turned.as_ref().filter(|job| job.state.finished())
            && let Some(call) = &job.call
            && self.driver.outbox_read(&mut |outbox| outbox.holds(call))?
        {
            self.schedule_ended(job)?;
        }
        Ok(turned)
    }

    fn schedule_moved(
        &self,
        job_id: &str,
        turn: &Turn<'_>,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.atomic(|| self.schedule_move(self.schedule_read(job_id)?, turn, now_ms))
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    pub(super) fn schedule_ended(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        let items = std::collections::BTreeMap::from([(
            (SCHEDULED_FUNCTIONS, job.job_id.as_str()),
            Carry::Job(job.kept().encode()),
        )]);
        self.items_lay(&items)
    }

    /// docs/spec/mutations/scheduler.yaml, Mapped, Once, Ended
    pub(super) fn schedule_settled<'j>(
        &self,
        jobs: impl Iterator<Item = &'j str>,
        refused: Option<(&str, i64)>,
    ) -> Result<(), StorageError> {
        let mut items = std::collections::BTreeMap::new();
        for id in jobs {
            let waiting = self.schedule_read(id)?.filter(|job| unfinished(&job.state));
            if waiting.is_none() {
                items.insert((SCHEDULED_FUNCTIONS, id), Carry::Gone);
            }
            if let Some((error, now_ms)) = refused {
                let failed = Turn {
                    admits: &unfinished,
                    to: ScheduledState::Failed,
                    error: Some(error),
                };
                self.schedule_turn(waiting, &failed, now_ms)?;
            }
        }
        self.items_lay(&items)
    }

    /// docs/spec/mutations/scheduler.yaml, Mapped, Retention, Unreplicated
    pub(super) fn schedule_hosted(
        &self,
        job_id: &str,
        hosted: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let held = self.id_read(SCHEDULED_FUNCTIONS, job_id)?;
        if held
            .as_ref()
            .is_some_and(|mapping| mapping.convex_id() != Some(hosted))
        {
            return Err(StorageError::Unsatisfiable(
                "local schedule id is already bound to a different hosted id".to_owned(),
            ));
        }
        let Some(job) = self.schedule_read(job_id)? else {
            return Ok(());
        };
        let landed = Turn {
            admits: &unfinished,
            to: ScheduledState::Complete,
            error: None,
        };
        self.schedule_turn(Some(job), &landed, now_ms)?;
        if held.is_none() {
            self.id_write(&IdMap {
                table: SCHEDULED_FUNCTIONS.to_owned(),
                local_id: job_id.to_owned(),
                mapping: IdMappingContent::Mapped {
                    convex_id: hosted.to_owned(),
                },
                created_time: now_ms,
                updated_time: now_ms,
            })?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn schedule_cancel(
        &self,
        job_id: &str,
        now_ms: i64,
        local: bool,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if local && !self.schedule_read(job_id)?.is_some_and(|job| job.local()) {
            return Err(StorageError::InvalidArgument(format!(
                "A local function's scheduler cancels only local jobs; {job_id} is not one."
            )));
        }
        let hosted = !local
            && self
                .id_read(SCHEDULED_FUNCTIONS, job_id)?
                .is_some_and(|mapping| mapping.convex_id().is_some());
        let canceled = Turn {
            admits: &|state| {
                *state == ScheduledState::Pending || hosted && *state == ScheduledState::Complete
            },
            to: ScheduledState::Canceled,
            error: None,
        };
        self.schedule_moved(job_id, &canceled, now_ms)
    }

    fn schedule_settle(
        &self,
        job_id: &str,
        to: ScheduledState,
        now_ms: i64,
        error: Option<&str>,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let lease = Lease::Held {
            owner: self.store().owner(),
        };
        let settled = Turn {
            admits: &|state| *state == ScheduledState::InProgress { lease },
            to,
            error,
        };
        self.schedule_moved(job_id, &settled, now_ms)
    }

    #[inline(never)]
    pub(super) fn schedule_complete_held(
        &self,
        completion: &JobCompletion,
    ) -> Result<(), StorageError> {
        let JobCompletion { job_id, now_ms } = completion;
        self.schedule_settle(job_id, ScheduledState::Complete, *now_ms, None)?
            .map(drop)
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "scheduled job {job_id} is not running under this store"
                ))
            })
    }

    fn schedule_lease(
        &self,
        now_ms: i64,
        local: bool,
    ) -> Result<(Option<ScheduledJob>, Vec<String>), StorageError> {
        let owner = self.store().owner();
        let (actions, mut waiting): (Vec<_>, Vec<_>) = self
            .schedule_keys(&mut |keys, identity| keys.schedule_orphaned(identity, owner, local))?
            .into_iter()
            .partition(|job| job.kind == ScheduledFunctionKind::Action);
        let interrupted = Turn {
            admits: &unfinished,
            to: ScheduledState::Failed,
            error: Some(TRANSIENT),
        };
        let mut failed = Vec::with_capacity(actions.len());
        for job in actions {
            let ended = self.schedule_move(Some(job), &interrupted, now_ms)?;
            failed.extend(ended.map(|job| job.job_id));
        }
        waiting.extend(
            self.schedule_keys(&mut |keys, identity| keys.schedule_due(identity, now_ms, local))?,
        );
        let first = waiting.into_iter().min_by(|left, right| {
            (left.due_time, &left.job_id).cmp(&(right.due_time, &right.job_id))
        });
        let error = first.as_ref().and_then(|job| job.error.clone());
        let running = Turn {
            admits: &unfinished,
            to: ScheduledState::InProgress {
                lease: Lease::Held { owner },
            },
            error: error.as_deref(),
        };
        let leased = self.schedule_move(first, &running, now_ms)?;
        Ok((leased, failed))
    }
}
