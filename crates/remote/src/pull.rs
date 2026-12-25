use std::sync::Arc;

use value::{Domain, Hasher, Hex, Shared, Tag, Writer};

use crate::{
    RemoteError, RemoteResult,
    fields::{Items, Spans},
    sync::{Timestamp, Value},
};

/// docs/spec/sync/pages.yaml, Lean
#[derive(Debug, Clone, PartialEq)]
pub struct Pulled {
    pub table: Box<str>,
    pub id: Box<str>,
    pub row: Option<Shared>,
}

/// docs/spec/sync/pages.yaml, Lean, Applied
#[derive(Debug, Clone, PartialEq)]
pub struct PullChange {
    pub row: Pulled,
    pub plain: value::Digest,
    /// docs/spec/sync/pages.yaml, Fingerprint
    pub fingerprint: storage::Fingerprint,
    /// docs/spec/fields/log.yaml, Feed
    pub caps: Box<[(String, String, i64)]>,
    /// docs/spec/fields/merge.yaml, Versioned
    pub embedded: Option<Shared>,
    /// docs/spec/fields/lineage.yaml, Inline
    pub lineage: Option<Box<str>>,
    /// docs/spec/fields/lineage.yaml, Packed
    pub pairs: storage::Packed,
    /// docs/spec/sync/peers.yaml, Snapshot
    pub units: Option<Box<[u8]>>,
}

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug, Clone, PartialEq)]
pub struct PullText {
    pub table: Box<str>,
    pub row: Box<str>,
    pub name: Box<str>,
    pub read: Shared,
    /// docs/spec/sync/pages.yaml, Abreast
    pub named: Option<(Option<crate::held::Version>, bool)>,
}

impl PullText {
    /// docs/spec/sync/pages.yaml, Abreast
    fn listed<'a>(
        change: &Spans<'a>,
        answer: &Shared,
        scratch: &mut Spans<'a>,
        texts: &mut Vec<Self>,
    ) -> RemoteResult<()> {
        let Some(brought) = change.optional_array("texts")? else {
            return Ok(());
        };
        let (table, row) = (change.word("table")?, change.word("rowId")?);
        for text in brought {
            scratch.reopen(text)?;
            scratch.only(&["name", "read"])?;
            let read = answer
                .part(scratch.required("read")?)
                .ok_or_else(|| scratch.invalid("read", "a part of the answer"))?;
            texts.push(Self {
                table: table.into(),
                row: row.into(),
                name: scratch.word("name")?.into(),
                read,
                named: None,
            });
        }
        Ok(())
    }
}

impl PullChange {
    /// docs/spec/sync/pages.yaml, Lean
    fn decode<'a>(
        wire: &Spans<'a>,
        (answer, up_to): (&Shared, Option<i64>),
        (plain, fingerprint): (value::Digest, storage::Fingerprint),
        scratch: &mut Spans<'a>,
    ) -> RemoteResult<Self> {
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
            None => Box::default(),
            Some(caps) => {
                let up_to = up_to.ok_or_else(|| wire.invalid("caps", "a page naming its bound"))?;
                held(caps, fields, up_to, scratch)?
            }
        };
        let embedded = wire
            .optional("embedded")
            .map(|embedded| {
                answer
                    .part(embedded)
                    .ok_or_else(|| wire.invalid("embedded", "a part of the answer"))
            })
            .transpose()?;
        Ok(Self {
            row: Pulled {
                table: table.into(),
                id: row_id.into(),
                row: Some(row),
            },
            plain,
            fingerprint,
            caps,
            embedded,
            lineage: wire.optional_string("lineage")?.map(Into::into),
            pairs: paired_with(wire)?,
            units: wire
                .present("units")
                .map(|_| wire.bytes("units").map(Into::into))
                .transpose()?,
        })
    }
}

/// docs/spec/fields/lineage.yaml, Packed
pub(crate) fn paired_with(row: &Spans<'_>) -> RemoteResult<storage::Packed> {
    if row.present("refs").is_none() {
        return Ok(storage::Packed::default());
    }
    storage::Packed::decode(&row.bytes("refs")?)
        .map_err(|_| row.invalid("refs", "a row's packed pairs"))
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
fn held<'a>(
    caps: Items<'a>,
    fields: &'a [u8],
    up_to: i64,
    scratch: &mut Spans<'a>,
) -> RemoteResult<Box<[(String, String, i64)]>> {
    let named = caps
        .map(|cap| {
            scratch.reopen(cap)?;
            scratch.only(&["field", "tag"])?;
            Ok((scratch.word("field")?, scratch.word("tag")?))
        })
        .collect::<RemoteResult<Vec<_>>>()?;
    let paths: Vec<&str> = named.iter().map(|(field, _)| *field).collect();
    let handed = Value::located(fields, &paths, ::value::Path::Dotted)
        .ok_or_else(|| scratch.invalid("field", "a field the page handed"))?;
    Ok(named
        .into_iter()
        .zip(handed)
        .map(|((field, tag), handed)| {
            let mut digest = Hasher::new(Domain::PLAIN);
            digest.fixed(handed);
            let digest = digest.finish();
            let disclosed = digest.get(..16).unwrap_or_default();
            let mut spelled = String::with_capacity(tag.len() + 2 * disclosed.len());
            spelled.push_str(tag);
            for byte in disclosed {
                Hex::push(&mut spelled, *byte);
            }
            (field.to_owned(), spelled, up_to)
        })
        .collect())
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

/// docs/spec/sync/link.yaml, Decoded
fn text(item: &[u8], what: &'static str) -> RemoteResult<String> {
    match Value::decode(item) {
        Ok(Value::String(text)) => Ok(text),
        _ => Err(RemoteError::protocol(what)),
    }
}

/// docs/spec/sync/pages.yaml, Lean
pub fn hashed(changes: &[u8]) -> RemoteResult<Vec<(String, storage::Fingerprint)>> {
    let (mut item, mut body) = (
        Spans::unread("pull change"),
        Spans::unread("a page change's fields"),
    );
    Items::decode(changes)
        .ok_or_else(|| RemoteError::protocol("a page's changes must be an array"))?
        .map(|bytes| {
            item.reopen(bytes)?;
            let (plain, print) = hash(&item, &mut body)?;
            Ok((Hex::encode(&plain), print))
        })
        .collect()
}

/// docs/spec/sync/pages.yaml, Lean, Fingerprint
fn hash<'a>(
    change: &Spans<'a>,
    body: &mut Spans<'a>,
) -> RemoteResult<(value::Digest, storage::Fingerprint)> {
    let (Some(table), Some(row_id)) = (
        change.present("table").filter(|table| spells_text(table)),
        change.present("rowId").filter(|row_id| spells_text(row_id)),
    ) else {
        return Err(RemoteError::protocol("a page change names no row"));
    };
    body.reopen(change.required("fields")?)
        .map_err(|_| RemoteError::protocol("a page change holds no fields"))?;
    let plain = plain(body, change.present("embedded"));
    let fingerprint = storage::Fingerprint::new(
        table,
        row_id,
        &Hex::spelled(&plain),
        change.present("units"),
        (change.present("lineage"), change.present("refs")),
    );
    Ok((plain, fingerprint))
}

/// docs/spec/sync/link.yaml, Decoded
fn spells_text(value: &[u8]) -> bool {
    matches!(value.first(), Some(&(Tag::STRING | Tag::ID)))
}

/// docs/spec/sync/pages.yaml, Fingerprint
fn plain(body: &Spans<'_>, embedded: Option<&[u8]>) -> value::Digest {
    let kept = |(name, _): &(&str, &[u8])| {
        *name != "_creationTime" && (embedded.is_none() || *name != "embedded")
    };
    let count = body.entries().filter(kept).count() + usize::from(embedded.is_some());
    let mut hash = Hasher::new(Domain::PLAIN);
    let mut head = [0; 11];
    let mut out = Writer::filling(&mut head);
    out.byte(Tag::OBJECT);
    out.count(count);
    let width = out.filled().unwrap_or_default();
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
    hash.finish()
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
        item.only(&["table", "rowId", "print", "texts"])?;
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
                            &*change.row.table,
                            &*change.row.id,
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
    pub items: usize,
    /// docs/spec/sync/pages.yaml, Lean
    pub hash: Option<String>,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: Option<storage::Unreturned>,
}

impl PullResult {
    /// docs/spec/sync/pages.yaml, Lean, Unchanged
    fn digest(fields: &Spans<'_>, rows: &[PullResultRow]) -> String {
        let mut hash = Hasher::new(Domain::SKELETON);
        for name in ["result", "withheld", "files"] {
            hash.bytes(fields.present(name).unwrap_or_default());
        }
        for row in rows {
            hash.bytes(row.path.as_bytes())
                .bytes(row.table.as_bytes())
                .bytes(row.row_id.as_bytes())
                .fixed(
                    &u32::try_from(row.keys.len())
                        .unwrap_or(u32::MAX)
                        .to_be_bytes(),
                );
            for key in &row.keys {
                hash.bytes(key.as_bytes());
            }
        }
        Hex::encode(&hash.finish())
    }
}

/// docs/spec/sync/pages.yaml, Projected
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResultRow {
    pub path: String,
    pub table: Box<str>,
    pub row_id: Box<str>,
    pub keys: Box<[String]>,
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
                table: (*member.table).into(),
                row_id: (*member.id).into(),
                keys: keys.into(),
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
                table: fields.string("table")?.into(),
                row_id: fields.string("rowId")?.into(),
                keys: keys(fields.present("keys"))?.into(),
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
    /// docs/spec/sync/pages.yaml, Abreast
    pub texts: Vec<PullText>,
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
    /// docs/spec/sync/driver.yaml, Heard; docs/spec/sync/remote.yaml, Restored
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
                table: change.row.table.to_string(),
                server_document_id: change.row.id.to_string(),
            })
            .collect()
    }

    /// docs/spec/sync/pages.yaml, Lean
    pub(crate) fn fields(
        fields: &Spans<'_>,
        answer: &Shared,
        seam: Option<Value>,
    ) -> RemoteResult<Self> {
        let up_to = fields
            .present("upTo")
            .map(|_| fields.integer("upTo"))
            .transpose()?;
        let items = fields.array("changes")?;
        // docs/spec/sync/pages.yaml, Known
        let mut placed = Vec::with_capacity(items.len());
        let (mut alone, mut changes) = (Vec::new(), Vec::with_capacity(items.len()));
        let mut texts = Vec::new();
        let (mut item, mut body) = (
            Spans::unread("pull change"),
            Spans::unread("a page change's fields"),
        );
        for bytes in items {
            item.reopen(bytes)?;
            let lone = item.present("print").is_some();
            placed.push(lone);
            PullText::listed(&item, answer, &mut body, &mut texts)?;
            if lone {
                alone.push(PullMember::alone(&item)?);
            } else {
                let hashed = hash(&item, &mut body)?;
                changes.push(PullChange::decode(
                    &item,
                    (answer, up_to),
                    hashed,
                    &mut body,
                )?);
            }
        }
        let files = each(fields.array("files")?, PullFile::decode)?;
        let members = PullMember::listed(&placed, &alone, &changes)?;
        let skeleton = storage::json::value(fields.word("result")?)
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
        let items = rows
            .iter()
            .zip(&members)
            .take_while(|(row, member)| *row.table == *member.table && *row.row_id == *member.id)
            .count();
        let result = PullResult {
            hash: Some(PullResult::digest(fields, &rows)),
            skeleton,
            rows,
            items,
            withheld: fields
                .optional_string("withheld")?
                .map(|withheld| {
                    storage::Unreturned::decode(&withheld)
                        .ok_or_else(|| fields.invalid("withheld", "a mark of withheld rows"))
                })
                .transpose()?,
        };
        Ok(Self {
            members,
            changes,
            texts,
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
                    &["sha256", "size", "contentType", "creationTime", "served"],
                )?;
                storage::RemoteFileState::Hosted(storage::HostedFile {
                    sha256: file.string("sha256")?,
                    size: Self::count(&file, "size")?,
                    content_type: file.present_string("contentType")?,
                    created_time: file
                        .present("creationTime")
                        .map(|_| Self::count(&file, "creationTime"))
                        .transpose()?,
                    served: file.present("served").map(Self::served).transpose()?,
                })
            }
        };
        Ok(storage::RemoteFile { storage_id, file })
    }

    /// docs/spec/fields/sealed.yaml, Stated
    fn served(value: &[u8]) -> RemoteResult<storage::ServedFile> {
        let served = Spans::exact(value, "served file", &["url", "seal"])?;
        let seal = match served.required("seal")? {
            [Tag::OBJECT, ..] => {
                let audience =
                    Spans::exact(served.required("seal")?, "audience", &["table", "row"])?;
                storage::FileSeal::Under {
                    table: audience.string("table")?,
                    row: audience.string("row")?,
                }
            }
            _ => match served.string("seal")?.as_str() {
                "plain" => storage::FileSeal::Plain,
                "sealed" => storage::FileSeal::Sealed,
                _ => return Err(served.invalid("seal", "plain, sealed or an audience")),
            },
        };
        Ok(storage::ServedFile {
            url: served.string("url")?,
            seal,
        })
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

/// docs/spec/sync/link.yaml, Decoded
#[cfg(feature = "counters")]
pub struct Located(u32);

#[cfg(feature = "counters")]
impl Located {
    #[must_use]
    pub const fn new(width: u32) -> Self {
        Self(width)
    }

    fn walked(&self, run: impl FnOnce() -> Option<()>) -> Option<u64> {
        let before = ::value::WALKED.load(std::sync::atomic::Ordering::Relaxed);
        run()?;
        let walked = ::value::WALKED.load(std::sync::atomic::Ordering::Relaxed) - before;
        Some(walked / u64::from(self.0.max(1)))
    }

    /// docs/spec/fields/disclosure.yaml, Capability
    #[must_use]
    pub fn caps(&self) -> Option<u64> {
        let mut fields = ::value::Object::new();
        let mut caps = Vec::new();
        for at in 0..self.0 {
            fields.insert(format!("f{at}"), Value::Float64(f64::from(at)));
            let mut cap = ::value::Object::new();
            cap.insert("field", Value::String(format!("f{at}")));
            cap.insert("tag", Value::String("t".to_owned()));
            caps.push(Value::Object(cap));
        }
        let (fields, caps) = (Value::Object(fields).encode(), Value::Array(caps).encode());
        let mut scratch = Spans::unread("page capability");
        self.walked(|| {
            held(Items::decode(&caps)?, &fields, 0, &mut scratch)
                .ok()
                .map(drop)
        })
    }
}
