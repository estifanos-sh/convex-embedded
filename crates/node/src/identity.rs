//! The identity receiver: whose store this is.

use napi::Env;
use napi_derive::napi;
use storage::StorageError;

use crate::lane::{Lane, Reply};

#[napi]
pub struct Identity {
    lane: Lane,
}

impl Identity {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Identity {
    #[napi]
    pub fn read(&self, env: Env) -> napi::Result<Reply<String>> {
        self.lane.run(env, |store| {
            let (identity_key, identity) = store.identity().read()?;
            serde_json::to_string(&serde_json::json!({
                "identity": identity
                    .as_deref()
                    .map(serde_json::from_str::<serde_json::Value>)
                    .transpose()
                    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?
                    .unwrap_or(serde_json::Value::Null),
                "identityKey": identity_key,
            }))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
        })
    }

    #[napi]
    pub fn write(
        &self,
        env: Env,
        identity_key: String,
        identity_json: Option<String>,
    ) -> napi::Result<Reply<()>> {
        self.lane.run(env, move |store| {
            store
                .identity()
                .write(&identity_key, identity_json.as_deref())
        })
    }
}
