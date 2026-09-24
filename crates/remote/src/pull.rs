use convex::Value;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use storage::{MergeFieldKind, RowChange, RowChangeOp};

use crate::{
    codec::{self, Bytes, Cursor, Index, Integral, Present, Text},
    push::RuntimeWireIdentity,
    ConvexArgs, RemoteError, RemoteResult,
};

/// One authoritative app-row change returned by the retained pull query. Merge bytes travel in
/// the response's separate `merge` collection so they can carry a checkpoint plus an ordered
/// payload tail.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "PullChangeWire")]
pub struct PullChange {
    pub row: RowChange,
    pub plain_hash: String,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", rename_all_fields = "camelCase")]
enum PullChangeWire {
    Put {
        table: String,
        row_id: String,
        plain_hash: String,
        fields: JsonValue,
        #[serde(default)]
        creation_time: Option<JsonValue>,
    },
    Del {
        table: String,
        row_id: String,
        plain_hash: String,
    },
}

impl TryFrom<PullChangeWire> for PullChange {
    type Error = RemoteError;

    fn try_from(wire: PullChangeWire) -> RemoteResult<Self> {
        Ok(match wire {
            PullChangeWire::Put {
                table,
                row_id,
                plain_hash,
                fields,
                creation_time,
            } => {
                let JsonValue::Object(mut json) = fields else {
                    return Err(RemoteError::Protocol(format!(
                        "projection fields must be an object, got {fields:?}"
                    )));
                };
                json.insert("_id".to_owned(), JsonValue::String(row_id.clone()));
                if let Some(value) = creation_time {
                    json.insert("_creationTime".to_owned(), value);
                }
                Self {
                    row: RowChange {
                        op: RowChangeOp::Write,
                        table,
                        id: row_id,
                        row: Some(serde_json::to_string(&json)?),
                    },
                    plain_hash,
                }
            }
            PullChangeWire::Del {
                table,
                row_id,
                plain_hash,
            } => Self {
                row: RowChange {
                    op: RowChangeOp::Delete,
                    table,
                    id: row_id,
                    row: None,
                },
                plain_hash,
            },
        })
    }
}

/// One field's manifest as a pull carries it. A `lazy` entry is a field the query did not
/// disclose: epoch and kind alone, so a replica can hold the field, with no checkpoint, cursor,
/// or recent effects.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PullMergeWire")]
pub struct PullMerge {
    pub table: String,
    pub id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub lineage: [u8; 32],
    pub lazy: bool,
    pub checkpoint: Option<PullCheckpoint>,
    pub latest_cursor: Option<String>,
    pub recent: Option<PullRecent>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PullMergeWire {
    table: String,
    row_id: String,
    field: String,
    kind: MergeFieldKind,
    #[serde(deserialize_with = "Integral::decode")]
    epoch: i64,
    lineage: String,
    #[serde(default)]
    lazy: Option<bool>,
    #[serde(default)]
    checkpoint: Option<PullCheckpoint>,
    #[serde(default, deserialize_with = "Cursor::decode")]
    latest_cursor: Option<String>,
    #[serde(default)]
    recent: Option<PullRecent>,
}

impl TryFrom<PullMergeWire> for PullMerge {
    type Error = RemoteError;

    fn try_from(wire: PullMergeWire) -> RemoteResult<Self> {
        let lazy = wire.lazy.unwrap_or(false);
        if lazy
            && (wire.checkpoint.is_some() || wire.latest_cursor.is_some() || wire.recent.is_some())
        {
            return Err(RemoteError::Protocol(
                "embedded:pull merge lazy manifest carries history".to_owned(),
            ));
        }
        if let Some(recent) = &wire.recent {
            let effects = &recent.effects;
            if effects
                .windows(2)
                .any(|pair| pair[1].cursor < pair[0].cursor)
                || effects
                    .first()
                    .zip(recent.after.as_deref())
                    .is_some_and(|(first, after)| first.cursor.as_str() <= after)
                || effects.last().map(|last| last.cursor.as_str()) != wire.latest_cursor.as_deref()
            {
                return Err(RemoteError::Protocol(
                    "embedded:pull merge recent window is not ordered up to the latest cursor"
                        .to_owned(),
                ));
            }
        }
        let nibble = |byte: u8| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        };
        let lineage = (wire.lineage.len() == 64)
            .then(|| {
                let mut key = [0_u8; 32];
                for (slot, pair) in key
                    .iter_mut()
                    .zip(wire.lineage.as_bytes().as_chunks::<2>().0)
                {
                    *slot = nibble(pair[0])? << 4 | nibble(pair[1])?;
                }
                Some(key)
            })
            .flatten()
            .ok_or_else(|| {
                RemoteError::Protocol(
                    "embedded:pull merge lineage must be a lowercase 32-byte hex key".to_owned(),
                )
            })?;
        Ok(Self {
            table: wire.table,
            id: wire.row_id,
            field: wire.field,
            kind: wire.kind,
            epoch: wire.epoch,
            lineage,
            lazy,
            checkpoint: wire.checkpoint,
            latest_cursor: wire.latest_cursor,
            recent: wire.recent,
        })
    }
}

/// The newest applied effects, carried on the result so a replica only this far behind needs no
/// history round trip. `after` is the cursor the window follows; `None` when it starts at the
/// field's first effect.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullRecent {
    #[serde(deserialize_with = "Cursor::decode")]
    pub after: Option<String>,
    pub effects: Vec<PullEffect>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullEffect {
    #[serde(deserialize_with = "Text::decode")]
    pub effect_id: String,
    #[serde(deserialize_with = "Text::decode")]
    pub cursor: String,
    #[serde(deserialize_with = "Bytes::decode")]
    pub bytes: Vec<u8>,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullCheckpoint {
    pub id: String,
    #[serde(deserialize_with = "Integral::decode")]
    pub epoch: i64,
    #[serde(default, deserialize_with = "Cursor::decode")]
    pub through_cursor: Option<String>,
    #[serde(deserialize_with = "Index::decode")]
    pub bytes: usize,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckpointPage {
    pub checkpoint: PullCheckpoint,
    pub chunks: Vec<CheckpointChunk>,
    pub effects: Vec<PullEffect>,
    #[serde(deserialize_with = "Cursor::decode")]
    pub continue_cursor: Option<String>,
    pub is_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CausalPage {
    pub effects: Vec<PullEffect>,
    #[serde(deserialize_with = "Cursor::decode")]
    pub continue_cursor: Option<String>,
    pub is_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointChunk {
    #[serde(deserialize_with = "Index::decode")]
    pub ordinal: usize,
    #[serde(deserialize_with = "Bytes::decode")]
    pub bytes: Vec<u8>,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CursorPage {
    pub found: bool,
    #[serde(deserialize_with = "Cursor::decode")]
    pub cursor: Option<String>,
    pub is_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullMember {
    pub table: String,
    #[serde(rename = "rowId")]
    pub id: String,
}

/// The retained authored-result cache payload of a live pull: the normalized `result` skeleton
/// with each matched complete-document subtree encoded as `null` in place, plus the `resultRows`
/// addresses that splice those subtrees back at reconstruction. Absent means no cache write;
/// present-but-empty still writes the transformed-scalar cache.
#[derive(Debug, Clone, PartialEq)]
pub struct PullResult {
    pub skeleton: JsonValue,
    pub rows: Vec<PullResultRow>,
}

/// One `resultRows` address: an RFC 6901 JSON Pointer into the skeleton and the hosted row it
/// names. `row_id` stays the hosted id verbatim; reconstruction resolves hosted to local.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullResultRow {
    pub path: String,
    pub table: String,
    pub row_id: String,
}

/// One complete authorized result from the app-defined retained pull query.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "PullPageWire")]
pub struct PullPage {
    pub members: Vec<PullMember>,
    pub changes: Vec<PullChange>,
    pub merge: Vec<PullMerge>,
    pub result: Option<PullResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PullPageWire {
    members: Vec<PullMember>,
    changes: Vec<PullChange>,
    merge: Vec<PullMerge>,
    #[serde(default, deserialize_with = "Present::decode")]
    result: Option<JsonValue>,
    #[serde(default)]
    result_rows: Option<Vec<PullResultRow>>,
}

impl From<PullPageWire> for PullPage {
    fn from(wire: PullPageWire) -> Self {
        Self {
            members: wire.members,
            changes: wire.changes,
            merge: wire.merge,
            result: wire.result.map(|skeleton| PullResult {
                skeleton,
                rows: wire.result_rows.unwrap_or_default(),
            }),
        }
    }
}

/// A history page, or `None` when the deployment reports the history stale under it.
#[derive(Deserialize)]
#[serde(untagged)]
enum History<T> {
    Stale(Stale),
    Page(T),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stale {
    kind: StaleKind,
}

#[derive(Deserialize)]
enum StaleKind {
    #[serde(rename = "stale")]
    Stale,
}

impl<T: serde::de::DeserializeOwned> History<T> {
    fn decode(value: Value) -> RemoteResult<Option<T>> {
        Ok(match codec::decode(value)? {
            Self::Stale(Stale {
                kind: StaleKind::Stale,
            }) => None,
            Self::Page(page) => Some(page),
        })
    }
}

impl PullPage {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        codec::decode(value)
    }
}

impl CheckpointPage {
    pub fn decode(value: Value) -> RemoteResult<Option<Self>> {
        History::decode(value)
    }
}

impl CausalPage {
    pub fn decode(value: Value) -> RemoteResult<Option<Self>> {
        History::decode(value)
    }
}

impl CursorPage {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        codec::decode(value)
    }
}

/// Build the retained pull request. The app query runs under normal Convex auth.
pub fn args(runtime: &RuntimeWireIdentity, pull_args: &JsonValue) -> RemoteResult<ConvexArgs> {
    let JsonValue::Object(mut args) = pull_args.clone() else {
        return Err(RemoteError::Protocol(
            "retained query arguments must be an object".to_owned(),
        ));
    };
    if args.contains_key("embeddedTransport") {
        return Err(RemoteError::Protocol(
            "retained query arguments use Embedded's reserved transport field".to_owned(),
        ));
    }
    args.insert(
        "embeddedTransport".to_owned(),
        json!({
            "kind": "live",
            "component": "",
            "runtime": runtime,
            "stack": [],
            "topLevel": true,
        }),
    );
    codec::object(JsonValue::Object(args))
}

pub fn live_args(
    runtime: &RuntimeWireIdentity,
    pull_fn: &str,
    pull_args: &JsonValue,
) -> RemoteResult<ConvexArgs> {
    request("live", runtime, pull_fn, pull_args, [])
}

#[expect(
    clippy::too_many_arguments,
    reason = "one argument per field of the flat record the caller passes"
)]
pub fn checkpoint_args(
    runtime: &RuntimeWireIdentity,
    pull_fn: &str,
    pull_args: &JsonValue,
    table: &str,
    row_id: &str,
    field: &str,
    checkpoint_id: &str,
    epoch: i64,
    cursor: Option<&str>,
) -> RemoteResult<ConvexArgs> {
    request(
        "checkpoint",
        runtime,
        pull_fn,
        pull_args,
        [
            ("table", json!(table)),
            ("rowId", json!(row_id)),
            ("field", json!(field)),
            ("checkpointId", json!(checkpoint_id)),
            ("epoch", json!(epoch)),
            ("cursor", json!(cursor)),
        ],
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "one argument per field of the flat record the caller passes"
)]
pub fn causal_args(
    runtime: &RuntimeWireIdentity,
    pull_fn: &str,
    pull_args: &JsonValue,
    table: &str,
    row_id: &str,
    field: &str,
    epoch: i64,
    cursor: Option<&str>,
) -> RemoteResult<ConvexArgs> {
    request(
        "causal",
        runtime,
        pull_fn,
        pull_args,
        [
            ("table", json!(table)),
            ("rowId", json!(row_id)),
            ("field", json!(field)),
            ("epoch", json!(epoch)),
            ("cursor", json!(cursor)),
        ],
    )
}

pub fn cursor_args(
    runtime: &RuntimeWireIdentity,
    pull_fn: &str,
    pull_args: &JsonValue,
    path: &str,
    boundary: &JsonValue,
    cursor: Option<&str>,
) -> RemoteResult<ConvexArgs> {
    request(
        "cursor",
        runtime,
        pull_fn,
        pull_args,
        [
            ("path", json!(path)),
            ("boundary", boundary.clone()),
            ("cursor", json!(cursor)),
        ],
    )
}

/// One `embedded:pull` request of `kind` against the app query `pull_fn(pull_args)`.
fn request(
    kind: &str,
    runtime: &RuntimeWireIdentity,
    pull_fn: &str,
    pull_args: &JsonValue,
    fields: impl IntoIterator<Item = (&'static str, JsonValue)>,
) -> RemoteResult<ConvexArgs> {
    let JsonValue::Object(mut request) = json!({
        "kind": kind,
        "functionName": pull_fn,
        "args": pull_args,
        "runtime": runtime,
    }) else {
        unreachable!("a request literal is an object")
    };
    request.extend(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value)),
    );
    codec::object(json!({ "request": request }))
}
