//! A merge field and its paged text projection as the crate's own tests drive them: thin views
//! over the device types, compiled only under the `testkit` feature.

use std::sync::Arc;

use merge::checkpoint::CausalScope;
use merge::engine::MaterializedTextScalar;
use merge::token::{
    IdentityKind, IdentityTokenValue, PositionContainer, PositionKind, PositionTokenValue,
    TokenRefusal,
};
use merge::{AuthoredOperation, Engine};
use serde_json::Value as JsonValue;

use super::text_pages::runs;
use crate::error::StorageError;
use crate::types::MergeFieldKind;

/// The largest page a materialized read answers.
pub const MAX_PAGE_BYTES: usize = super::read::MAX_PAGE_BYTES;

/// A device merge field.
#[derive(Default)]
pub struct MergeField(super::MergeField);

impl MergeField {
    #[must_use]
    pub fn fork(&self) -> Self {
        Self(self.0.fork())
    }

    /// This field scoped to its canonical lineage key.
    #[must_use]
    pub fn scoped(self, lineage: [u8; 32]) -> Self {
        Self(self.0.scoped(lineage))
    }

    #[must_use]
    pub fn groups(&self) -> usize {
        self.0.group_count()
    }

    pub fn holds(&self, frame: &[u8]) -> Result<bool, StorageError> {
        self.0.holds(frame)
    }

    pub fn admit(&mut self, kind: MergeFieldKind, bytes: &[u8]) -> Result<(), StorageError> {
        self.0.admit(kind, bytes)
    }

    /// Judges one frame as an author's own commit judges it: the group's admission on this field.
    pub fn validate(&self, kind: MergeFieldKind, frame: &[u8]) -> Result<(), StorageError> {
        self.0.validate_group(kind, frame)
    }

    pub fn install_image(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.install_image(kind, bytes)
    }

    /// Learn a learned section as `merge::image::Learned` spells it.
    pub fn learn_encoded(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.learn_encoded(kind, bytes)
    }

    /// Everything learned beside the image this field stands on, as a hydration learns it again.
    #[must_use]
    pub fn learned(&self) -> Option<Vec<u8>> {
        self.0.learned()
    }

    /// Admit a pulled state image as a pull does: it installs into an empty field, and rebases one
    /// that holds groups.
    pub fn admit_image(&mut self, kind: MergeFieldKind, image: &[u8]) -> Result<(), StorageError> {
        self.0.admit_image(kind, image)
    }

    pub fn admit_hydrated(
        &mut self,
        kind: MergeFieldKind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.0.admit_hydrated(kind, bytes)
    }

    pub fn author_source(&self) -> Arc<merge::AuthorHistory> {
        self.0.author_source()
    }

    pub fn author(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        self.0.author(kind, actor, operations)
    }

    pub fn author_reserved(
        &mut self,
        kind: MergeFieldKind,
        actor: [u8; 16],
        counter: u64,
        operations: &[AuthoredOperation],
    ) -> Result<Vec<u8>, StorageError> {
        self.0.author_reserved(kind, actor, counter, operations)
    }

    /// Every frame the field holds past its image, as one frame checkpoint.
    #[must_use]
    pub fn frames_checkpoint(&self) -> Vec<u8> {
        self.0.frames_checkpoint()
    }

    /// The state image the field stands on, when it stands on one.
    #[must_use]
    pub fn image(&self) -> Option<Vec<u8>> {
        self.0.image().map(<[u8]>::to_vec)
    }

    /// A fresh field reopened from what a store keeps of this one, read as a hydration reads it:
    /// the image it stands on, what it learned beside it, and each frame since.
    pub fn reopened(&self, kind: MergeFieldKind) -> Result<Self, StorageError> {
        let mut field = Self(super::MergeField::default().scoped(self.0.lineage()));
        if let Some(image) = self.0.image() {
            field.0.admit_hydrated(kind, image)?;
        }
        if let Some(learned) = self.0.learned() {
            field.0.learn_encoded(kind, &learned)?;
        }
        // Each frame is its own delivery, in the order it was held, as hydration reads effects:
        // one update naming a frame later in it would be a dependency cycle.
        let frames = self.0.frames_checkpoint();
        let checkpoint = merge::checkpoint::Checkpoint::decode(&frames)
            .map_err(|error| StorageError::Unsatisfiable(format!("CRDT {error}")))?;
        for frame in checkpoint.frames() {
            field.0.admit_hydrated(kind, frame)?;
        }
        Ok(field)
    }

    pub fn materialize(&self, kind: MergeFieldKind) -> Result<(), StorageError> {
        self.0.materialize(kind)
    }

    pub fn with_materialized_engine<T>(
        &self,
        kind: MergeFieldKind,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.0.with_materialized_engine(kind, read)
    }

    pub fn value_json(&self, kind: MergeFieldKind) -> Result<JsonValue, StorageError> {
        self.0.value_json(kind)
    }
}

/// How many runs a leaf of `scalars` holds.
#[must_use]
pub fn page_runs(scalars: &[MaterializedTextScalar]) -> usize {
    runs(scalars).len()
}

impl crate::MergeToken {
    /// The identity of `kind` this token names at `scope`, or the refusal it draws.
    pub fn identity_at(
        &self,
        scope: CausalScope,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, TokenRefusal> {
        self.identity(scope, kind)
    }

    /// The position this token names in `container` at `scope`, or the refusal it draws.
    pub fn position_at(
        &self,
        scope: CausalScope,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<PositionTokenValue, TokenRefusal> {
        self.position(scope, container, kind)
    }
}

#[cold]
fn read_refused(message: &str) -> StorageError {
    StorageError::Unsatisfiable(format!("invalid read request: {message}"))
}

/// A materialized read spelled as the JSON tests write reads in: `{ address: { kind, ref }, method,
/// args }`.
pub fn read_request(json: &str) -> Result<super::MergeRead, StorageError> {
    use super::fields::Fields;
    use super::{MergeReadMethod, MergeReadPagination};
    use merge::protocol::ContainerKind;
    let value = serde_json::from_str(json).map_err(|error| read_refused(&error.to_string()))?;
    let mut request = Fields::open(value, &["address", "method", "args"], read_refused)?;
    let mut address = Fields::open(request.required("address")?, &["kind", "ref"], read_refused)?;
    let kind = address.kind("kind")?;
    let reference = address
        .optional("ref")
        .map(|reference| {
            let mut reference = Fields::open(reference, &["id", "kind"], read_refused)?;
            Ok::<_, StorageError>((reference.token("id")?, reference.kind("kind")?))
        })
        .transpose()?;
    let method = request.string("method")?;
    let mut args = Fields::open(
        request.required("args")?,
        &["paginationOpts", "parentNodeId", "index"],
        read_refused,
    )?;
    let pagination = |args: &mut Fields| -> Result<MergeReadPagination, StorageError> {
        let mut pagination = Fields::open(
            args.required("paginationOpts")?,
            &["numItems", "cursor"],
            read_refused,
        )?;
        Ok(MergeReadPagination {
            num_items: usize::try_from(pagination.u32("numItems")?).unwrap_or(usize::MAX),
            cursor: pagination
                .optional("cursor")
                .and_then(|cursor| cursor.as_str().map(str::to_owned)),
        })
    };
    let method = match (kind, method.as_str()) {
        (_, "inert.list") => MergeReadMethod::InertList(pagination(&mut args)?),
        (ContainerKind::Tree, "list") => MergeReadMethod::TreeList {
            parent: args
                .optional("parentNodeId")
                .map(|parent| Fields::merge_token(parent, read_refused))
                .transpose()?,
            pagination: pagination(&mut args)?,
        },
        (_, "list") => MergeReadMethod::List(pagination(&mut args)?),
        (_, "locate") => MergeReadMethod::Locate(args.string("index")?),
        (_, "carried") => MergeReadMethod::Carried(args.string("index")?),
        _ => return Err(read_refused("unknown method")),
    };
    Ok(super::MergeRead {
        kind,
        reference,
        method,
    })
}

/// A read's answer as the JSON tests read answers in, the tagged shape a read once crossed the
/// binding as.
#[must_use]
pub fn read_json(answer: &super::MergeReadAnswer) -> String {
    use super::read::{MergeReadPage, MergeValue};
    use super::MergeReadAnswer;
    use base64::Engine as _;
    use serde_json::json;
    fn rendered(value: &MergeValue, token: &dyn Fn(&super::MergeToken) -> JsonValue) -> JsonValue {
        match value {
            MergeValue::Null => json!({ "type": "null" }),
            MergeValue::Boolean { value } => json!({ "type": "boolean", "value": value }),
            MergeValue::String { value } => json!({ "type": "string", "value": value }),
            MergeValue::Integer { value } => json!({ "type": "integer", "value": value }),
            MergeValue::Float { bits } => json!({ "type": "float", "bits": bits }),
            MergeValue::Bytes { base64 } => json!({ "type": "bytes", "base64": base64 }),
            MergeValue::Container { id, kind } => {
                json!({ "type": "container", "id": token(id), "kind": kind.name() })
            }
            MergeValue::Array { items } => json!({
                "type": "array",
                "items": items.iter().map(|item| rendered(item, token)).collect::<Vec<_>>(),
            }),
            MergeValue::Object { entries } => json!({
                "type": "object",
                "entries": entries
                    .iter()
                    .map(|entry| json!({ "key": entry.key, "value": rendered(&entry.value, token) }))
                    .collect::<Vec<_>>(),
            }),
        }
    }
    fn page<T>(page: &MergeReadPage<T>, item: impl Fn(&T) -> JsonValue) -> JsonValue {
        json!({
            "page": page.page.iter().map(item).collect::<Vec<_>>(),
            "isDone": page.is_done,
            "continueCursor": page.continue_cursor,
        })
    }
    let token = |token: &super::MergeToken| {
        json!({
            "bytes": base64::engine::general_purpose::STANDARD.encode(&token.bytes),
            "key": token.key,
        })
    };
    match answer {
        MergeReadAnswer::Map(entries) => page(entries, |entry| {
            json!({ "key": entry.key, "operationId": token(&entry.operation_id), "value": rendered(&entry.value, &token) })
        }),
        MergeReadAnswer::Sequence(entries) => page(entries, |entry| {
            json!({ "id": token(&entry.id), "positionId": token(&entry.position_id), "value": rendered(&entry.value, &token) })
        }),
        MergeReadAnswer::Tree(entries) => page(entries, |entry| {
            json!({
                "id": token(&entry.id),
                "parentNodeId": entry.parent_node_id.as_ref().map(token),
                "positionId": token(&entry.position_id),
                "value": rendered(&entry.value, &token),
            })
        }),
        MergeReadAnswer::Scalar(scalar) => scalar.as_ref().map_or(JsonValue::Null, |scalar| {
            json!({
                "id": {
                    "bytes": base64::engine::general_purpose::STANDARD.encode(&scalar.id.bytes),
                    "key": scalar.id.key,
                    "operationId": token(&scalar.id.operation_id),
                    "scalarOffset": scalar.id.scalar_offset,
                },
                "value": scalar.value,
            })
        }),
        MergeReadAnswer::Keys(keys) => json!(keys),
        MergeReadAnswer::Inert(entries) => page(entries, |entry| {
            json!({
                "operationId": token(&entry.operation_id),
                "reason": serde_json::to_value(entry.reason).unwrap_or(JsonValue::Null),
            })
        }),
    }
    .to_string()
}
