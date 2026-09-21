//! The id receiver: local-to-server document id mappings.

use napi::Env;
use napi_derive::napi;
use storage::{IdMapping, IdMappingContent};

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsIdMapping {
    pub table: String,
    pub local_id: String,
    pub convex_id: Option<String>,
    pub state: String,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi]
pub struct Id {
    lane: Lane,
}

impl Id {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Id {
    #[napi]
    pub fn write(&self, env: Env, mapping: JsIdMapping) -> napi::Result<Reply<()>> {
        let mapping = mapping.decode()?;
        self.lane.run(env, move |store| store.id().write(&mapping))
    }

    #[napi]
    pub fn read(
        &self,
        env: Env,
        table: String,
        local_id: String,
    ) -> napi::Result<Reply<Option<JsIdMapping>>> {
        self.lane.run(env, move |store| {
            store
                .id()
                .read(&table, &local_id)
                .map(|mapping| mapping.map(JsIdMapping::encode))
        })
    }

    #[napi]
    pub fn list(&self, env: Env, table: String) -> napi::Result<Reply<Vec<JsIdMapping>>> {
        self.lane.run(env, move |store| {
            store
                .id()
                .list(&table)
                .map(|rows| rows.into_iter().map(JsIdMapping::encode).collect())
        })
    }

    #[napi]
    pub fn delete(&self, env: Env, table: String, local_id: String) -> napi::Result<Reply<()>> {
        self.lane
            .run(env, move |store| store.id().delete(&table, &local_id))
    }
}

impl JsIdMapping {
    pub(crate) fn decode(self) -> napi::Result<IdMapping> {
        let content = IdMappingContent::decode(&self.state, self.convex_id).ok_or_else(|| {
            napi::Error::from_reason(format!(
                "invalid id mapping content for state {}",
                self.state
            ))
        })?;
        Ok(IdMapping {
            table: self.table,
            local_id: self.local_id,
            mapping: content,
            created_time: self.created_time,
            updated_time: self.updated_time,
        })
    }

    pub(crate) fn encode(mapping: IdMapping) -> Self {
        let convex_id = mapping.convex_id().map(str::to_owned);
        let state = mapping.mapping.as_str().to_owned();
        JsIdMapping {
            table: mapping.table,
            local_id: mapping.local_id,
            convex_id,
            state,
            created_time: mapping.created_time,
            updated_time: mapping.updated_time,
        }
    }
}
