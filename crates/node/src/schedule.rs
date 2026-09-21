//! The schedule receiver: scheduled function jobs and their leases.

use napi::Env;
use napi_derive::napi;
use storage::{ScheduledFunctionKind, ScheduledJob, ScheduledState};

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsScheduledJob {
    pub job_id: String,
    pub kind: String,
    pub name: String,
    pub args: String,
    pub due_time: i64,
    pub state: String,
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi]
pub struct Schedule {
    lane: Lane,
}

impl Schedule {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Schedule {
    #[napi]
    pub fn write(&self, env: Env, job: JsScheduledJob) -> napi::Result<Reply<()>> {
        let job = job.decode()?;
        self.lane
            .run(env, move |store| store.schedule().write(&job))
    }

    #[napi]
    pub fn list(&self, env: Env) -> napi::Result<Reply<Vec<JsScheduledJob>>> {
        self.lane.run(env, |store| {
            store
                .schedule()
                .list()
                .map(|rows| rows.into_iter().map(JsScheduledJob::encode).collect())
        })
    }

    #[napi]
    pub fn wake_read(&self, env: Env) -> napi::Result<Reply<Option<i64>>> {
        self.lane.run(env, |store| store.schedule().wake())
    }

    #[napi]
    pub fn lease_write(
        &self,
        env: Env,
        now_ms: i64,
    ) -> napi::Result<Reply<Option<JsScheduledJob>>> {
        self.lane.run(env, move |store| {
            store
                .schedule()
                .lease()
                .write(now_ms)
                .map(|row| row.map(JsScheduledJob::encode))
        })
    }

    #[napi]
    pub fn complete(
        &self,
        env: Env,
        job_id: String,
        now_ms: i64,
    ) -> napi::Result<Reply<Option<JsScheduledJob>>> {
        self.lane.run(env, move |store| {
            store
                .schedule()
                .complete(&job_id, now_ms)
                .map(|row| row.map(JsScheduledJob::encode))
        })
    }

    #[napi]
    pub fn fail(
        &self,
        env: Env,
        job_id: String,
        now_ms: i64,
    ) -> napi::Result<Reply<Option<JsScheduledJob>>> {
        self.lane.run(env, move |store| {
            store
                .schedule()
                .fail(&job_id, now_ms)
                .map(|row| row.map(JsScheduledJob::encode))
        })
    }

    #[napi]
    pub fn cancel(
        &self,
        env: Env,
        job_id: String,
        now_ms: i64,
    ) -> napi::Result<Reply<Option<JsScheduledJob>>> {
        self.lane.run(env, move |store| {
            store
                .schedule()
                .cancel(&job_id, now_ms)
                .map(|row| row.map(JsScheduledJob::encode))
        })
    }
}

impl JsScheduledJob {
    pub(crate) fn decode(self) -> napi::Result<ScheduledJob> {
        let state = ScheduledState::decode(&self.state, self.lease_until).ok_or_else(|| {
            napi::Error::from_reason(format!("invalid scheduled job state: {}", self.state))
        })?;
        let kind = scheduled_kind(&self.kind)?;
        Ok(ScheduledJob {
            job_id: self.job_id,
            kind,
            name: self.name,
            args: self.args,
            due_time: self.due_time,
            state,
            created_time: self.created_time,
            updated_time: self.updated_time,
        })
    }
}

fn scheduled_kind(value: &str) -> napi::Result<ScheduledFunctionKind> {
    ScheduledFunctionKind::parse(value).ok_or_else(|| {
        napi::Error::from_reason(format!("invalid scheduled function kind: {value}"))
    })
}

impl JsScheduledJob {
    pub(crate) fn encode(job: ScheduledJob) -> Self {
        let lease_until = job.state.lease_until();
        JsScheduledJob {
            job_id: job.job_id,
            kind: job.kind.as_str().to_owned(),
            name: job.name,
            args: job.args,
            due_time: job.due_time,
            state: job.state.as_str().to_owned(),
            lease_until,
            created_time: job.created_time,
            updated_time: job.updated_time,
        }
    }
}
