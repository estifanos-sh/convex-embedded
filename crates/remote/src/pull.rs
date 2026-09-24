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

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> RuntimeWireIdentity {
        RuntimeWireIdentity {
            schema_hash: "schema-1".to_owned(),
            module_graph_hash: "modules-1".to_owned(),
            contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
        }
    }

    fn page(value: JsonValue) -> RemoteResult<PullPage> {
        PullPage::decode(Value::try_from(value).unwrap())
    }

    fn merge(entry: &JsonValue) -> RemoteResult<PullMerge> {
        page(json!({ "members": [], "changes": [], "merge": [entry] }))
            .map(|page| page.merge.into_iter().next().unwrap())
    }

    #[test]
    fn args_carry_live_transport_on_the_authored_query_and_nothing_else() {
        let out = super::args(&runtime(), &json!({ "channel": "live" })).unwrap();
        let out = JsonValue::from(Value::Object(out));
        assert_eq!(out["channel"], "live");
        assert_eq!(out["embeddedTransport"]["kind"], "live");
        assert_eq!(out["embeddedTransport"]["topLevel"], true);
        assert_eq!(
            out["embeddedTransport"]["runtime"]["schemaHash"],
            "schema-1"
        );
        for key in ["functionName", "args", "cursor", "members"] {
            assert!(out["embeddedTransport"].get(key).is_none());
        }
        assert!(super::args(&runtime(), &json!({ "embeddedTransport": {} })).is_err());
    }

    #[test]
    fn live_args_address_an_authoritative_one_shot_refresh() {
        let out = live_args(&runtime(), "messages:list", &json!({ "channel": "live" })).unwrap();
        let request = JsonValue::from(Value::Object(out))["request"].clone();
        assert_eq!(request["kind"], "live");
        assert_eq!(request["functionName"], "messages:list");
        assert_eq!(request["args"], json!({ "channel": "live" }));
        assert!(request.get("runtime").is_some());
    }

    #[test]
    fn decode_reads_snapshot_page() {
        let page = page(json!({
            "members": [{ "table": "messages", "rowId": "m1" }],
            "changes": [
                { "plainHash": "h1", "op": "put", "table": "messages", "rowId": "m1", "fields": { "text": "hi" }, "creationTime": 3 },
                { "plainHash": "h2", "op": "del", "table": "messages", "rowId": "m2" },
            ],
            "merge": [],
        }))
        .unwrap();
        assert_eq!(
            page.members,
            vec![PullMember {
                table: "messages".to_owned(),
                id: "m1".to_owned(),
            }]
        );
        assert_eq!(page.changes[0].row.op, RowChangeOp::Write);
        assert_eq!(
            page.changes[0].row.row.as_deref(),
            Some(r#"{"text":"hi","_id":"m1","_creationTime":3.0}"#)
        );
        assert_eq!(page.changes[1].row.op, RowChangeOp::Delete);
        assert!(page.changes[1].row.row.is_none());
        assert!(page.result.is_none());
    }

    #[test]
    fn decode_reads_a_lazy_manifest_and_refuses_one_carrying_history() {
        let lazy = merge(&json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "epoch": 2, "lazy": true,
        }))
        .unwrap();
        assert!(lazy.lazy);
        assert!(lazy.latest_cursor.is_none());
        assert!(merge(&json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "epoch": 2, "lazy": true, "latestCursor": "cursor-9",
        }))
        .is_err());
    }

    #[test]
    fn decode_reads_the_recent_window_up_to_the_latest_cursor() {
        let effect = |id: &str, cursor: &str| json!({ "effectId": id, "cursor": cursor, "bytes": { "$bytes": "AQ==" }, "hash": "h" });
        let entry = |after: JsonValue, effects: Vec<JsonValue>| {
            json!({
                "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
                "epoch": 2, "latestCursor": "cursor-9",
                "recent": { "after": after, "effects": effects },
            })
        };
        let recent = merge(&entry(
            json!("cursor-7"),
            vec![effect("e8", "cursor-8"), effect("e9", "cursor-9")],
        ))
        .unwrap()
        .recent
        .unwrap();
        assert_eq!(recent.after.as_deref(), Some("cursor-7"));
        assert_eq!(recent.effects.len(), 2);
        assert!(
            merge(&entry(json!(null), vec![effect("e8", "cursor-8")])).is_err(),
            "a window that stops short of the latest cursor is not a window"
        );
        assert!(merge(&entry(json!(""), vec![effect("e9", "cursor-9")])).is_err());
        assert!(merge(&entry(json!(null), vec![effect("", "cursor-9")])).is_err());
        // The effects one commit applied share its cursor: the deployment orders a field's log
        // by commit timestamp, so a window may hold equal consecutive cursors.
        let shared = merge(&entry(
            json!("cursor-7"),
            vec![effect("e8", "cursor-9"), effect("e9", "cursor-9")],
        ))
        .unwrap()
        .recent
        .unwrap();
        assert_eq!(shared.effects.len(), 2);
    }

    #[test]
    fn decode_reads_a_merge_change_and_its_checkpoint_manifest() {
        let merge = merge(&json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "epoch": 2, "latestCursor": "cursor-9",
            "checkpoint": { "id": "ready-1", "epoch": 2, "throughCursor": "cursor-8", "bytes": 2, "hash": "checkpoint-hash" },
        }))
        .unwrap();
        assert_eq!(
            (merge.table.as_str(), merge.id.as_str()),
            ("documents", "d1")
        );
        assert_eq!(merge.kind, MergeFieldKind::Text);
        assert_eq!(merge.epoch, 2);
        assert_eq!(
            merge.checkpoint,
            Some(PullCheckpoint {
                id: "ready-1".to_owned(),
                epoch: 2,
                through_cursor: Some("cursor-8".to_owned()),
                bytes: 2,
                hash: "checkpoint-hash".to_owned(),
            })
        );
        assert_eq!(merge.latest_cursor.as_deref(), Some("cursor-9"));
    }

    #[test]
    fn decode_rejects_a_malformed_checkpoint_manifest_or_cursor() {
        let entry = |checkpoint: JsonValue, cursor: JsonValue| {
            json!({
                "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
                "epoch": 2, "latestCursor": cursor, "checkpoint": checkpoint,
            })
        };
        let manifest = json!({ "id": "ready-1", "epoch": 2, "throughCursor": "cursor-8", "bytes": 2, "hash": "h" });
        assert!(merge(&entry(manifest.clone(), json!("cursor-9"))).is_ok());
        assert!(merge(&entry(manifest.clone(), json!(""))).is_err());
        let mut no_epoch = manifest.clone();
        no_epoch.as_object_mut().unwrap().remove("epoch");
        assert!(merge(&entry(no_epoch, json!("cursor-9"))).is_err());
        let mut fractional = manifest;
        fractional["bytes"] = json!(1.5);
        assert!(merge(&entry(fractional, json!("cursor-9"))).is_err());
    }

    #[test]
    fn decode_reads_a_bounded_checkpoint_page_and_a_stale_outcome() {
        let value = Value::try_from(json!({
            "checkpoint": { "id": "ready-1", "epoch": 2, "throughCursor": "cursor-8", "bytes": 3, "hash": "whole" },
            "chunks": [{ "ordinal": 0, "bytes": { "$bytes": "AQI=" }, "hash": "chunk" }],
            "effects": [],
            "continueCursor": "cursor:8",
            "isDone": false,
        }))
        .unwrap();
        let page = CheckpointPage::decode(value).unwrap().unwrap();
        assert_eq!(page.checkpoint.id, "ready-1");
        assert_eq!(page.chunks[0].ordinal, 0);
        assert_eq!(page.chunks[0].bytes, vec![1, 2]);
        assert_eq!(page.continue_cursor.as_deref(), Some("cursor:8"));
        assert!(!page.is_done);

        let stale = Value::try_from(json!({ "kind": "stale" })).unwrap();
        assert_eq!(CheckpointPage::decode(stale.clone()).unwrap(), None);
        assert_eq!(CausalPage::decode(stale).unwrap(), None);
        let done =
            Value::try_from(json!({ "effects": [], "continueCursor": null, "isDone": true }))
                .unwrap();
        assert!(CausalPage::decode(done).unwrap().unwrap().is_done);
        let empty =
            Value::try_from(json!({ "effects": [], "continueCursor": "", "isDone": false }))
                .unwrap();
        assert!(CausalPage::decode(empty).is_err());
    }

    #[test]
    fn cursor_request_and_result_keep_the_exact_boundary() {
        let request = cursor_args(
            &runtime(),
            "messages:page",
            &json!({ "paginationOpts": { "cursor": null, "numItems": 1 } }),
            "/paginationOpts/cursor",
            &json!({ "rowId": "hosted-boundary", "values": [{ "field": "_id", "value": "hosted-boundary" }] }),
            Some("hosted-cursor"),
        )
        .unwrap();
        let request = JsonValue::from(Value::Object(request))["request"].clone();
        assert_eq!(request["kind"], "cursor");
        assert!(request["boundary"].is_object());
        assert_eq!(request["cursor"], "hosted-cursor");

        let result =
            Value::try_from(json!({ "found": true, "cursor": "resolved-cursor", "isDone": false }))
                .unwrap();
        assert_eq!(
            CursorPage::decode(result).unwrap(),
            CursorPage {
                found: true,
                cursor: Some("resolved-cursor".to_owned()),
                is_done: false,
            }
        );
    }

    #[test]
    fn decode_reads_the_retained_result_and_its_rows() {
        let result = page(json!({
            "members": [{ "table": "documents", "rowId": "j57" }],
            "changes": [],
            "merge": [],
            "result": { "latest": null, "total": 42 },
            "resultRows": [{ "path": "/latest", "table": "documents", "rowId": "j57" }],
        }))
        .unwrap()
        .result
        .unwrap();
        assert_eq!(result.skeleton, json!({ "latest": null, "total": 42.0 }));
        assert_eq!(
            result.rows,
            vec![PullResultRow {
                path: "/latest".to_owned(),
                table: "documents".to_owned(),
                row_id: "j57".to_owned(),
            }]
        );
        let scalar = page(json!({ "members": [], "changes": [], "merge": [], "result": 42 }))
            .unwrap()
            .result
            .unwrap();
        assert_eq!(scalar.skeleton, json!(42.0));
        assert!(scalar.rows.is_empty());
        let null = page(json!({ "members": [], "changes": [], "merge": [], "result": null }))
            .unwrap()
            .result
            .unwrap();
        assert_eq!(null.skeleton, JsonValue::Null);
    }

    #[test]
    fn decode_rejects_a_result_without_membership() {
        assert!(page(json!({ "changes": [], "merge": [] }))
            .unwrap_err()
            .to_string()
            .contains("members"));
    }

    #[test]
    fn decode_allows_a_merge_cursor_without_a_checkpoint() {
        let merge = merge(&json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "epoch": 0, "latestCursor": "cursor-1",
        }))
        .unwrap();
        assert_eq!(merge.latest_cursor.as_deref(), Some("cursor-1"));
        assert!(merge.checkpoint.is_none());
    }
}
