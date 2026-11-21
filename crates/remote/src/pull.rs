use std::collections::BTreeMap;

use storage::{RowChange, RowChangeOp};
use value::{Domain, Hasher, Hex};

use crate::{
    RemoteError, RemoteResult,
    fields::Fields,
    sync::{Timestamp, Value},
};

/// One authoritative app-row change returned by the retained pull query.
#[derive(Debug, Clone, PartialEq)]
pub struct PullChange {
    pub row: RowChange,
    pub plain_hash: String,
    /// docs/spec/sync/pages.yaml, Fingerprint
    pub fingerprint: storage::Fingerprint,
    /// The hosted files the row names.
    pub files: Vec<String>,
    /// docs/spec/fields/log.yaml, Feed: each field the page hands a capability of.
    pub caps: Vec<(String, String, i64)>,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: bool,
    /// The row's version entries, by field (docs/spec/fields/merge.yaml, Versioned).
    pub entries: Option<Value>,
}

impl PullChange {
    /// docs/spec/sync/pages.yaml, Lean
    fn decode(
        value: Value,
        plain_hash: String,
        fingerprint: storage::Fingerprint,
    ) -> RemoteResult<Self> {
        let mut wire = Fields::open(value, "pull change")?;
        let table = wire.string("table")?;
        let row_id = wire.string("rowId")?;
        if wire.peek("fields").is_none() {
            wire.only(&[])?;
            return Ok(Self {
                row: RowChange {
                    op: RowChangeOp::Write,
                    table,
                    id: row_id,
                    row: None,
                },
                plain_hash,
                fingerprint,
                files: Vec::new(),
                caps: Vec::new(),
                withheld: true,
                entries: None,
            });
        }
        let Value::Object(mut fields) = wire.required("fields")? else {
            return Err(wire.invalid("fields", "an object"));
        };
        fields.insert("_id".to_owned(), Value::String(row_id.clone()));
        let caps = match wire.optional("caps") {
            None => Vec::new(),
            Some(Value::Array(caps)) => each(caps, decode_grant)?,
            Some(_) => return Err(wire.invalid("caps", "an array")),
        };
        let entries = wire.optional("embedded");
        Ok(Self {
            row: RowChange {
                op: RowChangeOp::Write,
                table,
                id: row_id,
                row: Some(Value::Object(fields)),
            },
            plain_hash,
            fingerprint,
            files: strings(wire.optional("files"), "a row's files")?,
            caps,
            withheld: false,
            entries,
        })
    }
}

/// One `{field, cap, upTo}` a page or an `open` answer hands.
pub(crate) fn decode_grant(value: Value) -> RemoteResult<(String, String, i64)> {
    let mut grant = Fields::exact(value, "field capability", &["field", "cap", "upTo"])?;
    Ok((
        grant.string("field")?,
        grant.string("cap")?,
        grant.integer("upTo")?,
    ))
}

fn strings(value: Option<Value>, what: &'static str) -> RemoteResult<Vec<String>> {
    match value {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => each(items, |item| match item {
            Value::String(text) => Ok(text),
            _ => Err(RemoteError::protocol(what)),
        }),
        Some(_) => Err(RemoteError::protocol(what)),
    }
}

/// docs/spec/sync/pages.yaml, Lean: each change's plain hash and its fingerprint
/// (docs/spec/sync/pages.yaml, Fingerprint).
pub fn hashes(
    changes: &[Value],
    files: Option<&Value>,
) -> RemoteResult<Vec<(String, storage::Fingerprint)>> {
    let mut held = BTreeMap::new();
    if let Some(Value::Array(files)) = files {
        for file in files {
            let Some(Value::String(id)) = file.get("storageId") else {
                return Err(RemoteError::protocol("a page file names no storage id"));
            };
            held.insert(
                id.as_str(),
                file.get("file")
                    .and_then(|file| file.get("sha256"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
    }
    changes
        .iter()
        .map(|change| {
            if change.get("fields").is_none() {
                let (Some(Value::String(table)), Some(Value::String(row_id))) =
                    (change.get("table"), change.get("rowId"))
                else {
                    return Err(RemoteError::protocol("a page change names no row"));
                };
                return Ok((String::new(), storage::Fingerprint::withheld(table, row_id)));
            }
            let Some(Value::Object(fields)) = change.get("fields") else {
                return Err(RemoteError::protocol("a page change holds no fields"));
            };
            let mut body: ::value::Object = fields
                .iter()
                .filter(|(name, _)| *name != "_creationTime")
                .map(|(name, value)| (name, value.clone()))
                .collect();
            if let Some(embedded) = change.get("embedded") {
                body.insert("embedded", embedded.clone());
            }
            let mut plain = Hasher::new(Domain::PLAIN);
            plain.value(&Value::Object(body));
            let plain = Hex::encode(&plain.finish());
            let (Some(table), Some(row_id)) = (change.get("table"), change.get("rowId")) else {
                return Err(RemoteError::protocol("a page change names no row"));
            };
            let named = match change.get("files") {
                Some(Value::Array(named)) => named
                    .iter()
                    .map(|id| match id {
                        Value::String(text) => Ok(Value::Array(vec![
                            id.clone(),
                            held.get(text.as_str()).cloned().unwrap_or(Value::Null),
                        ])),
                        _ => Err(RemoteError::protocol("a row's files must be strings")),
                    })
                    .collect::<RemoteResult<Vec<_>>>()?,
                _ => Vec::new(),
            };
            let (Value::String(table), Value::String(row_id)) = (table, row_id) else {
                return Err(RemoteError::protocol("a page change names no row"));
            };
            let fingerprint = storage::Fingerprint::new(
                table,
                row_id,
                ::value::Object::from([
                    ("files", Value::Array(named)),
                    ("merge", Value::Array(Vec::new())),
                    ("plainHash", Value::String(plain.clone())),
                ]),
            );
            Ok((plain, fingerprint))
        })
        .collect()
}

/// docs/spec/fields/lineage.yaml, Pair
fn paired(table: &str, hosted: &str, lineage: &str) -> bool {
    value::Minted::decode(lineage).is_some_and(|minted| minted.table == table)
        && value::Hosted::decode(hosted).is_some()
}

/// The lineage pairs a feed answer names (docs/spec/storage/ids.md, Named): each a hosted id and
/// the id another replica minted for its row.
pub(crate) fn named(values: Vec<Value>) -> RemoteResult<Vec<storage::RemoteIdMapping>> {
    each(values, |pair| {
        let mut pair = Fields::exact(pair, "named row", &["table", "id", "lineage"])?;
        let named = storage::RemoteIdMapping {
            table: pair.string("table")?,
            server_document_id: pair.string("id")?,
            local_document_id: pair.string("lineage")?,
        };
        if !paired(
            &named.table,
            &named.server_document_id,
            &named.local_document_id,
        ) {
            return Err(RemoteError::protocol(
                "a named row pairs no minted lineage with a hosted id",
            ));
        }
        Ok(named)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullMember {
    pub table: std::sync::Arc<str>,
    pub id: std::sync::Arc<str>,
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
                table: fields.string("table")?.into(),
                id: fields.string("rowId")?.into(),
            })
        })
    }
}

/// The retained authored-result cache payload of a page: the normalized `result` skeleton
/// with each matched complete-document subtree encoded as `null` in place, plus the `resultRows`
/// addresses that splice those subtrees back at reconstruction.
#[derive(Debug, Clone, PartialEq)]
pub struct PullResult {
    pub skeleton: Value,
    pub rows: Vec<PullResultRow>,
    /// The deployment's digest of the part (`resultHash`); none for a part the device stands in
    /// for a page the deployment has not answered.
    pub hash: Option<String>,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: bool,
}

/// A page's part of its query's result as an answer carries it.
#[derive(Debug, Clone, PartialEq)]
pub enum PullPart {
    Whole(PullResult),
    /// A `rows` answer that left the part the device holds as it is.
    Stands,
}

/// One `resultRows` address: an RFC 6901 JSON Pointer into the skeleton and the hosted row it
/// names, whole or projected onto `keys` (docs/spec/sync/pages.yaml, Projected). `row_id` stays
/// the hosted id verbatim; reconstruction resolves hosted to local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResultRow {
    pub path: String,
    pub table: String,
    pub row_id: String,
    pub keys: Vec<String>,
}

impl PullResultRow {
    /// docs/spec/sync/pages.yaml, Lean
    fn paged(members: &[PullMember], keys: &[String]) -> Vec<Self> {
        members
            .iter()
            .enumerate()
            .map(|(at, member)| Self {
                path: format!("/page/{at}"),
                table: member.table.to_string(),
                row_id: member.id.to_string(),
                keys: keys.to_vec(),
            })
            .collect()
    }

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
                keys: keys(fields.present("keys"))?,
            })
        })
    }
}

/// The keys a projected row holds, none for a row spliced whole.
fn keys(value: Option<Value>) -> RemoteResult<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Value::Array(items) = value else {
        return Err(RemoteError::protocol("result row keys must be an array"));
    };
    each(items, |value| match value {
        Value::String(key) => Ok(key),
        _ => Err(RemoteError::protocol("a result row key must be a string")),
    })
}

/// Where an answer names its page's rows: an open's or a re-run's `members`, or its changes in
/// order where it names none, or a `rows` answer's fingerprints, each a change's or one of the
/// rows the device holds (docs/spec/sync/pages.yaml, Fingerprint).
pub(crate) enum Listed<'a> {
    Members(Option<Vec<PullMember>>),
    /// The answer's fingerprints, and the rows the device holds, by fingerprint.
    Prints(Vec<u8>, &'a std::sync::Arc<[storage::RemotePrint]>),
}

/// One complete authorized result from the app-defined retained pull query.
#[derive(Debug, Clone, PartialEq)]
pub struct PullPage {
    /// Every row the page holds, in its order.
    pub members: Vec<PullMember>,
    /// A `rows` answer's rows the device held that the page holds no longer, and the page's
    /// prints it named its rows against; None for an open's or a re-run's page, which names its
    /// rows whole.
    pub removed: Option<(Vec<PullMember>, std::sync::Arc<[storage::RemotePrint]>)>,
    /// A `rows` answer's fingerprints, one a member in its order.
    pub prints: Option<Vec<u8>>,
    pub changes: Vec<PullChange>,
    /// The files the rows `changes` carries name, as the deployment answered them where it ran
    /// the page.
    pub files: Vec<storage::RemoteFile>,
    pub result: Option<PullPart>,
    /// The deployment's snapshot these rows were read at: the transition or mutation response that
    /// carried them, never one the turn reached afterwards.
    pub read_at: Option<Timestamp>,
    pub seam: Option<Value>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub tails: Vec<PullTail>,
}

/// docs/spec/fields/feeds.yaml, Tail: one tail a `rows` answer carries, by its `fieldRef`.
#[derive(Debug, Clone, PartialEq)]
pub struct PullTail {
    pub field: String,
    pub tail: storage::Tail,
    pub up_to: i64,
    pub named: Vec<storage::RemoteIdMapping>,
    /// docs/spec/fields/log.yaml, Reread
    pub shown: Option<u64>,
}

impl PullTail {
    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut tail = Fields::exact(
            value,
            "page tail",
            &[
                "field", "rows", "prefix", "cursor", "more", "named", "diverged", "shown", "upTo",
            ],
        )?;
        // docs/spec/sync/drift.yaml, Diverged
        if tail.optional_boolean("diverged")?.unwrap_or(false) {
            return Err(RemoteError::Epoch);
        }
        let field = tail.string("field")?;
        let rows = each(tail.array("rows")?, |row| {
            let mut row = Fields::exact(row, "tail row", &["row", "refused"])?;
            Ok(storage::TailRow {
                row: row.bytes("row")?,
                refused: row.optional_boolean("refused")?.unwrap_or(false),
            })
        })?;
        let cursor = match tail.required("cursor")? {
            Value::Null => None,
            cursor => {
                let mut cursor = Fields::exact(cursor, "tail cursor", &["ts", "seq"])?;
                Some(storage::Cursor {
                    ts: cursor.integer("ts")?,
                    seq: cursor.integer("seq")?,
                })
            }
        };
        Ok(Self {
            field,
            tail: storage::Tail {
                rows,
                prefix: usize::try_from(tail.count("prefix")?).unwrap_or(usize::MAX),
                cursor,
                more: tail.boolean("more")?,
            },
            up_to: tail.integer("upTo")?,
            named: named(tail.array("named")?)?,
            shown: tail.optional_count("shown")?,
        })
    }
}

impl PullPage {
    /// The rows a `rows` answer's `prints` name in order, each a change it carries or one of
    /// `held` (sorted by fingerprint), and the rows of `held` it names no longer.
    fn listed(
        changes: &[PullChange],
        prints: &[u8],
        held: &[storage::RemotePrint],
    ) -> RemoteResult<(Vec<PullMember>, Vec<PullMember>)> {
        let carried = changes
            .iter()
            .map(|change| (change.fingerprint.print, change))
            .collect::<BTreeMap<_, _>>();
        let rows = changes
            .iter()
            .map(|change| (change.row.table.as_str(), change.row.id.as_str()))
            .collect::<std::collections::BTreeSet<_>>();
        let mut kept = vec![false; held.len()];
        let mut members = Vec::with_capacity(prints.len() / 8);
        for print in prints.as_chunks::<8>().0 {
            let found = carried.get(print);
            if let Some(change) = found {
                members.push(PullMember {
                    table: change.row.table.as_str().into(),
                    id: change.row.id.as_str().into(),
                });
                continue;
            }
            let at = held
                .binary_search_by(|row| row.print.cmp(print))
                .map_err(|_| unheld(*print))?;
            let row = held
                .get(at)
                .ok_or_else(|| RemoteError::protocol("a held row out of range"))?;
            if let Some(kept) = kept.get_mut(at) {
                *kept = true;
            }
            members.push(PullMember {
                table: std::sync::Arc::clone(&row.table),
                id: std::sync::Arc::clone(&row.id),
            });
        }
        let removed = held
            .iter()
            .zip(kept)
            .filter(|(row, kept)| !kept && !rows.contains(&(&*row.table, &*row.id)))
            .map(|(row, _)| PullMember {
                table: std::sync::Arc::clone(&row.table),
                id: std::sync::Arc::clone(&row.id),
            })
            .collect();
        Ok((members, removed))
    }

    /// The page the result fields `fields` hold beside the rows `listed` names. Only a `rows`
    /// answer may leave its part standing (docs/spec/sync/pages.yaml, Lean).
    pub(crate) fn against(
        &mut self,
        held: &std::sync::Arc<[storage::RemotePrint]>,
        part: Option<&str>,
    ) -> RemoteResult<()> {
        let carried = self
            .changes
            .iter()
            .map(|change| {
                (
                    (change.row.table.as_str(), change.row.id.as_str()),
                    change.fingerprint.print,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut prints = Vec::with_capacity(self.members.len() * 8);
        for member in &self.members {
            let print = carried
                .get(&(&*member.table, &*member.id))
                .ok_or_else(|| RemoteError::protocol("an open's member carries no row"))?;
            prints.extend_from_slice(print);
        }
        self.changes.retain(|change| {
            held.binary_search_by(|row| row.print.cmp(&change.fingerprint.print))
                .is_err()
        });
        let files = self
            .changes
            .iter()
            .flat_map(|change| change.files.iter().map(String::as_str))
            .collect::<std::collections::BTreeSet<_>>();
        self.files
            .retain(|file| files.contains(file.storage_id.as_str()));
        let (members, removed) = Self::listed(&self.changes, &prints, held)?;
        self.members = members;
        self.removed = Some((removed, std::sync::Arc::clone(held)));
        self.prints = Some(prints);
        if let Some(PullPart::Whole(result)) = &self.result
            && part.is_some()
            && result.hash.as_deref() == part
        {
            self.result = Some(PullPart::Stands);
        }
        Ok(())
    }

    pub(crate) fn fields(mut fields: Fields, listed: Listed<'_>) -> RemoteResult<Self> {
        let seam = fields.optional("seam");
        fields.only(&[
            "changes",
            "files",
            "result",
            "resultRows",
            "resultKeys",
            "withheld",
            "resultHash",
        ])?;
        let changes = fields.array("changes")?;
        let hashes = hashes(&changes, fields.peek("files"))?;
        let changes = changes
            .into_iter()
            .zip(hashes)
            .map(|(change, (plain, fingerprint))| PullChange::decode(change, plain, fingerprint))
            .collect::<RemoteResult<Vec<_>>>()?;
        let carried = |change: &PullChange| PullMember {
            table: change.row.table.as_str().into(),
            id: change.row.id.as_str().into(),
        };
        let stands = matches!(listed, Listed::Prints(..));
        let (members, removed, prints) = match listed {
            Listed::Members(Some(members)) => (members, None, None),
            Listed::Members(None) => (changes.iter().map(carried).collect(), None, None),
            Listed::Prints(prints, held) => {
                let (members, removed) = Self::listed(&changes, &prints, held)?;
                (
                    members,
                    Some((removed, std::sync::Arc::clone(held))),
                    Some(prints),
                )
            }
        };
        let files = each(fields.array("files")?, PullFile::decode)?;
        let result = match fields.present("result") {
            Some(skeleton) => PullPart::Whole(PullResult {
                skeleton,
                rows: match fields.present("resultRows") {
                    Some(rows) => PullResultRow::decode_all(rows)?,
                    None => PullResultRow::paged(&members, &keys(fields.present("resultKeys"))?),
                },
                hash: Some(fields.string("resultHash")?),
                withheld: fields.optional_boolean("withheld")? == Some(true),
            }),
            None if stands => PullPart::Stands,
            None => {
                return Err(RemoteError::protocol(
                    "an open's or re-run's page carries no result",
                ));
            }
        };
        Ok(Self {
            members,
            removed,
            prints,
            changes,
            files,
            result: Some(result),
            read_at: None,
            seam,
            tails: Vec::new(),
        })
    }
}

/// A file a row a page's answer carries names: its hosted id, which the wire refuses unless it is
/// one, and what the deployment holds of it, `null` once it holds no such file.
struct PullFile;

impl PullFile {
    fn decode(value: Value) -> RemoteResult<storage::RemoteFile> {
        let mut fields = Fields::exact(value, "page file", &["storageId", "file"])?;
        let storage_id = fields.string("storageId")?;
        if value::Hosted::decode(&storage_id).is_none() {
            return Err(fields.invalid("storageId", "a deployment storage id"));
        }
        let file = match fields.required("file")? {
            Value::Null => storage::RemoteFileState::Gone,
            file => {
                let mut file = Fields::exact(
                    file,
                    "hosted file",
                    &["sha256", "size", "contentType", "creationTime", "url"],
                )?;
                storage::RemoteFileState::Hosted(storage::HostedFile {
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
        let count = fields.count(name)?;
        i64::try_from(count).map_err(|_| fields.invalid(name, "a count within i64"))
    }
}

/// docs/spec/queries/watches.yaml, `StoreRefused`
#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld(print: [u8; 8]) -> RemoteError {
    RemoteError::Storage(storage::StorageError::Desync {
        table: "fingerprint".to_owned(),
        row_id: Hex::encode(&print),
        lacks: "held row",
    })
}

/// Every item of a wire array, each decoded by `decode`.
fn each<T>(
    items: Vec<Value>,
    decode: impl FnMut(Value) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
}
