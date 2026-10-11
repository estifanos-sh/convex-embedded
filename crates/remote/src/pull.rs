use storage::{MergeFieldKind, RowChange, RowChangeOp};

use crate::{
    codec::Object, fields::Fields, push::RuntimeWireIdentity, sync::Value, ConvexArgs, RemoteError,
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
    fn decode(value: Value) -> RemoteResult<Self> {
        let mut wire = Fields::open(value, "pull change")?;
        let op = wire.string("op")?;
        let table = wire.string("table")?;
        let row_id = wire.string("rowId")?;
        let plain_hash = wire.string("plainHash")?;
        Ok(match op.as_str() {
            "put" => {
                let Value::Object(mut fields) = wire.required("fields")? else {
                    return Err(wire.invalid("fields", "an object"));
                };
                fields.insert("_id".to_owned(), Value::String(row_id.clone()));
                if let Some(value) = wire.optional("creationTime") {
                    fields.insert("_creationTime".to_owned(), value);
                }
                Self {
                    row: RowChange {
                        op: RowChangeOp::Write,
                        table,
                        id: row_id,
                        row: Some(Value::Object(fields)),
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
    pub latest_cursor: Option<i64>,
}

impl PullMerge {
    fn decode(value: Value) -> RemoteResult<Self> {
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
        let lineage = wire.digest("lineage")?;
        let lazy = wire.optional_boolean("lazy")?.unwrap_or(false);
        let latest_cursor = wire.optional_commit("latestCursor")?;
        if lazy && latest_cursor.is_some() {
            return Err(RemoteError::protocol(
                "embedded:pull merge lazy manifest carries history",
            ));
        }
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
    pub effect_id: storage::EffectId,
    pub cursor: i64,
    pub bytes: Vec<u8>,
    pub hash: storage::Digest,
    /// What a replica standing on a state image needs to resolve this effect's witnesses.
    pub learned: Option<Vec<u8>>,
}

impl PullEffect {
    fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "pull effect")?;
        Ok(Self {
            effect_id: fields.digest("effectId")?,
            cursor: fields.commit("cursor")?,
            bytes: fields.bytes("bytes")?,
            hash: fields.digest("hash")?,
            learned: fields.optional_bytes("learned")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullCheckpoint {
    pub id: String,
    pub through_cursor: Option<i64>,
    pub bytes: usize,
    pub hash: storage::Digest,
}

impl PullCheckpoint {
    fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "pull checkpoint")?;
        Ok(Self {
            id: fields.string("id")?,
            through_cursor: fields.optional_commit("throughCursor")?,
            bytes: fields.index("bytes")?,
            hash: fields.digest("hash")?,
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
    pub continue_cursor: Option<ImageCursor>,
    pub is_done: bool,
}

/// Where an image transfer stands: at a chunk of the image, or past a commit of the log beyond
/// the image's cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageCursor {
    Chunk(usize),
    Commit(i64),
}

impl ImageCursor {
    /// The cursor `value` names, `None` for `null`.
    fn decode(value: Value) -> RemoteResult<Option<Self>> {
        if matches!(value, Value::Null) {
            return Ok(None);
        }
        let mut fields = Fields::exact(value, "image cursor", &["chunk", "commit"])?;
        let cursor = if fields.peek("chunk").is_some() {
            Self::Chunk(fields.index("chunk")?)
        } else {
            Self::Commit(fields.commit("commit")?)
        };
        if !fields.is_empty() {
            return Err(fields.invalid("chunk", "one of chunk and commit"));
        }
        Ok(Some(cursor))
    }

    fn value(cursor: Option<Self>) -> RemoteResult<Value> {
        Ok(match cursor {
            None => Value::Null,
            Some(Self::Chunk(chunk)) => Object::default()
                .number(
                    "chunk",
                    i64::try_from(chunk)
                        .map_err(|_| RemoteError::protocol("image chunk cursor overflows"))?,
                )
                .finish(),
            Some(Self::Commit(commit)) => Object::default().commit("commit", Some(commit)).finish(),
        })
    }
}

impl CheckpointPage {
    fn decode(value: Value) -> RemoteResult<Self> {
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
            continue_cursor: ImageCursor::decode(fields.required("continueCursor")?)?,
            is_done: fields.boolean("isDone")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CausalPage {
    pub effects: Vec<PullEffect>,
    pub continue_cursor: Option<i64>,
    pub is_done: bool,
    /// The field's state image, offered when it has one.
    pub checkpoint: Option<PullCheckpoint>,
}

impl CausalPage {
    fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(
            value,
            "causal page",
            &["effects", "continueCursor", "isDone", "checkpoint"],
        )?;
        Ok(Self {
            effects: each(fields.array("effects")?, PullEffect::decode)?,
            continue_cursor: fields.nullable_commit("continueCursor")?,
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
    pub hash: storage::Digest,
}

impl CheckpointChunk {
    fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "checkpoint chunk")?;
        Ok(Self {
            ordinal: fields.index("ordinal")?,
            bytes: fields.bytes("bytes")?,
            hash: fields.digest("hash")?,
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
    pub(crate) fn decode_all(value: Value) -> RemoteResult<Vec<Self>> {
        let Value::Array(items) = value else {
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
    pub skeleton: Value,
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
    pub(crate) fn decode_all(value: Value) -> RemoteResult<Vec<Self>> {
        let Value::Array(items) = value else {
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
    /// The files the page's rows name, as the deployment answered them where it ran the page.
    pub files: Vec<storage::RemoteFile>,
    pub result: Option<PullResult>,
    /// The deployment's snapshot these rows were read at, in server milliseconds: the transition
    /// or mutation response that carried them, never one the turn reached afterwards.
    pub read_at: Option<f64>,
}

impl PullPage {
    /// The page the result fields `fields` hold, none of them past a page's own.
    pub(crate) fn fields(mut fields: Fields) -> RemoteResult<Self> {
        fields.only(&[
            "members",
            "changes",
            "merge",
            "files",
            "result",
            "resultRows",
        ])?;
        let members = PullMember::decode_all(fields.required("members")?)?;
        let changes = each(fields.array("changes")?, PullChange::decode)?;
        let merge = each(fields.array("merge")?, PullMerge::decode)?;
        let files = each(fields.array("files")?, PullFile::decode)?;
        let result = fields.present("result");
        let rows = fields
            .optional("resultRows")
            .map(PullResultRow::decode_all)
            .transpose()?;
        Ok(Self {
            members,
            changes,
            merge,
            files,
            result: result.map(|skeleton| PullResult {
                skeleton,
                rows: rows.unwrap_or_default(),
            }),
            read_at: None,
        })
    }
}

/// A file a page's rows name: its hosted id and what the deployment holds of it, `null` once it
/// holds no such file.
struct PullFile;

impl PullFile {
    fn decode(value: Value) -> RemoteResult<storage::RemoteFile> {
        let mut fields = Fields::exact(value, "page file", &["storageId", "file"])?;
        let storage_id = fields.string("storageId")?;
        let file = match fields.required("file")? {
            Value::Null => None,
            file => {
                let mut file = Fields::exact(
                    file,
                    "hosted file",
                    &["sha256", "size", "contentType", "creationTime", "url"],
                )?;
                Some(storage::HostedFile {
                    sha256: file.string("sha256")?,
                    size: Self::count(&mut file, "size")?,
                    content_type: file.present_string("contentType")?,
                    created_time: Self::count(&mut file, "creationTime")?,
                    url: file.string("url")?,
                })
            }
        };
        Ok(storage::RemoteFile { storage_id, file })
    }

    fn count(fields: &mut Fields, name: &str) -> RemoteResult<i64> {
        let count = fields.index(name)?;
        i64::try_from(count).map_err(|_| fields.invalid(name, "a count within i64"))
    }
}

/// A history answer: the page `decode` reads, or `Err` with the image the deployment offers when
/// it reports the history stale under the read.
fn history<T>(
    value: Value,
    decode: fn(Value) -> RemoteResult<T>,
) -> RemoteResult<Result<T, Option<PullCheckpoint>>> {
    let stale = matches!(&value, Value::Object(fields)
        if matches!(fields.get("kind"), Some(Value::String(kind)) if kind == "stale"));
    if !stale {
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
    /// The answers of a batched image read, one per field it named, in order.
    pub fn decode_batch(value: Value) -> RemoteResult<Vec<Self>> {
        let mut batch = Fields::exact(value, "image batch", &["images"])?;
        each(batch.array("images")?, |answer| {
            Ok(match history(answer, CheckpointPage::decode)? {
                Ok(page) => Self::Page(page),
                Err(offered) => Self::Stale(offered),
            })
        })
    }
}

impl CausalAnswer {
    /// The answers of a batched causal read, one per field it named, in order.
    pub fn decode_batch(value: Value) -> RemoteResult<Vec<Self>> {
        let mut batch = Fields::exact(value, "causal batch", &["answers"])?;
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
    items: Vec<Value>,
    decode: impl FnMut(Value) -> RemoteResult<T>,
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

/// One field a batched image read asks for: where it is, the image it pages and where it is in
/// that image's transfer.
#[derive(Clone, Copy)]
pub struct ImageRead<'a> {
    pub table: &'a str,
    pub row_id: &'a str,
    pub field: &'a str,
    pub checkpoint_id: &'a str,
    pub cursor: Option<ImageCursor>,
}

/// One image read of up to [`storage::WIRE_HISTORY_FIELDS`] fields of the page `page` holds.
pub fn checkpoint_args(
    runtime: &RuntimeWireIdentity,
    page: HeldBy<'_>,
    reads: &[ImageRead<'_>],
) -> RemoteResult<ConvexArgs> {
    let reads = reads
        .iter()
        .map(|read| {
            Ok(Object::default()
                .text("table", read.table)
                .text("rowId", read.row_id)
                .text("field", read.field)
                .text("checkpointId", read.checkpoint_id)
                .value("cursor", ImageCursor::value(read.cursor)?)
                .finish())
        })
        .collect::<RemoteResult<Vec<_>>>()?;
    Ok(request("checkpoint", runtime, page)
        .value("reads", Value::Array(reads))
        .request())
}

/// One field a batched causal read asks for: where it is and the cursor it reads past.
#[derive(Clone, Copy)]
pub struct CausalRead<'a> {
    pub table: &'a str,
    pub row_id: &'a str,
    pub field: &'a str,
    pub cursor: Option<i64>,
}

/// One causal read of up to [`storage::WIRE_HISTORY_FIELDS`] fields of the page `page` holds.
pub fn causal_args(
    runtime: &RuntimeWireIdentity,
    page: HeldBy<'_>,
    reads: &[CausalRead<'_>],
) -> RemoteResult<ConvexArgs> {
    let reads = reads
        .iter()
        .map(|read| {
            Object::default()
                .text("table", read.table)
                .text("rowId", read.row_id)
                .text("field", read.field)
                .commit("cursor", read.cursor)
                .finish()
        })
        .collect();
    Ok(request("causal", runtime, page)
        .value("reads", Value::Array(reads))
        .request())
}

/// One `embedded:pull` history request of `kind` for a row of the page `page`.
fn request(kind: &str, runtime: &RuntimeWireIdentity, page: HeldBy<'_>) -> Object {
    Object::default()
        .text("kind", kind)
        .text("replicaId", page.replica_id)
        .number("epoch", page.epoch)
        .text("pageId", page.page_id)
        .value("runtime", runtime.value())
}
