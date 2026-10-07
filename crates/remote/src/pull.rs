use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use storage::{MergeFieldKind, RowChange, RowChangeOp};

use crate::{
    codec::{self, Bytes, Cursor, Index, Present, Text},
    push::RuntimeWireIdentity,
    sync::Value,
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
    /// The id the replica that inserted the row minted for it: the local id a pulling replica
    /// adopts, so an id inside a collaborative value names the row on every replica alike.
    pub lineage: Option<String>,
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
        #[serde(default)]
        lineage: Option<String>,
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
                lineage,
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
                    lineage,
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
                lineage: None,
            },
        })
    }
}

/// One field's manifest as a page carries it, read from the row alone. `latest_cursor` is the
/// commit of the field's newest group: a replica that accepted the field through it holds every
/// group, and any other pulls the history it lacks. A `lazy` entry is a field the query did not
/// disclose: its kind alone, so a replica can hold the field.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PullMergeWire")]
pub struct PullMerge {
    pub table: String,
    pub id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub lineage: [u8; 32],
    pub lazy: bool,
    pub latest_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PullMergeWire {
    table: String,
    row_id: String,
    field: String,
    kind: MergeFieldKind,
    lineage: String,
    #[serde(default)]
    lazy: Option<bool>,
    #[serde(default, deserialize_with = "Cursor::decode")]
    latest_cursor: Option<String>,
}

impl TryFrom<PullMergeWire> for PullMerge {
    type Error = RemoteError;

    fn try_from(wire: PullMergeWire) -> RemoteResult<Self> {
        let lazy = wire.lazy.unwrap_or(false);
        if lazy && wire.latest_cursor.is_some() {
            return Err(RemoteError::protocol(
                "embedded:pull merge lazy manifest carries history",
            ));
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
                RemoteError::protocol(
                    "embedded:pull merge lineage must be a lowercase 32-byte hex key",
                )
            })?;
        Ok(Self {
            table: wire.table,
            id: wire.row_id,
            field: wire.field,
            kind: wire.kind,
            lineage,
            lazy,
            latest_cursor: wire.latest_cursor,
        })
    }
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
    /// What a replica standing on a state image needs to resolve this effect's witnesses.
    #[serde(default, deserialize_with = "Bytes::optional")]
    pub learned: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullCheckpoint {
    pub id: String,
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
    /// The field's state image, offered when it has one.
    #[serde(default)]
    pub checkpoint: Option<PullCheckpoint>,
}

/// A causal read's answer: a page of the log, or `Stale` when the log is gone where the read
/// starts, offering the field's state image when it has one.
pub enum CausalAnswer {
    Page(CausalPage),
    Stale(Option<PullCheckpoint>),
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
#[serde(rename_all = "camelCase")]
pub struct PullMember {
    pub table: String,
    #[serde(rename = "rowId")]
    pub id: String,
}

/// The retained authored-result cache payload of a page: the normalized `result` skeleton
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
    /// The deployment's snapshot these rows were read at, in server milliseconds: the transition
    /// or mutation response that carried them, never one the turn reached afterwards.
    pub read_at: Option<f64>,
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
            read_at: None,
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
    #[serde(default)]
    checkpoint: Option<PullCheckpoint>,
}

#[derive(Deserialize)]
enum StaleKind {
    #[serde(rename = "stale")]
    Stale,
}

impl<T: serde::de::DeserializeOwned> History<T> {
    fn decode(value: Value) -> RemoteResult<Result<T, Option<PullCheckpoint>>> {
        Ok(match codec::decode(value)? {
            Self::Stale(Stale {
                kind: StaleKind::Stale,
                checkpoint,
            }) => Err(checkpoint),
            Self::Page(page) => Ok(page),
        })
    }
}

impl PullPage {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        codec::decode(value)
    }
}

/// An image read's answer: a page of the image and the tail past its cut, or `Stale` when the
/// image moved on, offering the field's newest image when it has one.
pub enum CheckpointAnswer {
    Page(CheckpointPage),
    Stale(Option<PullCheckpoint>),
}

impl CheckpointAnswer {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        Ok(match History::decode(value)? {
            Ok(page) => Self::Page(page),
            Err(offered) => Self::Stale(offered),
        })
    }
}

/// A batched causal read's answer: one answer per field it named, in order.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CausalBatch {
    answers: Vec<History<CausalPage>>,
}

impl CausalAnswer {
    /// The answers of a batched causal read, one per field it named, in order.
    pub fn decode_batch(value: Value) -> RemoteResult<Vec<Self>> {
        let batch: CausalBatch = codec::decode(value)?;
        Ok(batch
            .answers
            .into_iter()
            .map(|answer| match answer {
                History::Page(page) => Self::Page(page),
                History::Stale(Stale { checkpoint, .. }) => Self::Stale(checkpoint),
            })
            .collect())
    }
}

/// The page a history read is authorized by: the replica holding it, at its epoch, and its id.
#[derive(Clone, Copy)]
pub struct HeldBy<'a> {
    pub replica_id: &'a str,
    pub epoch: i64,
    pub page_id: &'a str,
}

pub fn checkpoint_args(
    runtime: &RuntimeWireIdentity,
    page: HeldBy<'_>,
    table: &str,
    row_id: &str,
    field: &str,
    checkpoint_id: &str,
    cursor: Option<&str>,
) -> RemoteResult<ConvexArgs> {
    request(
        "checkpoint",
        runtime,
        page,
        [
            ("table", json!(table)),
            ("rowId", json!(row_id)),
            ("field", json!(field)),
            ("checkpointId", json!(checkpoint_id)),
            ("cursor", json!(cursor)),
        ],
    )
}

/// One field a batched causal read asks for: where it is and the cursor it reads past.
#[derive(Clone, Copy)]
pub struct CausalRead<'a> {
    pub table: &'a str,
    pub row_id: &'a str,
    pub field: &'a str,
    pub cursor: Option<&'a str>,
}

/// One causal read of up to [`storage::WIRE_HISTORY_FIELDS`] fields of the page `page` holds.
pub fn causal_args(
    runtime: &RuntimeWireIdentity,
    page: HeldBy<'_>,
    reads: &[CausalRead<'_>],
) -> RemoteResult<ConvexArgs> {
    request(
        "causal",
        runtime,
        page,
        [(
            "reads",
            JsonValue::Array(
                reads
                    .iter()
                    .map(|read| {
                        json!({
                            "table": read.table,
                            "rowId": read.row_id,
                            "field": read.field,
                            "cursor": read.cursor,
                        })
                    })
                    .collect(),
            ),
        )],
    )
}

/// One `embedded:pull` history request of `kind` for a row of the page `page`.
fn request(
    kind: &str,
    runtime: &RuntimeWireIdentity,
    page: HeldBy<'_>,
    fields: impl IntoIterator<Item = (&'static str, JsonValue)>,
) -> RemoteResult<ConvexArgs> {
    let JsonValue::Object(mut request) = json!({
        "kind": kind,
        "replicaId": page.replica_id,
        "epoch": page.epoch,
        "pageId": page.page_id,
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
