//! The mutation receiver: the replay cache of a local mutation's outcome.

use napi::Env;
use napi_derive::napi;
use storage::{MutationCall, MutationRecord, MutationStatus};

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsMutationCall {
    pub args: String,
    pub mutation_id: String,
    pub name: String,
}

#[napi(object)]
pub struct JsMutationRecord {
    pub commit_seq: Option<i64>,
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<String>,
    pub status: String,
}

#[napi]
pub struct Mutation {
    lane: Lane,
}

impl Mutation {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Mutation {
    #[napi]
    pub fn cache_read(
        &self,
        env: Env,
        call: JsMutationCall,
    ) -> napi::Result<Reply<JsMutationRecord>> {
        let call = call.decode();
        self.lane.run(env, move |store| {
            store
                .mutation()
                .cache()
                .read(&call)
                .map(JsMutationRecord::encode)
        })
    }

    #[napi]
    pub fn cache_write(
        &self,
        env: Env,
        call: JsMutationCall,
    ) -> napi::Result<Reply<JsMutationRecord>> {
        let call = call.decode();
        self.lane.run(env, move |store| {
            store
                .mutation()
                .cache()
                .write(&call)
                .map(JsMutationRecord::encode)
        })
    }

    #[napi]
    pub fn fail(&self, env: Env, mutation_id: String, error: String) -> napi::Result<Reply<()>> {
        self.lane.run(env, move |store| {
            store.mutation().fail(&mutation_id, &error)
        })
    }
}

impl JsMutationCall {
    pub(crate) fn decode(self) -> MutationCall {
        MutationCall {
            args: self.args,
            mutation_id: self.mutation_id,
            name: self.name,
        }
    }
}

impl JsMutationRecord {
    pub(crate) fn encode(record: MutationRecord) -> Self {
        JsMutationRecord {
            commit_seq: record.commit_seq,
            error: record.error,
            mutation_id: record.mutation_id,
            result: record.result,
            status: match record.status {
                MutationStatus::Accepted => "accepted",
                MutationStatus::Committed => "committed",
                MutationStatus::Failed => "failed",
            }
            .to_owned(),
        }
    }
}
