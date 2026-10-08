use serde_json::{json, Value as JsonValue};
use storage::{MergeFieldKind, RowChange, RowChangeOp};

use crate::{
    codec, fields::Fields, push::RuntimeWireIdentity, sync::Value, ConvexArgs, RemoteError,
    RemoteResult,
};

/// One authoritative app-row change returned by the retained pull query. Merge bytes travel in
/// the response's separate `merge` collection so they can carry a checkpoint plus an ordered
/// payload tail.
#[derive(Debug, Clone, PartialEq)]
pub struct PullChange {
    pub row: RowChange,
    pub plain_hash: String,
    /// The id the replica that inserted the row minted for it: the local id a pulling replica
    /// adopts, so an id inside a collaborative value names the row on every replica alike.
    pub lineage: Option<String>,
}

impl PullChange {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut wire = Fields::open(value, "pull change")?;
        let op = wire.string("op")?;
        let table = wire.string("table")?;
        let row_id = wire.string("rowId")?;
        let plain_hash = wire.string("plainHash")?;
        Ok(match op.as_str() {
            "put" => {
                let fields = wire.required("fields")?;
                let JsonValue::Object(mut json) = fields else {
                    return Err(RemoteError::Protocol(format!(
                        "projection fields must be an object, got {fields:?}"
                    )));
                };
                json.insert("_id".to_owned(), JsonValue::String(row_id.clone()));
                if let Some(value) = wire.optional("creationTime") {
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
                    lineage: wire.optional_string("lineage")?,
                }
            }
            "del" => Self {
                row: RowChange {
                    op: RowChangeOp::Delete,
                    table,
                    id: row_id,
                    row: None,
                },
                plain_hash,
                lineage: None,
            },
            _ => return Err(RemoteError::protocol("pull change names an unknown op")),
        })
    }
}

/// One field's manifest as a page carries it, read from the row alone. `latest_cursor` is the
/// commit of the field's newest group: a replica that accepted the field through it holds every
/// group, and any other pulls the history it lacks. A `lazy` entry is a field the query did not
/// disclose: its kind alone, so a replica can hold the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullMerge {
    pub table: String,
    pub id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub lineage: [u8; 32],
    pub lazy: bool,
    pub latest_cursor: Option<String>,
}

impl PullMerge {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut wire = Fields::exact(
            value,
            "pull merge",
            &[
                "table",
                "rowId",
                "field",
                "kind",
                "lineage",
                "lazy",
                "latestCursor",
            ],
        )?;
        let table = wire.string("table")?;
        let id = wire.string("rowId")?;
        let field = wire.string("field")?;
        let kind = wire.kind("kind")?;
        let lineage = wire.string("lineage")?;
        let lazy = wire.optional_boolean("lazy")?.unwrap_or(false);
        let latest_cursor = wire.optional_cursor("latestCursor")?;
        if lazy && latest_cursor.is_some() {
            return Err(RemoteError::protocol(
                "embedded:pull merge lazy manifest carries history",
            ));
        }
        let nibble = |byte: u8| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        };
        let lineage = (lineage.len() == 64)
            .then(|| {
                let mut key = [0_u8; 32];
                for (slot, pair) in key.iter_mut().zip(lineage.as_bytes().as_chunks::<2>().0) {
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
            table,
            id,
            field,
            kind,
            lineage,
            lazy,
            latest_cursor,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullEffect {
    pub effect_id: String,
    pub cursor: String,
    pub bytes: Vec<u8>,
    pub hash: String,
    /// What a replica standing on a state image needs to resolve this effect's witnesses.
    pub learned: Option<Vec<u8>>,
}

impl PullEffect {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "pull effect")?;
        Ok(Self {
            effect_id: fields.text("effectId")?,
            cursor: fields.text("cursor")?,
            bytes: fields.bytes("bytes")?,
            hash: fields.string("hash")?,
            learned: fields.optional_bytes("learned")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullCheckpoint {
    pub id: String,
    pub through_cursor: Option<String>,
    pub bytes: usize,
    pub hash: String,
}

impl PullCheckpoint {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "pull checkpoint")?;
        Ok(Self {
            id: fields.string("id")?,
            through_cursor: fields.optional_cursor("throughCursor")?,
            bytes: fields.index("bytes")?,
            hash: fields.string("hash")?,
        })
    }

    fn optional(fields: &mut Fields) -> RemoteResult<Option<Self>> {
        fields.optional("checkpoint").map(Self::decode).transpose()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointPage {
    pub checkpoint: PullCheckpoint,
    pub chunks: Vec<CheckpointChunk>,
    pub effects: Vec<PullEffect>,
    pub continue_cursor: Option<String>,
    pub is_done: bool,
}

impl CheckpointPage {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::exact(
            value,
            "checkpoint page",
            &[
                "checkpoint",
                "chunks",
                "effects",
                "continueCursor",
                "isDone",
            ],
        )?;
        Ok(Self {
            checkpoint: PullCheckpoint::decode(fields.required("checkpoint")?)?,
            chunks: each(fields.array("chunks")?, CheckpointChunk::decode)?,
            effects: each(fields.array("effects")?, PullEffect::decode)?,
            continue_cursor: fields.cursor("continueCursor")?,
            is_done: fields.boolean("isDone")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CausalPage {
    pub effects: Vec<PullEffect>,
    pub continue_cursor: Option<String>,
    pub is_done: bool,
    /// The field's state image, offered when it has one.
    pub checkpoint: Option<PullCheckpoint>,
}

impl CausalPage {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::exact(
            value,
            "causal page",
            &["effects", "continueCursor", "isDone", "checkpoint"],
        )?;
        Ok(Self {
            effects: each(fields.array("effects")?, PullEffect::decode)?,
            continue_cursor: fields.cursor("continueCursor")?,
            is_done: fields.boolean("isDone")?,
            checkpoint: PullCheckpoint::optional(&mut fields)?,
        })
    }
}

/// A causal read's answer: a page of the log, or `Stale` when the log is gone where the read
/// starts, offering the field's state image when it has one.
pub enum CausalAnswer {
    Page(CausalPage),
    Stale(Option<PullCheckpoint>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointChunk {
    pub ordinal: usize,
    pub bytes: Vec<u8>,
    pub hash: String,
}

impl CheckpointChunk {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "checkpoint chunk")?;
        Ok(Self {
            ordinal: fields.index("ordinal")?,
            bytes: fields.bytes("bytes")?,
            hash: fields.string("hash")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullMember {
    pub table: String,
    pub id: String,
}

impl PullMember {
    /// Every member a wire array names.
    pub(crate) fn decode_all(value: JsonValue) -> RemoteResult<Vec<Self>> {
        let JsonValue::Array(items) = value else {
            return Err(RemoteError::protocol("page members must be an array"));
        };
        each(items, |value| {
            let mut fields = Fields::open(value, "page member")?;
            Ok(Self {
                table: fields.string("table")?,
                id: fields.string("rowId")?,
            })
        })
    }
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResultRow {
    pub path: String,
    pub table: String,
    pub row_id: String,
}

impl PullResultRow {
    /// Every address a wire array names.
    pub(crate) fn decode_all(value: JsonValue) -> RemoteResult<Vec<Self>> {
        let JsonValue::Array(items) = value else {
            return Err(RemoteError::protocol("result rows must be an array"));
        };
        each(items, |value| {
            let mut fields = Fields::open(value, "result row")?;
            Ok(Self {
                path: fields.string("path")?,
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
            })
        })
    }
}

/// One complete authorized result from the app-defined retained pull query.
#[derive(Debug, Clone, PartialEq)]
pub struct PullPage {
    pub members: Vec<PullMember>,
    pub changes: Vec<PullChange>,
    pub merge: Vec<PullMerge>,
    pub result: Option<PullResult>,
    /// The deployment's snapshot these rows were read at, in server milliseconds: the transition
    /// or mutation response that carried them, never one the turn reached afterwards.
    pub read_at: Option<f64>,
}

impl PullPage {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        Self::decode_json(JsonValue::from(value))
    }

    pub(crate) fn decode_json(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::exact(
            value,
            "pull page",
            &["members", "changes", "merge", "result", "resultRows"],
        )?;
        let members = PullMember::decode_all(fields.required("members")?)?;
        let changes = each(fields.array("changes")?, PullChange::decode)?;
        let merge = each(fields.array("merge")?, PullMerge::decode)?;
        let result = fields.present("result");
        let rows = fields
            .optional("resultRows")
            .map(PullResultRow::decode_all)
            .transpose()?;
        Ok(Self {
            members,
            changes,
            merge,
            result: result.map(|skeleton| PullResult {
                skeleton,
                rows: rows.unwrap_or_default(),
            }),
            read_at: None,
        })
    }
}

/// A history answer: the page `decode` reads, or `Err` with the image the deployment offers when
/// it reports the history stale under the read.
fn history<T>(
    value: JsonValue,
    decode: fn(JsonValue) -> RemoteResult<T>,
) -> RemoteResult<Result<T, Option<PullCheckpoint>>> {
    if value.get("kind").and_then(JsonValue::as_str) != Some("stale") {
        return decode(value).map(Ok);
    }
    let mut fields = Fields::exact(value, "stale history", &["kind", "checkpoint"])?;
    Ok(Err(PullCheckpoint::optional(&mut fields)?))
}

/// An image read's answer: a page of the image and the tail past its cut, or `Stale` when the
/// image moved on, offering the field's newest image when it has one.
pub enum CheckpointAnswer {
    Page(CheckpointPage),
    Stale(Option<PullCheckpoint>),
}

impl CheckpointAnswer {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        Ok(
            match history(JsonValue::from(value), CheckpointPage::decode)? {
                Ok(page) => Self::Page(page),
                Err(offered) => Self::Stale(offered),
            },
        )
    }
}

impl CausalAnswer {
    /// The answers of a batched causal read, one per field it named, in order.
    pub fn decode_batch(value: Value) -> RemoteResult<Vec<Self>> {
        let mut batch = Fields::exact(JsonValue::from(value), "causal batch", &["answers"])?;
        each(batch.array("answers")?, |answer| {
            Ok(match history(answer, CausalPage::decode)? {
                Ok(page) => Self::Page(page),
                Err(offered) => Self::Stale(offered),
            })
        })
    }
}

/// Every item of a wire array, each decoded by `decode`.
fn each<T>(
    items: Vec<JsonValue>,
    decode: impl FnMut(JsonValue) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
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
