use std::{collections::BTreeMap, sync::Arc};

use value::{Domain, Hasher, Hex, Shared, Tag, Writer};

use crate::{
    RemoteError, RemoteResult,
    fields::{Items, Spans},
    sync::{Timestamp, Value},
};

/// The row a pulled change carries: its table, its hosted id, and its fields as the answer
/// encodes them, a part of the answer's own buffer (docs/spec/sync/pages.yaml, Lean); `None`
/// for a withheld row.
#[derive(Debug, Clone, PartialEq)]
pub struct Pulled {
    pub table: String,
    pub id: String,
    pub row: Option<Shared>,
}

/// One authoritative app-row change returned by the retained pull query.
#[derive(Debug, Clone, PartialEq)]
pub struct PullChange {
    pub row: Pulled,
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

/// One item of a page's `changes`: a row the answer carries, or a withheld row as its `table|id`
/// text, which a table name never holds a `|` of (docs/spec/sync/pages.yaml, Unreturned).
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
    /// docs/spec/sync/pages.yaml, Lean: the row is the part of `answer` its fields' bytes are,
    /// as the store takes it, nothing built or copied.
    fn decode(
        change: Change<'_>,
        answer: &Shared,
        (plain_hash, fingerprint): (String, storage::Fingerprint),
    ) -> RemoteResult<Self> {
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
        })
    }
}

/// The field names of the rows a page carries, as the last row named each place, so a page of
/// rows of one shape holds each name once.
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

/// One `{field, cap, upTo}` a page or an `open` answer hands.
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

/// The string `item` encodes.
fn text(item: &[u8], what: &'static str) -> RemoteResult<String> {
    match Value::decode(item) {
        Ok(Value::String(text)) => Ok(text),
        _ => Err(RemoteError::protocol(what)),
    }
}

/// The fingerprint of each change the array `changes` encodes, beside the files the array
/// `files` encodes (docs/spec/sync/pages.yaml, Fingerprint).
pub fn fingerprints(changes: &[u8], files: &[u8]) -> RemoteResult<Vec<storage::Fingerprint>> {
    Ok(hashed(changes, files)?
        .into_iter()
        .map(|(_, fingerprint)| fingerprint)
        .collect())
}

/// [`fingerprints`], each beside its change's plain hash.
pub fn hashed(changes: &[u8], files: &[u8]) -> RemoteResult<Vec<(String, storage::Fingerprint)>> {
    let changes = Items::decode(changes)
        .ok_or_else(|| RemoteError::protocol("a page's changes must be an array"))?
        .map(Change::decode)
        .collect::<RemoteResult<Vec<_>>>()?;
    let files: Vec<&[u8]> = Items::decode(files).into_iter().flatten().collect();
    hashes(&changes, &files)
}

/// docs/spec/sync/pages.yaml, Lean: each change's plain hash and its fingerprint
/// (docs/spec/sync/pages.yaml, Fingerprint), hashed off the bytes the answer holds.
fn hashes(
    changes: &[Change<'_>],
    files: &[&[u8]],
) -> RemoteResult<Vec<(String, storage::Fingerprint)>> {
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
                    return Ok((String::new(), storage::Fingerprint::withheld(table, id)));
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
            let fingerprint = storage::Fingerprint::new(table, row_id, &plain, &named);
            Ok((plain, fingerprint))
        })
        .collect()
}

/// Whether `value` encodes a string: text, or an id a device minted.
fn spells_text(value: &[u8]) -> bool {
    matches!(value.first(), Some(&(Tag::STRING | Tag::ID)))
}

/// The plain hash of a row's `fields`, its creation time left out and its version entries
/// (`embedded`) in, streamed from their bytes in the encoding the object they make has: its tag,
/// its count, then each name and value in ascending order of names.
fn plain(fields: &[u8], embedded: Option<&[u8]>) -> RemoteResult<String> {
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
    Ok(Hex::encode(&hash.finish()))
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

/// The lineage pairs a feed answer names (docs/spec/storage/ids.md, Named): each a hosted id and
/// the id another replica minted for its row.
fn named(values: Items<'_>) -> RemoteResult<Vec<storage::RemoteIdMapping>> {
    each(values, |pair| {
        let pair = Spans::exact(pair, "named row", &["table", "id", "lineage"])?;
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
    /// Every member the pages of a page's `members` name (docs/spec/sync/pages.yaml, Lean).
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
    /// docs/spec/sync/pages.yaml, Lean: the items of a `page`, or of `skeleton` where it is an
    /// array.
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

    /// Every address a wire array names.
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

/// The keys a projected row holds, none for a row spliced whole.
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
    /// What the answer carried for its room rows, none where it returned none.
    pub roomed: Option<Box<Roomed>>,
}

/// What an answer returning a room's rows carries for them, each as the answer carried it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roomed {
    /// docs/spec/sync/peers.yaml, Projected: the leases the deployment signed with this answer,
    /// one a room it names, which this device presents to that room's members.
    pub leases: Option<Vec<Vec<u8>>>,
    /// docs/spec/sync/peers.yaml, Ranked: each room row's fold units, marks and cells' sources,
    /// which this device lands in its rooms.
    pub units: Option<Vec<u8>>,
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

    /// The page `fields` holds beside the rows `listed` names; the caller has refused a field
    /// the answer may not name.
    pub(crate) fn fields(
        fields: &Spans<'_>,
        answer: &Shared,
        listed: Listed<'_>,
        seam: Option<Value>,
    ) -> RemoteResult<Self> {
        let changes = fields
            .pages("changes")?
            .into_iter()
            .map(Change::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        let files = fields.pages("files")?;
        let hashes = hashes(&changes, &files)?;
        let changes = changes
            .into_iter()
            .zip(hashes)
            .map(|(change, hashed)| PullChange::decode(change, answer, hashed))
            .collect::<RemoteResult<Vec<_>>>()?;
        let mut tables = Names::default();
        let carried = |change: &PullChange| PullMember {
            table: tables.name(0, &change.row.table),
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
        let files = files
            .into_iter()
            .map(PullFile::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        let result = match fields.present("result") {
            Some(skeleton) => {
                let skeleton =
                    Value::decode(skeleton).map_err(|_| fields.invalid("result", "a value"))?;
                let rows = match fields.present("resultRows") {
                    Some(rows) => PullResultRow::decode_all(rows)?,
                    None => PullResultRow::paged(
                        &skeleton,
                        &members,
                        &keys(fields.present("resultKeys"))?,
                    ),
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
    /// What the answer carried for its room rows: its leases, `count × bytes`, and its rows' units.
    fn roomed(fields: &Spans<'_>) -> RemoteResult<Option<Box<Roomed>>> {
        let leases = fields
            .present("leases")
            .is_some()
            .then(|| {
                let bytes = fields.bytes("leases")?;
                let mut input = value::Reader::new(&bytes);
                let leases = input
                    .list(&mut value::Reader::bytes)
                    .and_then(|leases| input.finish().map(|()| leases));
                leases.map_err(|_| fields.invalid("leases", "a list of leases"))
            })
            .transpose()?;
        let units = fields
            .present("rooms")
            .is_some()
            .then(|| fields.bytes("rooms"))
            .transpose()?;
        Ok((leases.is_some() || units.is_some()).then(|| Box::new(Roomed { leases, units })))
    }
}

/// A file a row a page's answer carries names: its hosted id, which the wire refuses unless it is
/// one, and what the deployment holds of it, `null` once it holds no such file.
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
                    &["sha256", "size", "contentType", "creationTime", "url"],
                )?;
                storage::RemoteFileState::Hosted(storage::HostedFile {
                    sha256: file.string("sha256")?,
                    size: Self::count(&file, "size")?,
                    content_type: file.present_string("contentType")?,
                    created_time: Self::count(&file, "creationTime")?,
                    url: file.string("url")?,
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

/// Every item of a wire array, each decoded by `decode`.
fn each<'a, T>(
    items: Items<'a>,
    decode: impl FnMut(&'a [u8]) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.map(decode).collect()
}
