//! The merge receiver: one collaborative field's manifest, checkpoints, effects, changes, and
//! authored groups.

use napi::bindgen_prelude::Uint8Array;
use napi::Env;
use napi_derive::napi;
use storage::{
    FieldAt, MergeCheckpoint, MergeEffectCursor, MergeEffectPage, MergeEffectRecord,
    MergeFieldAuthorRequest, MergeFieldKind, MergeFieldManifest, MergeMaterialization,
    MergeMaterializedReadRequest, MergeObservation, MergeProjectedValue, MergeToken,
    MergeVisibilityGroup, StorageError,
};

use crate::batch::JsMergeOp;
use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsMergeFieldRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
}

#[napi(object)]
pub struct JsMergeCheckpointRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub epoch: i64,
}

#[napi(object)]
pub struct JsMergeEffectRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub effect_id: String,
}

#[napi(object)]
pub struct JsMergeEffectCursor {
    pub created_time: i64,
    pub effect_id: String,
    pub cursor: String,
}

#[napi(object)]
pub struct JsMergeEffectPageRead {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub epoch: i64,
    pub cursor: Option<JsMergeEffectCursor>,
    pub limit: i64,
}

#[napi(object)]
pub struct JsMergeManifest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub epoch: i64,
    pub version: i64,
    pub frontier: Uint8Array,
    pub accepted_frontier: Uint8Array,
    pub accepted_cursor: Option<String>,
    pub checkpoint_hash: Option<String>,
    pub checkpoint_through_cursor: Option<String>,
    pub held: bool,
}

#[napi(object)]
pub struct JsMergeCheckpoint {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub epoch: i64,
    pub hash: String,
    pub through_cursor: Option<String>,
    pub created_time: i64,
    pub bytes: Uint8Array,
}

#[napi(object)]
pub struct JsMergeEffect {
    pub effect_id: String,
    pub actor_id: Option<String>,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub epoch: i64,
    pub hash: String,
    pub intent_json: Option<String>,
    pub status: String,
    pub cursor: Option<String>,
    pub created_time: i64,
    pub bytes: Uint8Array,
}

#[napi(object)]
pub struct JsMergeEffectPage {
    pub entries: Vec<JsMergeEffect>,
    pub cursor: Option<JsMergeEffectCursor>,
    pub is_done: bool,
}

#[napi(object)]
pub struct JsMergeFieldPageRead {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub limit: i64,
    pub cursor: Option<String>,
}

#[napi(object)]
pub struct JsMergeChangePage {
    pub page: Vec<serde_json::Value>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[napi(object)]
pub struct JsMergeMaterialization {
    pub field: String,
    pub kind: String,
    pub bytes: Uint8Array,
    pub hash: String,
}

#[napi(object)]
pub struct JsMergeToken {
    pub bytes: Uint8Array,
    pub key: String,
}

#[napi(object)]
pub struct JsMergeVisibilityGroup {
    pub group_id: JsMergeToken,
    pub operation_id: JsMergeToken,
    pub update: Uint8Array,
}

#[napi(object)]
pub struct JsMergeFieldAuthorRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
}

#[napi(object)]
pub struct JsMergeAuthorExecution {
    pub group_id: JsMergeToken,
    pub result: String,
    pub update: Uint8Array,
}

#[napi]
pub struct Merge {
    lane: Lane,
}

impl Merge {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

impl JsMergeFieldRef {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

pub(crate) fn merge_field_kind(kind: &str) -> napi::Result<MergeFieldKind> {
    match kind {
        "count" => Ok(MergeFieldKind::Count),
        "doc" => Ok(MergeFieldKind::Doc),
        "set" => Ok(MergeFieldKind::Set),
        "text" => Ok(MergeFieldKind::Text),
        _ => Err(napi::Error::from_reason("unknown merge field kind")),
    }
}

#[napi]
impl Merge {
    #[napi]
    pub fn manifest_read(
        &self,
        env: Env,
        field: JsMergeFieldRef,
    ) -> napi::Result<Reply<Option<JsMergeManifest>>> {
        self.lane.run(env, move |store| {
            store
                .merge()
                .manifest()
                .read(&field.at())
                .map(|value| value.map(JsMergeManifest::encode))
        })
    }

    #[napi]
    pub fn checkpoint_read(
        &self,
        env: Env,
        field: JsMergeCheckpointRef,
    ) -> napi::Result<Reply<Option<JsMergeCheckpoint>>> {
        self.lane.run(env, move |store| {
            store
                .merge()
                .checkpoint()
                .read(
                    &FieldAt::new(&field.table, &field.row_id, &field.field),
                    field.epoch,
                )
                .map(|value| value.map(JsMergeCheckpoint::encode))
        })
    }

    #[napi]
    pub fn effect_read(
        &self,
        env: Env,
        field: JsMergeEffectRef,
    ) -> napi::Result<Reply<Option<JsMergeEffect>>> {
        self.lane.run(env, move |store| {
            store
                .merge()
                .effect()
                .read(
                    &FieldAt::new(&field.table, &field.row_id, &field.field),
                    &field.effect_id,
                )
                .map(|value| value.map(JsMergeEffect::encode))
        })
    }

    #[napi]
    pub fn effect_page_read(
        &self,
        env: Env,
        request: JsMergeEffectPageRead,
    ) -> napi::Result<Reply<JsMergeEffectPage>> {
        let limit = usize::try_from(request.limit)
            .map_err(|_| napi::Error::from_reason("merge effect page limit must be nonnegative"))?;
        let cursor = request.cursor.map(JsMergeEffectCursor::decode);
        self.lane.run(env, move |store| {
            store
                .merge()
                .effect()
                .list_after(
                    &FieldAt::new(&request.table, &request.row_id, &request.field),
                    request.epoch,
                    cursor.as_ref(),
                    limit,
                )
                .map(JsMergeEffectPage::encode)
        })
    }

    #[napi]
    pub fn change_cursor(&self, env: Env, field: JsMergeFieldRef) -> napi::Result<Reply<String>> {
        self.lane
            .run(env, move |store| store.merge().change().cursor(&field.at()))
    }

    #[napi]
    pub fn change_list(
        &self,
        env: Env,
        request: JsMergeFieldPageRead,
    ) -> napi::Result<Reply<JsMergeChangePage>> {
        let limit = usize::try_from(request.limit)
            .map_err(|_| napi::Error::from_reason("merge change page limit must be nonnegative"))?;
        self.lane.run(env, move |store| {
            store
                .merge()
                .change()
                .list_tokenized(
                    &FieldAt::new(&request.table, &request.row_id, &request.field),
                    limit,
                    request.cursor.as_deref(),
                )
                .and_then(JsMergeChangePage::encode)
        })
    }

    #[napi]
    pub fn materialization_read(
        &self,
        env: Env,
        table: String,
        row_id: String,
        ops: Option<Vec<JsMergeOp>>,
    ) -> napi::Result<Reply<Vec<JsMergeMaterialization>>> {
        let ops = ops
            .unwrap_or_default()
            .into_iter()
            .map(JsMergeOp::decode)
            .collect::<napi::Result<Vec<_>>>()?;
        self.lane.run(env, move |store| {
            store
                .merge()
                .materialization()
                .read(&table, &row_id, &ops)
                .map(|values| {
                    values
                        .into_iter()
                        .map(JsMergeMaterialization::encode)
                        .collect()
                })
        })
    }

    #[napi]
    pub fn value_read(
        &self,
        env: Env,
        field: JsMergeFieldRef,
        ops: Option<Vec<JsMergeOp>>,
    ) -> napi::Result<Reply<Option<String>>> {
        let ops = ops
            .unwrap_or_default()
            .into_iter()
            .map(JsMergeOp::decode)
            .collect::<napi::Result<Vec<_>>>()?;
        self.lane.run(env, move |store| {
            store
                .merge()
                .value()
                .read(&field.at(), &ops)
                .map(|value| value.map(MergeProjectedValue::into_json))
        })
    }

    #[napi]
    pub fn observation_read(
        &self,
        env: Env,
        field: JsMergeFieldRef,
    ) -> napi::Result<Reply<Option<String>>> {
        self.lane.run(env, move |store| {
            store
                .merge()
                .observation()
                .read(&field.at())
                .map(|value| value.map(MergeObservation::into_json))
        })
    }

    #[napi]
    pub fn field_has(&self, env: Env, field: JsMergeFieldRef) -> napi::Result<Reply<bool>> {
        self.lane.run(env, move |store| {
            store.merge().field(field.at()).has_pending()
        })
    }

    #[napi]
    pub fn field_read(
        &self,
        env: Env,
        field: JsMergeFieldRef,
        request_json: String,
    ) -> napi::Result<Reply<Option<String>>> {
        self.lane.run(env, move |store| {
            let request = MergeMaterializedReadRequest::from_json(&request_json)?;
            store
                .merge()
                .materialized()
                .read(&field.at(), request)
                .map(|result| result.map(storage::MergeMaterializedReadResult::into_json))
        })
    }

    #[napi]
    pub fn field_author(
        &self,
        env: Env,
        request: JsMergeFieldAuthorRequest,
        plan: String,
    ) -> napi::Result<Reply<JsMergeAuthorExecution>> {
        let request = request.decode()?;
        self.lane.run(env, move |store| {
            let plan = storage::MergeAuthorPlan::from_json(&plan)?;
            store
                .merge()
                .author()
                .execute(request, plan)
                .map(JsMergeAuthorExecution::encode)
        })
    }

    #[napi]
    pub fn field_visibility(
        &self,
        env: Env,
        request: JsMergeFieldAuthorRequest,
        target_group: JsMergeToken,
        visible: bool,
    ) -> napi::Result<Reply<JsMergeVisibilityGroup>> {
        let request = request.decode()?;
        let target_group = target_group.decode();
        self.lane.run(env, move |store| {
            store
                .merge()
                .visibility()
                .encode(request, &target_group, visible)
                .map(JsMergeVisibilityGroup::encode)
        })
    }
}

impl JsMergeFieldAuthorRequest {
    pub(crate) fn decode(self) -> napi::Result<MergeFieldAuthorRequest> {
        Ok(MergeFieldAuthorRequest {
            table: self.table,
            row_id: self.row_id,
            field: self.field,
            kind: merge_field_kind(&self.kind)?,
        })
    }
}

impl JsMergeToken {
    pub(crate) fn decode(self) -> MergeToken {
        MergeToken {
            bytes: self.bytes.to_vec(),
            key: self.key,
        }
    }

    pub(crate) fn encode(value: MergeToken) -> Self {
        JsMergeToken {
            bytes: Uint8Array::from(value.bytes),
            key: value.key,
        }
    }
}

impl JsMergeAuthorExecution {
    pub(crate) fn encode(value: storage::MergeAuthorExecution) -> Self {
        JsMergeAuthorExecution {
            group_id: JsMergeToken::encode(value.group_id),
            result: value.result.to_string(),
            update: value.update.into(),
        }
    }
}

impl JsMergeVisibilityGroup {
    pub(crate) fn encode(group: MergeVisibilityGroup) -> Self {
        let group_id = group.group_id.clone();
        let operation_id = group.operation_id.clone();
        JsMergeVisibilityGroup {
            group_id: JsMergeToken::encode(group_id),
            operation_id: JsMergeToken::encode(operation_id),
            update: group.into_update().into(),
        }
    }
}

impl JsMergeManifest {
    pub(crate) fn encode(value: MergeFieldManifest) -> Self {
        JsMergeManifest {
            table: value.table,
            row_id: value.row_id,
            field: value.field,
            kind: value.kind.as_wire().to_owned(),
            epoch: value.epoch,
            version: value.version,
            frontier: value.frontier.into(),
            accepted_frontier: value.accepted_frontier.into(),
            accepted_cursor: value.accepted_cursor,
            checkpoint_hash: value
                .checkpoint
                .as_ref()
                .map(|checkpoint| checkpoint.hash.clone()),
            checkpoint_through_cursor: value
                .checkpoint
                .and_then(|checkpoint| checkpoint.through_cursor),
            held: value.held,
        }
    }
}

impl JsMergeCheckpoint {
    pub(crate) fn encode(value: MergeCheckpoint) -> Self {
        JsMergeCheckpoint {
            table: value.table,
            row_id: value.row_id,
            field: value.field,
            kind: value.kind.as_wire().to_owned(),
            epoch: value.epoch,
            hash: value.hash,
            through_cursor: value.through_cursor,
            created_time: value.created_time,
            bytes: value.bytes.into(),
        }
    }
}

impl JsMergeEffect {
    pub(crate) fn encode(value: MergeEffectRecord) -> Self {
        JsMergeEffect {
            effect_id: value.effect_id,
            actor_id: value.actor_id,
            table: value.table,
            row_id: value.row_id,
            field: value.field,
            kind: value.kind.as_wire().to_owned(),
            epoch: value.epoch,
            hash: value.hash,
            intent_json: value.intent.map(|intent| intent.to_string()),
            status: value.status.as_wire().to_owned(),
            cursor: value.append_cursor,
            created_time: value.created_time,
            bytes: value.payload.into(),
        }
    }
}

impl JsMergeEffectCursor {
    pub(crate) fn encode(value: MergeEffectCursor) -> Self {
        JsMergeEffectCursor {
            created_time: value.created_time,
            effect_id: value.effect_id,
            cursor: value.cursor,
        }
    }

    pub(crate) fn decode(self) -> MergeEffectCursor {
        MergeEffectCursor {
            created_time: self.created_time,
            effect_id: self.effect_id,
            cursor: self.cursor,
        }
    }
}

impl JsMergeEffectPage {
    pub(crate) fn encode(value: MergeEffectPage) -> Self {
        JsMergeEffectPage {
            entries: value
                .entries
                .into_iter()
                .map(JsMergeEffect::encode)
                .collect(),
            cursor: value.cursor.map(JsMergeEffectCursor::encode),
            is_done: value.is_done,
        }
    }
}

impl JsMergeChangePage {
    pub(crate) fn encode(
        value: storage::MergeTokenizedChangePage,
    ) -> Result<JsMergeChangePage, StorageError> {
        let page = value
            .page
            .into_iter()
            .map(|item| {
                serde_json::to_value(item).map_err(|error| StorageError::Decode {
                    expected: "tokenized merge change JSON",
                    index: 0,
                    got: error.to_string(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(JsMergeChangePage {
            page,
            is_done: value.is_done,
            continue_cursor: value.continue_cursor,
        })
    }
}

impl JsMergeMaterialization {
    pub(crate) fn encode(value: MergeMaterialization) -> Self {
        JsMergeMaterialization {
            field: value.field,
            kind: value.kind.as_wire().to_owned(),
            bytes: value.bytes.into(),
            hash: value.hash,
        }
    }
}
