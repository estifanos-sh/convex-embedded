//! The migration receiver: a schema generation's prepare, copy, bind, materialize, and cutover.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;
use storage::{MigrationCandidate, MigrationStep, StorageError};

use crate::lane::{Lane, Reply};
use crate::schema::JsSchema;

#[napi]
pub struct Migration {
    pub(crate) lane: Lane,
}

#[napi(object)]
pub struct JsMigrationDispositionWrite {
    pub generation: i64,
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Uint8Array,
    pub migration_id: String,
    pub reason: String,
    pub discard: bool,
}

#[napi]
impl Migration {
    #[napi]
    pub fn prepare(&self, env: Env, schema: JsSchema) -> napi::Result<Reply<String>> {
        let schema = schema.decode()?;
        self.lane.run(env, move |store| {
            let candidate = store.migration().prepare(&schema)?;
            migration_candidate_json(&candidate)
        })
    }

    #[napi]
    pub fn copy(&self, env: Env, generation: i64) -> napi::Result<Reply<String>> {
        self.lane.run(env, move |store| {
            migration_step_json(store.migration().copy().step(generation)?)
        })
    }

    #[napi]
    pub fn bind(&self, env: Env, schema: JsSchema, generation: i64) -> napi::Result<Reply<()>> {
        let schema = schema.decode()?;
        self.lane.run(env, move |store| {
            store.migration().bind(&schema, generation)
        })
    }

    #[napi]
    pub fn materialize(&self, env: Env, generation: i64) -> napi::Result<Reply<String>> {
        self.lane.run(env, move |store| {
            migration_step_json(store.migration().materialize().step(generation)?)
        })
    }

    #[napi]
    pub fn unbind(&self, env: Env) -> napi::Result<Reply<()>> {
        self.lane.run(env, |store| store.migration().unbind())
    }

    #[napi]
    pub fn complete(&self, env: Env, generation: i64) -> napi::Result<Reply<()>> {
        self.lane
            .run(env, move |store| store.migration().complete(generation))
    }

    #[napi]
    pub fn finalize(&self, env: Env, schema: JsSchema, generation: i64) -> napi::Result<Reply<()>> {
        let schema = schema.decode()?;
        self.lane.run(env, move |store| {
            store.migration().finalize(&schema, generation)
        })
    }

    #[napi]
    pub fn cutover(&self, env: Env, schema: JsSchema, generation: i64) -> napi::Result<Reply<()>> {
        let schema = schema.decode()?;
        self.lane.run(env, move |store| {
            store.migration().cutover(&schema, generation)
        })
    }

    #[napi]
    pub fn delete(&self, env: Env, generation: i64) -> napi::Result<Reply<String>> {
        self.lane.run(env, move |store| {
            migration_step_json(store.migration().delete().step(generation)?)
        })
    }

    #[napi]
    pub fn policy_read(&self, env: Env, generation: i64) -> napi::Result<Reply<String>> {
        self.lane.run(env, move |store| {
            store.migration().policy().read(generation)
        })
    }

    #[napi]
    pub fn policy_write(
        &self,
        env: Env,
        generation: i64,
        policy_json: String,
    ) -> napi::Result<Reply<bool>> {
        self.lane.run(env, move |store| {
            store.migration().policy().write(generation, &policy_json)
        })
    }

    #[napi]
    pub fn disposition_write(
        &self,
        env: Env,
        write: JsMigrationDispositionWrite,
    ) -> napi::Result<Reply<()>> {
        self.lane.run(env, move |store| {
            store.migration().disposition().write(
                write.generation,
                &write.identity_key,
                write.kind,
                write.record_key.as_ref(),
                &write.migration_id,
                &write.reason,
                write.discard,
            )
        })
    }
}

fn migration_candidate_json(candidate: &MigrationCandidate) -> Result<String, StorageError> {
    let mut json = serde_json::json!({
        "activeGeneration": candidate.active_generation,
        "candidateGeneration": candidate.candidate_generation,
        "sourceSchema": candidate.source_schema,
        "setupComplete": candidate.setup_complete,
        "sourceContractHash": candidate.source_contract_hash,
        "targetContractHash": candidate.target_contract_hash,
        "deletedGenerations": candidate.deleted_generations,
        "required": candidate.required,
        "resumed": candidate.resumed,
    });
    if let Some(cleanup) = candidate.cleanup_generation {
        json["cleanupGeneration"] = serde_json::Value::from(cleanup);
    }
    serde_json::to_string(&json).map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

fn migration_step_json(step: MigrationStep) -> Result<String, StorageError> {
    serde_json::to_string(&serde_json::json!({
        "done": step.done,
        "records": step.records,
    }))
    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}
