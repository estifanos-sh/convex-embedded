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
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: bool,
    /// docs/spec/fields/merge.yaml, Versioned
    pub entries: Option<Value>,
    /// docs/spec/fields/lineage.yaml, Inline
    pub lineage: Option<String>,
}

/// docs/spec/sync/pages.yaml, Unreturned
enum Change<'a> {
    Row(Spans<'a>),
    Withheld { table: String, id: String },
}

impl<'a> Change<'a> {
    fn decode(item: &'a [u8]) -> RemoteResult<Self> {
        if item.first() != Some(&Tag::STRING) {
            return Ok(Self::Row(Spans::open(item, "pull change")?));
        }
        let mut table = text(item, "a withheld row must be a string")?;
        let Some(at) = table.find('|') else {
            return Err(RemoteError::protocol("a withheld row names no table"));
        };
        let id = table.split_off(at + 1);
        table.truncate(at);
        Ok(Self::Withheld { table, id })
    }
}

impl PullChange {
    /// docs/spec/sync/pages.yaml, Lean
    fn decode(
        change: Change<'_>,
        answer: &Shared,
        (plain, fingerprint): (Option<value::Digest>, storage::Fingerprint),
    ) -> RemoteResult<Self> {
        let plain_hash = plain.map_or_else(String::new, |plain| Hex::encode(&plain));
        let wire = match change {
            Change::Withheld { table, id } => {
                return Ok(Self {
                    row: Pulled {
                        table,
                        id,
                        row: None,
                    },
                    plain_hash,
                    fingerprint,
                    files: Vec::new(),
                    caps: Vec::new(),
                    withheld: true,
                    entries: None,
                    lineage: None,
                });
            }
            Change::Row(wire) => wire,
        };
        let table = wire.string("table")?;
        let row_id = wire.string("rowId")?;
        let fields = wire.required("fields")?;
        if fields.first() != Some(&Tag::OBJECT) {
            return Err(wire.invalid("fields", "an object"));
        }
        let row = answer
            .part(fields)
            .ok_or_else(|| wire.invalid("fields", "a part of the answer"))?;
        let row = match wire.value("refs")? {
            None => row,
            Some(Value::Object(refs)) => referenced(&row, refs)
                .ok_or_else(|| wire.invalid("refs", "lineages by a reference's path"))?,
            Some(_) => return Err(wire.invalid("refs", "an object")),
        };
        let caps = match wire.optional_array("caps")? {
            None => Vec::new(),
            Some(caps) => caps.map(decode_grant).collect::<RemoteResult<_>>()?,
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
            withheld: false,
            entries,
            lineage: wire.optional_string("lineage")?,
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

/// docs/spec/fields/log.yaml, Feed
pub(crate) fn decode_grant(value: &[u8]) -> RemoteResult<(String, String, i64)> {
    let grant = Spans::exact(value, "field capability", &["field", "cap", "upTo"])?;
    Ok((
        grant.string("field")?,
        grant.string("cap")?,
        grant.integer("upTo")?,
    ))
}

fn strings(items: Option<Items<'_>>, what: &'static str) -> RemoteResult<Vec<String>> {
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
        .map(Change::decode)
        .collect::<RemoteResult<Vec<_>>>()?;
    let files: Vec<&[u8]> = Items::decode(files).into_iter().flatten().collect();
    Ok(hashes(&changes, &files)?
        .into_iter()
        .map(|(plain, fingerprint)| {
            (
                plain.map_or_else(String::new, |plain| Hex::encode(&plain)),
                fingerprint,
            )
        })
        .collect())
}

/// docs/spec/sync/pages.yaml, Lean, Fingerprint
fn hashes(
    changes: &[Change<'_>],
    files: &[&[u8]],
) -> RemoteResult<Vec<(Option<value::Digest>, storage::Fingerprint)>> {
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
            let change = match change {
                Change::Withheld { table, id } => {
                    return Ok((None, storage::Fingerprint::withheld(table, id)));
                }
                Change::Row(change) => change,
            };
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
            let fingerprint =
                storage::Fingerprint::new(table, row_id, &Hex::spelled(&plain), &named);
            Ok((Some(plain), fingerprint))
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
}

impl PullMember {
    /// docs/spec/sync/pages.yaml, Lean
    pub(crate) fn decode_all(items: Vec<&[u8]>) -> RemoteResult<Vec<Self>> {
        items
            .into_iter()
            .map(|value| {
                let fields = Spans::open(value, "page member")?;
                Ok(Self {
                    table: fields.string("table")?.into(),
                    id: fields.string("rowId")?.into(),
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
    pub withheld: bool,
}

/// docs/spec/sync/pages.yaml, Projected, Lean
#[derive(Debug, Clone, PartialEq)]
pub enum PullPart {
    Whole(PullResult),
    /// docs/spec/sync/pages.yaml, Projected, Lean
    Stands,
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

/// docs/spec/sync/pages.yaml, Fingerprint
pub(crate) enum Listed<'a> {
    Members(Option<Vec<PullMember>>),
    /// docs/spec/sync/pages.yaml, Lean, Unchanged
    Prints(
        Vec<u8>,
        &'a std::sync::Arc<[storage::RemotePrint]>,
        Option<&'a str>,
    ),
}

/// docs/spec/sync/pages.yaml, Lean, Applied
#[derive(Debug, Clone, PartialEq)]
pub struct PullPage {
    /// docs/spec/sync/pages.yaml, Lean, Applied
    pub members: Vec<PullMember>,
    /// docs/spec/sync/pages.yaml, Lean
    pub removed: Option<(Vec<PullMember>, std::sync::Arc<[storage::RemotePrint]>)>,
    /// docs/spec/sync/pages.yaml, Lean
    pub prints: Option<Vec<u8>>,
    pub changes: Vec<PullChange>,
    /// docs/spec/files/hosted.yaml, Rows
    pub files: Vec<storage::RemoteFile>,
    pub result: Option<PullPart>,
    /// docs/spec/sync/pages.yaml, Lean, Applied
    pub read_at: Option<Timestamp>,
    pub seam: Option<Value>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub tails: Vec<PullTail>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub roomed: Option<Vec<u8>>,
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

impl PullTail {
    pub(crate) fn decode(value: &[u8]) -> RemoteResult<Self> {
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
        let removed = self.removed.iter().flat_map(|(removed, _)| removed);
        if unlanded {
            return self.members.iter().chain(removed).map(member).collect();
        }
        self.changes
            .iter()
            .map(|change| storage::RemoteMember {
                table: change.row.table.clone(),
                server_document_id: change.row.id.clone(),
            })
            .chain(removed.map(member))
            .collect()
    }

    /// docs/spec/sync/pages.yaml, Lean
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
        let mut tables = Names::default();
        let mut kept = vec![false; held.len()];
        let mut members = Vec::with_capacity(prints.len() / 8);
        for print in prints.as_chunks::<8>().0 {
            let found = carried.get(print);
            if let Some(change) = found {
                members.push(PullMember {
                    table: tables.name(0, &change.row.table),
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

    /// docs/spec/sync/pages.yaml, Lean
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

    /// docs/spec/sync/pages.yaml, Lean, Unchanged
    fn unheld(
        fields: &Spans<'_>,
        answer: &Shared,
        listed: &Listed<'_>,
    ) -> RemoteResult<(Vec<PullChange>, Vec<storage::RemoteFile>)> {
        let held = match listed {
            Listed::Prints(_, held, _) => Some(*held),
            Listed::Members(_) => None,
        };
        let holds = |print: &[u8; 8]| {
            held.is_some_and(|held| held.binary_search_by(|row| row.print.cmp(print)).is_ok())
        };
        let mut changes = fields.pages("changes")?;
        if let Listed::Prints(prints, ..) = listed
            && prints.len() == changes.len() * 8
        {
            let mut listed = prints.as_chunks::<8>().0.iter();
            changes.retain(|_| listed.next().is_none_or(|print| !holds(print)));
        }
        let changes = changes
            .into_iter()
            .map(Change::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        let files = fields.pages("files")?;
        let hashes = hashes(&changes, &files)?;
        let changes = changes
            .into_iter()
            .zip(hashes)
            .filter(|(_, (_, print))| !holds(&print.print))
            .map(|(change, hashed)| PullChange::decode(change, answer, hashed))
            .collect::<RemoteResult<Vec<_>>>()?;
        let mut files = files
            .into_iter()
            .map(PullFile::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        if held.is_some() {
            let named = changes
                .iter()
                .flat_map(|change| change.files.iter().map(String::as_str))
                .collect::<std::collections::BTreeSet<_>>();
            files.retain(|file| named.contains(file.storage_id.as_str()));
        }
        Ok((changes, files))
    }

    /// docs/spec/sync/pages.yaml, Lean
    pub(crate) fn fields(
        fields: &Spans<'_>,
        answer: &Shared,
        listed: Listed<'_>,
        seam: Option<Value>,
    ) -> RemoteResult<Self> {
        let (changes, files) = Self::unheld(fields, answer, &listed)?;
        let part = match &listed {
            Listed::Prints(_, _, part) => *part,
            Listed::Members(_) => None,
        };
        let mut tables = Names::default();
        let carried = |change: &PullChange| PullMember {
            table: tables.name(0, &change.row.table),
            id: change.row.id.as_str().into(),
        };
        let stands = matches!(listed, Listed::Prints(..));
        let (members, removed, prints) = match listed {
            Listed::Members(Some(members)) => (members, None, None),
            Listed::Members(None) => (changes.iter().map(carried).collect(), None, None),
            Listed::Prints(prints, held, _) => {
                let (members, removed) = Self::listed(&changes, &prints, held)?;
                (
                    members,
                    Some((removed, std::sync::Arc::clone(held))),
                    Some(prints),
                )
            }
        };
        let standing = part.is_some() && fields.optional_string("resultHash")?.as_deref() == part;
        let result = match fields.present("result") {
            Some(_) if standing => PullPart::Stands,
            Some(skeleton) => {
                let skeleton =
                    Value::decode(skeleton).map_err(|_| fields.invalid("result", "a value"))?;
                let keys = keys(fields.present("resultKeys"))?;
                let rows = match fields.present("resultRows") {
                    Some(rows) => {
                        let items =
                            usize::try_from(fields.optional_count("resultItems")?.unwrap_or(0))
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
                PullPart::Whole(PullResult {
                    skeleton,
                    rows,
                    hash: Some(fields.string("resultHash")?),
                    withheld: fields.optional_boolean("withheld")? == Some(true),
                })
            }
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
            roomed: Self::roomed(fields)?,
        })
    }
    /// docs/spec/sync/pages.yaml, Lean
    fn roomed(fields: &Spans<'_>) -> RemoteResult<Option<Vec<u8>>> {
        fields
            .present("rooms")
            .is_some()
            .then(|| fields.bytes("rooms"))
            .transpose()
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

/// docs/spec/sync/link.yaml, Decoded
fn each<'a, T>(
    items: Items<'a>,
    decode: impl FnMut(&'a [u8]) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.map(decode).collect()
}
