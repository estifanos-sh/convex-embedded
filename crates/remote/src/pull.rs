use std::{collections::BTreeMap, sync::Arc};

use value::{Domain, Hasher, Hex, Shared, Tag, Writer};

use crate::{
    RemoteError, RemoteResult,
    fields::{Items, Spans},
    sync::{Timestamp, Value},
};

/// docs/spec/sync/pages.yaml, Lean
#[derive(Debug, Clone, PartialEq)]
pub struct Pulled {
    pub table: String,
    pub id: String,
    pub row: Option<Shared>,
}

/// docs/spec/sync/pages.yaml, Lean, Applied
#[derive(Debug, Clone, PartialEq)]
pub struct PullChange {
    pub row: Pulled,
    pub plain_hash: String,
    /// docs/spec/sync/pages.yaml, Fingerprint
    pub fingerprint: storage::Fingerprint,
    /// docs/spec/files/hosted.yaml, Rows
    pub files: Vec<String>,
    /// docs/spec/fields/log.yaml, Feed
    pub caps: Vec<(String, String, i64)>,
    /// docs/spec/fields/merge.yaml, Versioned
    pub entries: Option<Value>,
    /// docs/spec/fields/lineage.yaml, Inline
    pub lineage: Option<String>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub units: Option<Vec<u8>>,
}

impl PullChange {
    /// docs/spec/sync/pages.yaml, Lean
    fn decode(
        wire: &Spans<'_>,
        (answer, up_to): (&Shared, Option<i64>),
        (plain, fingerprint): (value::Digest, storage::Fingerprint),
    ) -> RemoteResult<Self> {
        let plain_hash = Hex::encode(&plain);
        let table = wire.string("table")?;
        let row_id = wire.string("rowId")?;
        let fields = wire.required("fields")?;
        if fields.first() != Some(&Tag::OBJECT) {
            return Err(wire.invalid("fields", "an object"));
        }
        let row = answer
            .part(fields)
            .ok_or_else(|| wire.invalid("fields", "a part of the answer"))?;
        let caps = match wire.optional_array("caps")? {
            None => Vec::new(),
            Some(caps) => {
                let up_to = up_to.ok_or_else(|| wire.invalid("caps", "a page naming its bound"))?;
                caps.map(|cap| held(cap, fields, up_to))
                    .collect::<RemoteResult<_>>()?
            }
        };
        let row = match wire.value("refs")? {
            None => row,
            Some(Value::Object(refs)) => referenced(&row, refs)
                .ok_or_else(|| wire.invalid("refs", "lineages by a reference's path"))?,
            Some(_) => return Err(wire.invalid("refs", "an object")),
        };
        let entries = wire.value("embedded")?;
        Ok(Self {
            row: Pulled {
                table,
                id: row_id,
                row: Some(row),
            },
            plain_hash,
            fingerprint,
            files: strings(wire.optional_array("files")?, "a row's files")?,
            caps,
            entries,
            lineage: wire.optional_string("lineage")?,
            units: wire
                .present("units")
                .map(|_| wire.bytes("units"))
                .transpose()?,
        })
    }
}

/// docs/spec/fields/lineage.yaml, Inline
pub(crate) fn referenced(row: &Shared, refs: value::Object) -> Option<Shared> {
    let mut value = Value::decode(row.bytes()).ok()?;
    for (path, lineage) in refs {
        let Value::String(lineage) = lineage else {
            return None;
        };
        let held = value.pointer_mut(&path)?;
        if !matches!(held, Value::String(_)) {
            return None;
        }
        *held = Value::String(lineage);
    }
    Some(Shared::new(value.encode()))
}

/// docs/spec/sync/pages.yaml, Lean
#[derive(Default)]
struct Names {
    held: Vec<Arc<str>>,
}

impl Names {
    fn name(&mut self, at: usize, name: &str) -> Arc<str> {
        match self.held.get_mut(at) {
            Some(held) if **held == *name => Arc::clone(held),
            Some(held) => {
                *held = Arc::from(name);
                Arc::clone(held)
            }
            None => {
                let fresh: Arc<str> = Arc::from(name);
                self.held.push(Arc::clone(&fresh));
                fresh
            }
        }
    }
}

/// docs/spec/fields/disclosure.yaml, Capability
fn held(cap: &[u8], fields: &[u8], up_to: i64) -> RemoteResult<(String, String, i64)> {
    let cap = Spans::exact(cap, "page capability", &["field", "tag"])?;
    let field = cap.string("field")?;
    let handed = field
        .split('.')
        .try_fold(fields, |at, name| {
            Spans::open(at, "a capped field").ok()?.present(name)
        })
        .ok_or_else(|| cap.invalid("field", "a field the page handed"))?;
    let mut digest = Hasher::new(Domain::PLAIN);
    digest.fixed(handed);
    let digest = digest.finish();
    let disclosed = Hex::encode(digest.get(..16).unwrap_or_default());
    Ok((field, format!("{}{disclosed}", cap.string("tag")?), up_to))
}

/// docs/spec/fields/log.yaml, Feed
pub(crate) fn decode_grant(value: &[u8]) -> RemoteResult<(String, String, i64)> {
    let grant = Spans::exact(value, "field capability", &["field", "cap", "upTo"])?;
    Ok((
        grant.string("field")?,
        grant.string("cap")?,
        grant.integer("upTo")?,
    ))
}

pub(crate) fn strings(items: Option<Items<'_>>, what: &'static str) -> RemoteResult<Vec<String>> {
    items.map_or_else(
        || Ok(Vec::new()),
        |items| items.map(|item| text(item, what)).collect(),
    )
}

/// docs/spec/sync/link.yaml, Decoded
fn text(item: &[u8], what: &'static str) -> RemoteResult<String> {
    match Value::decode(item) {
        Ok(Value::String(text)) => Ok(text),
        _ => Err(RemoteError::protocol(what)),
    }
}

/// docs/spec/sync/pages.yaml, Fingerprint
pub fn fingerprints(changes: &[u8], files: &[u8]) -> RemoteResult<Vec<storage::Fingerprint>> {
    Ok(hashed(changes, files)?
        .into_iter()
        .map(|(_, fingerprint)| fingerprint)
        .collect())
}

/// docs/spec/sync/pages.yaml, Lean
pub fn hashed(changes: &[u8], files: &[u8]) -> RemoteResult<Vec<(String, storage::Fingerprint)>> {
    let changes = Items::decode(changes)
        .ok_or_else(|| RemoteError::protocol("a page's changes must be an array"))?
        .map(|item| Spans::open(item, "pull change"))
        .collect::<RemoteResult<Vec<_>>>()?;
    let files: Vec<&[u8]> = Items::decode(files).into_iter().flatten().collect();
    Ok(hashes(&changes, &files)?
        .into_iter()
        .map(|(plain, fingerprint)| (Hex::encode(&plain), fingerprint))
        .collect())
}

/// docs/spec/sync/pages.yaml, Lean, Fingerprint
fn hashes(
    changes: &[Spans<'_>],
    files: &[&[u8]],
) -> RemoteResult<Vec<(value::Digest, storage::Fingerprint)>> {
    let mut held = BTreeMap::new();
    for &file in files {
        let file = Spans::open(file, "page file")?;
        let Ok(id) = file.string("storageId") else {
            return Err(RemoteError::protocol("a page file names no storage id"));
        };
        let sha256 = file
            .optional("file")
            .and_then(|file| Spans::open(file, "hosted file").ok())
            .and_then(|file| file.optional("sha256"))
            .unwrap_or(&[Tag::NULL]);
        held.insert(id, sha256);
    }
    let mut named = Vec::new();
    changes
        .iter()
        .map(|change| {
            let (Some(table), Some(row_id)) = (
                change.present("table").filter(|table| spells_text(table)),
                change.present("rowId").filter(|row_id| spells_text(row_id)),
            ) else {
                return Err(RemoteError::protocol("a page change names no row"));
            };
            let fields = change.required("fields")?;
            let plain = plain(fields, change.present("embedded"))?;
            named.clear();
            for id in change
                .present("files")
                .and_then(Items::decode)
                .into_iter()
                .flatten()
            {
                let text = text(id, "a row's files must be strings")?;
                named.push((id, held.get(&text).copied().unwrap_or(&[Tag::NULL])));
            }
            let fingerprint = storage::Fingerprint::new(
                table,
                row_id,
                &Hex::spelled(&plain),
                &named,
                change.present("units"),
            );
            Ok((plain, fingerprint))
        })
        .collect()
}

/// docs/spec/sync/link.yaml, Decoded
fn spells_text(value: &[u8]) -> bool {
    matches!(value.first(), Some(&(Tag::STRING | Tag::ID)))
}

/// docs/spec/sync/pages.yaml, Fingerprint
fn plain(fields: &[u8], embedded: Option<&[u8]>) -> RemoteResult<value::Digest> {
    let body = Spans::open(fields, "a page change's fields")
        .map_err(|_| RemoteError::protocol("a page change holds no fields"))?;
    let kept = |(name, _): &(&str, &[u8])| {
        *name != "_creationTime" && (embedded.is_none() || *name != "embedded")
    };
    let count = body.entries().filter(kept).count() + usize::from(embedded.is_some());
    let mut hash = Hasher::new(Domain::PLAIN);
    let mut head = [0; 11];
    let mut out = Writer::filling(&mut head);
    out.byte(Tag::OBJECT);
    out.count(count);
    let width = out
        .filled()
        .map_err(|_| RemoteError::protocol("a page change's fields"))?;
    hash.fixed(head.get(..width).unwrap_or_default());
    let mut embedded = embedded;
    for (name, value) in body.entries().filter(kept) {
        if let Some(entries) = embedded.take_if(|_| "embedded" < name) {
            field(&mut hash, "embedded", entries);
        }
        field(&mut hash, name, value);
    }
    if let Some(entries) = embedded {
        field(&mut hash, "embedded", entries);
    }
    Ok(hash.finish())
}

fn field(hash: &mut Hasher, name: &str, value: &[u8]) {
    let mut length = [0; 10];
    let mut out = Writer::filling(&mut length);
    out.count(name.len());
    let width = out.filled().unwrap_or_default();
    hash.fixed(length.get(..width).unwrap_or_default())
        .fixed(name.as_bytes())
        .fixed(value);
}

/// docs/spec/fields/lineage.yaml, Pair
fn paired(table: &str, hosted: &str, lineage: &str) -> bool {
    value::Minted::decode(lineage).is_some_and(|minted| minted.table == table)
        && value::Hosted::decode(hosted).is_some()
}

/// docs/spec/storage/ids.md, Named
fn named(values: Items<'_>) -> RemoteResult<Vec<storage::RemoteIdMap>> {
    each(values, |pair| {
        let pair = Spans::exact(pair, "named row", &["table", "id", "lineage"])?;
        let named = storage::RemoteIdMap {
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
    /// docs/spec/sync/pages.yaml, Fingerprint, Known
    pub print: [u8; 8],
    pub sent: Sent,
}

/// docs/spec/sync/pages.yaml, Known
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Whole,
    Alone,
}

impl PullMember {
    /// docs/spec/sync/pages.yaml, Known
    fn alone(item: &Spans<'_>) -> RemoteResult<(String, String, [u8; 8])> {
        item.only(&["table", "rowId", "print"])?;
        let print = <[u8; 8]>::try_from(item.bytes("print")?)
            .map_err(|_| item.invalid("print", "a fingerprint's 8 bytes"))?;
        Ok((item.string("table")?, item.string("rowId")?, print))
    }

    /// docs/spec/sync/pages.yaml, Known
    fn listed(
        placed: &[bool],
        alone: &[(String, String, [u8; 8])],
        changes: &[PullChange],
    ) -> RemoteResult<Vec<Self>> {
        let mut tables = Names::default();
        let (mut whole, mut alone) = (changes.iter(), alone.iter());
        placed
            .iter()
            .map(|&lone| {
                let (table, id, print, sent) = if lone {
                    alone.next().map(|(table, id, print)| {
                        (table.as_str(), id.as_str(), *print, Sent::Alone)
                    })
                } else {
                    whole.next().map(|change| {
                        (
                            change.row.table.as_str(),
                            change.row.id.as_str(),
                            change.fingerprint.print,
                            Sent::Whole,
                        )
                    })
                }
                .ok_or_else(|| RemoteError::protocol("a page's members outrun its changes"))?;
                Ok(Self {
                    table: tables.name(0, table),
                    id: id.into(),
                    print,
                    sent,
                })
            })
            .collect()
    }
}

/// docs/spec/sync/pages.yaml, Projected, Lean
#[derive(Debug, Clone, PartialEq)]
pub struct PullResult {
    pub skeleton: Value,
    pub rows: Vec<PullResultRow>,
    /// docs/spec/sync/pages.yaml, Lean
    pub hash: Option<String>,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: Option<storage::Unreturned>,
}

/// docs/spec/sync/pages.yaml, Projected
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResultRow {
    pub path: String,
    pub table: String,
    pub row_id: String,
    pub keys: Vec<String>,
}

impl PullResultRow {
    /// docs/spec/sync/pages.yaml, Lean
    fn paged(skeleton: &Value, members: &[PullMember], keys: &[String]) -> Vec<Self> {
        let items = if matches!(skeleton, Value::Array(_)) {
            ""
        } else {
            "/page"
        };
        members
            .iter()
            .enumerate()
            .map(|(at, member)| Self {
                path: format!("{items}/{at}"),
                table: member.table.to_string(),
                row_id: member.id.to_string(),
                keys: keys.to_vec(),
            })
            .collect()
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn decode_all(value: &[u8]) -> RemoteResult<Vec<Self>> {
        let Some(items) = Items::decode(value) else {
            return Err(RemoteError::protocol("result rows must be an array"));
        };
        each(items, |value| {
            let fields = Spans::open(value, "result row")?;
            Ok(Self {
                path: fields.string("path")?,
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
                keys: keys(fields.present("keys"))?,
            })
        })
    }
}

/// docs/spec/sync/link.yaml, Decoded
fn keys(value: Option<&[u8]>) -> RemoteResult<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(items) = Items::decode(value) else {
        return Err(RemoteError::protocol("result row keys must be an array"));
    };
    each(items, |value| {
        text(value, "a result row key must be a string")
    })
}

/// docs/spec/sync/pages.yaml, Lean, Applied
#[derive(Debug, Clone, PartialEq)]
pub struct PullPage {
    /// docs/spec/sync/pages.yaml, Lean, Applied
    pub members: Vec<PullMember>,
    pub changes: Vec<PullChange>,
    /// docs/spec/files/hosted.yaml, Rows
    pub files: Vec<storage::RemoteFile>,
    pub result: Option<PullResult>,
    /// docs/spec/sync/pages.yaml, Lean, Applied
    pub read_at: Option<Timestamp>,
    /// docs/spec/fields/feeds.yaml, Durable
    pub up_to: Option<i64>,
    pub seam: Option<Value>,
}

/// docs/spec/fields/feeds.yaml, Tail
#[derive(Debug, Clone, PartialEq)]
pub struct PullTail {
    pub field: String,
    pub tail: storage::Tail,
    pub up_to: i64,
    pub named: Vec<storage::RemoteIdMap>,
    /// docs/spec/fields/log.yaml, Reread
    pub shown: Option<u64>,
}

/// docs/spec/fields/feeds.yaml, `CapabilityRefused`
pub(crate) type Refusals = Vec<(String, &'static str)>;

impl PullTail {
    /// docs/spec/fields/feeds.yaml, Tail, `CapabilityRefused`
    pub(crate) fn answered(value: &[u8]) -> RemoteResult<(Vec<Self>, Refusals)> {
        let answer = Spans::exact(value, "tail answer", &["tails"])?;
        let (mut tails, mut refused) = (Vec::new(), Vec::new());
        for entry in answer.array("tails")? {
            if Spans::open(entry, "page tail")?
                .optional("refusal")
                .is_none()
            {
                tails.push(Self::decode(entry)?);
                continue;
            }
            let entry = Spans::exact(entry, "refused tail", &["field", "refusal"])?;
            let refusal = entry.word("refusal")?;
            let refusal = crate::push::CAPABILITY_REFUSALS
                .into_iter()
                .find(|known| *known == refusal)
                .ok_or_else(|| {
                    RemoteError::protocol("a tail's refusal names no capability refusal")
                })?;
            refused.push((entry.string("field")?, refusal));
        }
        Ok((tails, refused))
    }

    fn decode(value: &[u8]) -> RemoteResult<Self> {
        let tail = Spans::exact(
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
            let row = Spans::exact(row, "tail row", &["row", "refused"])?;
            Ok(storage::TailRow {
                row: row.bytes("row")?,
                refused: row.optional_boolean("refused")?.unwrap_or(false),
            })
        })?;
        let cursor = match tail.required("cursor")? {
            [Tag::NULL] => None,
            cursor => {
                let cursor = Spans::exact(cursor, "tail cursor", &["ts", "seq"])?;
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
    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Restored
    pub(crate) fn carried(&self, unlanded: bool) -> Vec<storage::RemoteMember> {
        let member = |member: &PullMember| storage::RemoteMember {
            table: member.table.to_string(),
            server_document_id: member.id.to_string(),
        };
        if unlanded {
            return self.members.iter().map(member).collect();
        }
        self.changes
            .iter()
            .map(|change| storage::RemoteMember {
                table: change.row.table.clone(),
                server_document_id: change.row.id.clone(),
            })
            .collect()
    }

    /// docs/spec/sync/pages.yaml, Lean
    pub(crate) fn fields(
        fields: &Spans<'_>,
        answer: &Shared,
        seam: Option<Value>,
    ) -> RemoteResult<Self> {
        let items = fields
            .array("changes")?
            .map(|item| Spans::open(item, "pull change"))
            .collect::<RemoteResult<Vec<_>>>()?;
        // docs/spec/sync/pages.yaml, Known
        let placed = items
            .iter()
            .map(|item| item.present("print").is_some())
            .collect::<Vec<_>>();
        let (alone, changes): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| item.present("print").is_some());
        let alone = alone
            .iter()
            .map(PullMember::alone)
            .collect::<RemoteResult<Vec<_>>>()?;
        let files = fields.array("files")?.collect::<Vec<_>>();
        let up_to = fields
            .present("upTo")
            .map(|_| fields.integer("upTo"))
            .transpose()?;
        let hashes = hashes(&changes, &files)?;
        let changes = changes
            .into_iter()
            .zip(hashes)
            .map(|(change, hashed)| PullChange::decode(&change, (answer, up_to), hashed))
            .collect::<RemoteResult<Vec<_>>>()?;
        let files = files
            .into_iter()
            .map(PullFile::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        let members = PullMember::listed(&placed, &alone, &changes)?;
        let skeleton = storage::json::value(&fields.string("result")?)
            .map_err(|_| fields.invalid("result", "a value's Convex JSON text"))?;
        let keys = keys(fields.present("resultKeys"))?;
        let rows = match fields.present("resultRows") {
            Some(rows) => {
                let items = usize::try_from(fields.optional_count("resultItems")?.unwrap_or(0))
                    .map_err(|_| fields.invalid("resultItems", "a count"))?;
                let Some(items) = members.get(..items) else {
                    return Err(RemoteError::protocol(
                        "a result names more items than its page's members",
                    ));
                };
                let mut paged = PullResultRow::paged(&skeleton, items, &keys);
                paged.extend(PullResultRow::decode_all(rows)?);
                paged
            }
            None => PullResultRow::paged(&skeleton, &members, &keys),
        };
        let result = PullResult {
            skeleton,
            rows,
            hash: Some(fields.string("resultHash")?),
            withheld: match (
                fields.optional_boolean("withheld")?,
                fields.optional_string("asked")?,
            ) {
                (Some(true), None) => Some(storage::Unreturned::Withheld),
                (None, Some(digest)) => Some(storage::Unreturned::Asked(
                    Hex::array(&digest).ok_or_else(|| fields.invalid("asked", "a digest"))?,
                )),
                (None, None) => None,
                _ => return Err(fields.invalid("withheld", "one verdict on the unreturned rows")),
            },
        };
        Ok(Self {
            members,
            changes,
            files,
            result: Some(result),
            read_at: None,
            up_to,
            seam,
        })
    }
}

/// docs/spec/files/hosted.yaml, Rows
struct PullFile;

impl PullFile {
    fn decode(value: &[u8]) -> RemoteResult<storage::RemoteFile> {
        let fields = Spans::exact(value, "page file", &["storageId", "file"])?;
        let storage_id = fields.string("storageId")?;
        if value::Hosted::decode(&storage_id).is_none() {
            return Err(fields.invalid("storageId", "a deployment storage id"));
        }
        let file = match fields.required("file")? {
            [Tag::NULL] => storage::RemoteFileState::Gone,
            file => {
                let file = Spans::exact(
                    file,
                    "hosted file",
                    &[
                        "sha256",
                        "size",
                        "contentType",
                        "creationTime",
                        "url",
                        "sealed",
                    ],
                )?;
                storage::RemoteFileState::Hosted(storage::HostedFile {
                    sha256: file.string("sha256")?,
                    size: Self::count(&file, "size")?,
                    content_type: file.present_string("contentType")?,
                    created_time: Self::count(&file, "creationTime")?,
                    url: file.string("url")?,
                    sealed: file.boolean("sealed")?,
                })
            }
        };
        Ok(storage::RemoteFile { storage_id, file })
    }

    fn count(fields: &Spans<'_>, name: &str) -> RemoteResult<i64> {
        let count = fields.count(name)?;
        i64::try_from(count).map_err(|_| fields.invalid(name, "a count within i64"))
    }
}

/// docs/spec/sync/link.yaml, Decoded
fn each<'a, T>(
    items: Items<'a>,
    decode: impl FnMut(&'a [u8]) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.map(decode).collect()
}
