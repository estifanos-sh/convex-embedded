use crate::StorageError;
use crate::keyspace::record::{Record, Values};
use rustc_hash::FxHashSet;
use std::cmp::Ordering;

use super::mutation::{CommitResult, Digest};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RemoteWork {
    pub mutations: usize,
    /// The driver's count (docs/spec/fields/sequencer.yaml, Lag); the store reads none.
    pub settlements: usize,
    pub uploads: usize,
}

/// docs/spec/sync/push.yaml, Queued
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Queued {
    pub count: usize,
    pub since: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowHead {
    pub table: String,
    pub local_document_id: String,
    pub current_rev_id: String,
    pub server_document_id: String,
    /// docs/spec/storage/layout.md, Accepted
    pub held: bool,
    /// docs/spec/storage/layout.md, Accepted
    pub server_base: Option<String>,
    pub logical_clock: i64,
    pub updated_time: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldRow<'a> {
    pub table: &'a str,
    pub server_document_id: &'a str,
    pub plain_hash: &'a str,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthoritativeRow {
    pub table: String,
    pub local_document_id: Option<String>,
    pub server_document_id: String,
    pub plain_hash: String,
    pub row: Option<value::Shared>,
    pub logical_clock: Option<i64>,
    pub received_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RemoteMember {
    pub table: String,
    pub server_document_id: String,
}

/// docs/spec/storage/layout.md, Parts
#[derive(Debug, Clone, PartialEq)]
pub struct ResultEntry {
    pub key: String,
    /// docs/spec/storage/layout.md, Parts
    pub position: String,
    pub skeleton: value::Value,
    pub rows: Vec<ResultRow>,
    /// docs/spec/storage/layout.md, Parts
    pub page: Option<String>,
    pub skeleton_hash: Digest,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResultSince {
    pub digest: [u8; 32],
    pub entry: Option<ResultEntry>,
}

/// One row a retained result splices in: an RFC 6901 pointer into its skeleton and the hosted
/// row that goes there, whole, or projected onto `keys` in their order
/// (docs/spec/sync/pages.yaml, Projected).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultRow {
    pub path: String,
    pub table: String,
    pub row_id: String,
    pub keys: Vec<String>,
}

/// docs/spec/storage/layout.md, Parts
pub(crate) struct StoredPart {
    pub(crate) entry: ResultEntry,
    pub(crate) unheld: FxHashSet<RemoteMember>,
}

impl ResultEntry {
    /// docs/spec/storage/layout.md, Parts
    #[must_use]
    pub fn new(
        key: String,
        position: String,
        skeleton: value::Value,
        rows: Vec<ResultRow>,
        page: Option<String>,
    ) -> Self {
        let skeleton_hash = Self::digest(&skeleton, &rows);
        Self {
            key,
            position,
            skeleton,
            rows,
            page,
            skeleton_hash,
            withheld: false,
        }
    }

    #[inline(never)]
    fn digest(skeleton: &value::Value, rows: &[ResultRow]) -> Digest {
        let mut hash = value::Hasher::new(value::Domain::SKELETON);
        Self::frame(&mut hash, skeleton);
        let addresses = value::Value::Array(
            rows.iter()
                .map(|row| {
                    let mut address = value::Object::from([
                        ("path", value::Value::String(row.path.clone())),
                        ("rowId", value::Value::String(row.row_id.clone())),
                        ("table", value::Value::String(row.table.clone())),
                    ]);
                    if !row.keys.is_empty() {
                        address.insert(
                            "keys",
                            value::Value::Array(
                                row.keys.iter().cloned().map(value::Value::String).collect(),
                            ),
                        );
                    }
                    value::Value::Object(address)
                })
                .collect(),
        );
        Self::frame(&mut hash, &addresses);
        drop(addresses);
        hash.finish()
    }

    fn frame(hash: &mut value::Hasher, value: &value::Value) {
        let mut size = value::Writer::measure();
        value.write(&mut size);
        let length = u32::try_from(size.size()).unwrap_or(u32::MAX);
        hash.fixed(&length.to_be_bytes()).value(value);
    }

    pub(crate) fn record(&self, mut record: Record, held: &[bool]) -> Record {
        record = record.flag(self.page.is_some()).flag(self.withheld);
        if self.withheld {
            record = record.text(self.page.as_deref().unwrap_or_default());
        }
        record = record.value(&self.skeleton).count(self.rows.len());
        let (mut path, mut table) = ("", "");
        for (at, row) in self.rows.iter().enumerate() {
            record = record
                .text_after(path, &row.path)
                .text_after(table, &row.table)
                .packed(&row.row_id)
                .flag(!held.get(at).copied().unwrap_or(false))
                .count(row.keys.len());
            for key in &row.keys {
                record = record.text(key);
            }
            (path, table) = (&row.path, &row.table);
        }
        record.bytes(&self.skeleton_hash)
    }

    pub(crate) fn holds(bytes: &[u8]) -> Result<bool, StorageError> {
        Values::new(bytes).flag()
    }

    pub(crate) fn withheld_page(bytes: &[u8]) -> Result<Option<String>, StorageError> {
        let mut values = Values::new(bytes);
        values.flag()?;
        if !values.flag()? {
            return Ok(None);
        }
        values.text().map(Some)
    }

    /// docs/spec/storage/layout.md, Parts
    pub(crate) fn unheld(&self, held: &[bool]) -> FxHashSet<RemoteMember> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(at, _)| !held.get(*at).copied().unwrap_or(false))
            .map(|(_, row)| RemoteMember {
                table: row.table.clone(),
                server_document_id: row.row_id.clone(),
            })
            .collect()
    }

    pub(crate) fn part(&self) -> String {
        Self::part_of(&self.key, &self.position)
    }

    pub(crate) fn part_of(key: &str, position: &str) -> String {
        if position.is_empty() {
            key.to_owned()
        } else {
            format!("{key}\u{0}{position}")
        }
    }

    /// docs/spec/storage/layout.md, Parts
    pub(crate) fn join(key: String, parts: Vec<Self>) -> Option<Self> {
        let whole = parts.len() == 1;
        let mut parts = parts.into_iter();
        let mut first = parts.next()?;
        let Some(mut items) = (match first.skeleton.get_mut("page") {
            Some(value::Value::Array(items)) => Some(std::mem::take(items)),
            _ => None,
        }) else {
            if !whole {
                return None;
            }
            first.key = key;
            first.position = String::new();
            return Some(first);
        };
        let mut hash = value::Hasher::new(value::Domain::SKELETON_JOIN);
        hash.fixed(&first.skeleton_hash);
        let mut last: Option<value::Value> = None;
        for mut part in parts {
            hash.fixed(&part.skeleton_hash);
            first.withheld |= part.withheld;
            let Some(value::Value::Array(more)) = part.skeleton.get_mut("page") else {
                return None;
            };
            let mut more = std::mem::take(more);
            let offset = items.len();
            for row in part.rows {
                if let Some(path) = Self::shifted(&row.path, offset) {
                    first.rows.push(ResultRow { path, ..row });
                }
            }
            items.append(&mut more);
            last = Some(part.skeleton);
        }
        if let value::Value::Object(fields) = &mut first.skeleton {
            if let Some(last) = &last {
                for name in ["isDone", "continueCursor"] {
                    if let Some(value) = last.get(name) {
                        fields.insert(name.to_owned(), value.clone());
                    }
                }
            }
            fields.insert("page".to_owned(), value::Value::Array(items));
        }
        Some(Self {
            key,
            position: String::new(),
            skeleton: first.skeleton,
            rows: first.rows,
            page: None,
            skeleton_hash: hash.finish(),
            withheld: first.withheld,
        })
    }

    fn shifted(path: &str, offset: usize) -> Option<String> {
        let rest = path.strip_prefix("/page/")?;
        let (index, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        Some(format!(
            "/page/{}{tail}",
            index.parse::<usize>().ok()? + offset
        ))
    }

    pub(crate) fn decode(
        key: String,
        position: String,
        values: &mut Values<'_>,
    ) -> Result<Self, StorageError> {
        Self::stored(key, position, values).map(|part| part.entry)
    }

    pub(crate) fn stored(
        key: String,
        position: String,
        values: &mut Values<'_>,
    ) -> Result<StoredPart, StorageError> {
        values.flag()?;
        let withheld = values.flag()?;
        if withheld {
            values.text()?;
        }
        let skeleton = values.value()?;
        let mut unheld = FxHashSet::default();
        let count = values.count()?;
        let mut rows: Vec<ResultRow> = Vec::with_capacity(count);
        for _ in 0..count {
            let (path, table) = rows
                .last()
                .map_or(("", ""), |row| (row.path.as_str(), row.table.as_str()));
            let mut row = ResultRow {
                path: values.text_after(path)?,
                table: values.text_after(table)?,
                row_id: values.packed()?,
                keys: Vec::new(),
            };
            if values.flag()? {
                unheld.insert(RemoteMember {
                    table: row.table.clone(),
                    server_document_id: row.row_id.clone(),
                });
            }
            let keys = values.count()?;
            row.keys.reserve_exact(keys);
            for _ in 0..keys {
                row.keys.push(values.text()?);
            }
            rows.push(row);
        }
        let entry = Self {
            key,
            position,
            skeleton,
            rows,
            page: None,
            withheld,
            skeleton_hash: values
                .bytes()?
                .try_into()
                .map_err(|_| StorageError::Decode {
                    expected: "a skeleton digest",
                    index: 0,
                    got: "another width".to_owned(),
                })?,
        };
        Ok(StoredPart { entry, unheld })
    }

    /// docs/spec/storage/layout.md, Parts
    pub(crate) fn disclosed(&self) -> FxHashSet<RemoteMember> {
        self.rows
            .iter()
            .map(|row| RemoteMember {
                table: row.table.clone(),
                server_document_id: row.row_id.clone(),
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    Whole(Vec<RemoteMember>),
    /// A `rows` answer (docs/spec/sync/pages.yaml, Watch): these rows are members no longer, and
    /// `over` the page's prints it named its rows against.
    Changed {
        removed: Vec<RemoteMember>,
        over: std::sync::Arc<[RemotePrint]>,
    },
}

/// A row a page write carries, with the `fieldRef` of each field its page discloses of it
/// (docs/spec/fields/feeds.yaml, Durable) and the hosted files it names. A row the write does not carry keeps what it held.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRow {
    pub member: RemoteMember,
    pub files: Vec<String>,
    /// docs/spec/fields/log.yaml, Feed: each field the page hands a capability of, its seal and
    /// the snapshot it is good through.
    pub grants: Vec<(String, String, i64)>,
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub print: [u8; 8],
}

impl Fingerprint {
    /// docs/spec/storage/layout.md, Member
    #[must_use]
    #[inline(never)]
    pub fn new(table: &[u8], id: &[u8], plain: &str, files: &[(&[u8], &[u8])]) -> Self {
        use value::Tag;
        let mut member = value::Hasher::new(value::Domain::MEMBER);
        member.fixed(&[Tag::OBJECT, 5]);
        Self::spelled(&mut member, b"files");
        member.fixed(&[Tag::ARRAY]);
        Self::count(&mut member, files.len());
        for (file, sha256) in files {
            member.fixed(&[Tag::ARRAY, 2]).fixed(file).fixed(sha256);
        }
        Self::spelled(&mut member, b"merge");
        member.fixed(&[Tag::ARRAY, 0]);
        Self::spelled(&mut member, b"plainHash");
        member.fixed(&[Tag::STRING]);
        Self::spelled(&mut member, plain.as_bytes());
        Self::spelled(&mut member, b"rowId");
        member.fixed(id);
        Self::spelled(&mut member, b"table");
        member.fixed(table);
        let mut print = [0; 8];
        print.copy_from_slice(&member.finish()[..8]);
        Self { print }
    }

    /// docs/spec/sync/push.yaml, Answered: a row a record wrote, `None` once deleted, by the
    /// [`value::Sip`] hash under its record's key of its name and then its body but its id and
    /// creation time as the value encoding writes it, as `Prints.wrote`
    /// (`packages/embedded/src/lib/prints.ts`) computes it: a row the record inserted by `place`,
    /// its place among the record's inserts, as a zero byte and that count, any other by `id` as
    /// the value encoding writes a string, whose length is never zero.
    #[must_use]
    pub fn wrote(
        sip: &value::Sip,
        id: &str,
        place: Option<usize>,
        row: Option<&value::Object>,
    ) -> Self {
        let mut out = value::Writer::sipping(sip);
        match place {
            Some(place) => {
                out.byte(0);
                out.count(place);
            }
            None => out.str(id),
        }
        match row {
            None => value::Value::Null.write(&mut out),
            Some(row) => {
                let kept = |(name, _): &(&str, &value::Value)| AuthoritativeRow::kept(name, &[]);
                value::Value::object(
                    &mut out,
                    row.iter().filter(kept).count(),
                    row.iter().filter(kept),
                );
            }
        }
        Self {
            print: out.sipped(),
        }
    }

    /// docs/spec/sync/pages.yaml, Fingerprint: a row the page holds but does not return, by the
    /// two 32-bit lanes of cyrb53 over its `table|id` text's UTF-16 units, the second lane first,
    /// as `Prints.withheld` (`packages/embedded/src/lib/prints.ts`) computes it.
    #[must_use]
    pub fn withheld(table: &str, id: &str) -> Self {
        let mut first = 0xdead_beef_u32;
        let mut second = 0x41c6_ce57_u32;
        for unit in table
            .encode_utf16()
            .chain([u16::from(b'|')])
            .chain(id.encode_utf16())
        {
            first = (first ^ u32::from(unit)).wrapping_mul(0x9e37_79b1);
            second = (second ^ u32::from(unit)).wrapping_mul(0x5f35_6495);
        }
        first = (first ^ (first >> 16)).wrapping_mul(0x85eb_ca6b);
        first ^= (second ^ (second >> 13)).wrapping_mul(0xc2b2_ae35);
        second = (second ^ (second >> 16)).wrapping_mul(0x85eb_ca6b);
        second ^= (first ^ (first >> 13)).wrapping_mul(0xc2b2_ae35);
        Self {
            print: ((u64::from(second) << 32) | u64::from(first)).to_be_bytes(),
        }
    }

    fn spelled(member: &mut value::Hasher, text: &[u8]) {
        Self::count(member, text.len());
        member.fixed(text);
    }

    fn count(member: &mut value::Hasher, count: usize) {
        let mut spelled = [0; 10];
        let mut out = value::Writer::filling(&mut spelled);
        out.count(count);
        let width = out.filled().unwrap_or_default();
        member.fixed(spelled.get(..width).unwrap_or_default());
    }
}

/// docs/spec/storage/layout.md, Parts
#[derive(Debug, Clone, PartialEq)]
pub struct RemotePageWrite {
    pub subscription: String,
    pub members: Membership,
    /// docs/spec/sync/pages.yaml, Unreturned: none of them among `members` or `projections`.
    pub withheld: Vec<RemoteMember>,
    pub projections: Vec<AuthoritativeRow>,
    pub holdings: Vec<PageRow>,
    pub files: Vec<super::RemoteFile>,
    pub received_time: i64,
    /// docs/spec/storage/layout.md, Parts
    pub results: Vec<ResultEntry>,
    // docs/spec/queries/watches.yaml, StoreRefused
    pub kept: bool,
    pub stands: bool,
    /// docs/spec/mutations/commit/timestamps.yaml, Allocate
    pub observed: Option<i64>,
    /// The deployment timestamp the page was read at, the stamp of its part of the result
    /// (docs/spec/queries/pagination.yaml, Complete).
    pub read_at: Option<i64>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub tails: Vec<PageTail>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub landed: crate::room::LandedUnits,
}

/// docs/spec/fields/feeds.yaml, Tail
#[derive(Debug, Clone, PartialEq)]
pub struct PageTail {
    pub table: String,
    pub row: String,
    pub field: String,
    pub tail: crate::fields::Tail,
    pub up_to: i64,
    pub named: Vec<RemoteIdMap>,
    /// docs/spec/fields/feeds.yaml, Walked: the answer's first tail, in the deployment's order,
    /// says `more` having read no row, so its run carries none of the answer's tails.
    pub walked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePageReceipt {
    pub page_id: String,
}

impl RemotePageReceipt {
    pub(crate) fn decode(&self) -> Result<(), StorageError> {
        Self::decode_id(&self.page_id)
    }

    pub(crate) fn decode_id(value: &str) -> Result<(), StorageError> {
        let valid = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if !valid(value) {
            return Err(StorageError::Unsatisfiable(
                "remote page receipt requires a lowercase SHA-256 page id".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteHeldPage {
    pub subscription: String,
    pub scope: String,
    pub function: String,
    pub args: value::Value,
    pub position: String,
    pub answered: bool,
    pub cursor: Option<String>,
    pub last: Option<String>,
    pub result_key: String,
    /// docs/spec/sync/pages.yaml, Fingerprint: each row the page holds, by fingerprint.
    pub prints: std::sync::Arc<[RemotePrint]>,
    pub part: Option<String>,
    /// docs/spec/sync/pages.yaml, Owed
    pub owed: bool,
    pub seam: Option<value::Value>,
    /// docs/spec/sync/pages.yaml, Held: the app dropped the page and the lane has yet to let it go.
    pub closing: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteHeldWrite {
    pub page: RemotePageWrite,
    pub receipt: RemotePageReceipt,
    pub record: RemoteHeldPage,
}

/// docs/spec/sync/pages.yaml, Untaken: one entry's pages a turn takes up, and what they came to
/// once written.
#[derive(Debug)]
pub struct RemoteHeldUnit {
    pub pages: Vec<RemoteHeldWrite>,
    pub written: Option<HeldWritten>,
}

/// docs/spec/fields/log.yaml, Prepared: the verdicts of the held records a settled push carried,
/// which the commit settling it answers, so no store holds the push settled and its records
/// unanswered.
pub trait RemoteVerdicts {
    fn names(&mut self, refiled: Vec<(String, String)>) -> Vec<String>;
    fn answer(&mut self, holds: &mut crate::store::Holds) -> Result<Vec<String>, StorageError>;
}

pub trait RemoteHeldUnits {
    fn unit(&mut self, at: usize) -> Option<&mut RemoteHeldUnit>;
}

impl RemoteHeldUnits for Vec<RemoteHeldUnit> {
    fn unit(&mut self, at: usize) -> Option<&mut RemoteHeldUnit> {
        self.get_mut(at)
    }
}

/// docs/spec/sync/pages.yaml, Untaken
#[derive(Debug)]
pub enum HeldWritten {
    Landed(Vec<RemotePageWriteResult>),
    Stale,
    /// docs/spec/queries/watches.yaml, `StoreRefused`
    Refused {
        at: usize,
        error: StorageError,
    },
}

/// docs/spec/sync/pages.yaml, Fingerprint: one row a held page holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePrint {
    pub print: [u8; 8],
    pub table: std::sync::Arc<str>,
    pub id: std::sync::Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePageAttempt {
    pub subscription: String,
    pub page_id: String,
    pub previous_page_id: Option<String>,
    pub(crate) state: Attempt,
}

/// docs/spec/sync/pages.yaml, Attempt
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attempt {
    Staged { by: [u8; 16] },
    Repull,
}

impl RemotePageAttempt {
    pub(crate) fn decode(&self) -> Result<(), StorageError> {
        if self.subscription.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "remote page attempt subscription must not be empty".to_owned(),
            ));
        }
        RemotePageReceipt::decode_id(&self.page_id)?;
        if self.state == (Attempt::Staged { by: [0; 16] }) {
            return Err(StorageError::Unsatisfiable(
                "remote page attempt requires a nonzero store open id".to_owned(),
            ));
        }
        if let Some(previous) = &self.previous_page_id {
            RemotePageReceipt::decode_id(previous)?;
            if previous == &self.page_id {
                return Err(StorageError::Unsatisfiable(
                    "remote page attempt must differ from its previous receipt".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePageAttemptResolution {
    Applied,
    NotApplied,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuthoritativeApplyResult {
    pub committed: Vec<CommitResult>,
    pub reroots: Vec<RetainedRevision>,
    /// docs/spec/queries/watches.yaml, Paged
    pub disclosed: FxHashSet<super::doc::RowKey>,
    /// The rows a deployment's record delivered deleted, never one a settlement or a release
    /// stopped holding (docs/spec/sync/keys.yaml, Added).
    pub deleted: FxHashSet<super::doc::RowKey>,
    /// The rows a release kept as a held query lists them, unchanged: each still runs its
    /// table's readers again (docs/spec/queries/watches.yaml, `OwnWrites`).
    pub kept: Vec<super::doc::RowKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedRevision {
    pub table: String,
    pub local_document_id: String,
    pub archived_rev_id: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemotePageWriteResult {
    pub projection: AuthoritativeApplyResult,
    pub projection_deleted: usize,
    pub result_changed: Option<String>,
    /// docs/spec/sync/pages.yaml, Newer
    pub stale: bool,
    pub files: Vec<String>,
    pub downloads: bool,
    pub fed: Vec<((String, String, String), crate::fields::Fed)>,
    pub tailed: Vec<CommitResult>,
    pub flipped: Vec<RetainedRevision>,
    pub filed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIdMap {
    pub table: String,
    pub server_document_id: String,
    pub local_document_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteScheduleMap {
    pub local_id: String,
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRevisionMap {
    pub ordinal: usize,
    pub rev_id: String,
}

/// The row an id names, as the id view resolves it (docs/spec/storage/ids.md, Reached): the id
/// the store files it under, and what a push names it by. A minted id whose settlement filed its
/// row under its hosted id resolves through its lineage to that hosted id. Only the id view
/// builds one, so a lookup handed a `Locus` reads the row where it is filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locus<'a> {
    #[non_exhaustive]
    Hosted(String),
    /// docs/spec/storage/ids.md, Filed
    #[non_exhaustive]
    Minted {
        id: std::borrow::Cow<'a, str>,
        hosted: Option<String>,
    },
    #[non_exhaustive]
    Unbound(std::borrow::Cow<'a, str>),
}

impl Locus<'_> {
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Hosted(id) => id,
            Self::Minted { id, .. } | Self::Unbound(id) => id,
        }
    }

    #[must_use]
    pub fn into_id(self) -> String {
        match self {
            Self::Hosted(id) => id,
            Self::Minted { id, .. } | Self::Unbound(id) => id.into_owned(),
        }
    }

    #[must_use]
    pub fn into_owned(self) -> Locus<'static> {
        match self {
            Self::Hosted(id) => Locus::Hosted(id),
            Self::Minted { id, hosted } => Locus::Minted {
                id: std::borrow::Cow::Owned(id.into_owned()),
                hosted,
            },
            Self::Unbound(id) => Locus::Unbound(std::borrow::Cow::Owned(id.into_owned())),
        }
    }

    #[must_use]
    pub fn hosted(self) -> Option<String> {
        match self {
            Self::Hosted(hosted)
            | Self::Minted {
                hosted: Some(hosted),
                ..
            } => Some(hosted),
            Self::Minted { hosted: None, .. } | Self::Unbound(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RemoteRowTarget<'a> {
    pub table: &'a str,
    pub local_document_id: std::borrow::Cow<'a, str>,
    pub retain: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSettlementWrite<'a> {
    pub mutation_id: &'a str,
    pub expected_commit_seq: i64,
    pub now_ms: i64,
    pub outcome: RemoteSettlementOutcome<'a>,
    /// docs/spec/mutations/settlement.yaml, Atomic
    pub rows: Option<SettledRows>,
    /// docs/spec/mutations/commit/timestamps.yaml, Allocate
    pub observed: Option<i64>,
}

/// docs/spec/fields/log.yaml, Answered
#[derive(Debug, Clone, PartialEq)]
pub enum SettledRows {
    /// Each row stands under `stamp`, held as its device authored it until the feed lands it
    /// (docs/spec/fields/merge.yaml, Answered), but for the fields `refused` names by `fieldRef`.
    /// `archives` when the deployment's run wrote otherwise than the device's: each row the
    /// device wrote keeps a revision.
    Stamped {
        stamp: u64,
        refused: Vec<String>,
        archives: bool,
    },
    /// The record was refused, with the application's data when it threw some;
    /// docs/spec/sync/reclaim.yaml, Reclaimed
    Refused {
        data: Option<std::sync::Arc<value::Value>>,
        reclaimed: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteSettlementOutcome<'a> {
    Applied {
        ids: Vec<RemoteIdMap>,
        /// docs/spec/mutations/settlement.yaml, Atomic
        dropped: Vec<RemoteRowTarget<'a>>,
        schedules: Vec<RemoteScheduleMap>,
        projections: Vec<AuthoritativeRow>,
        /// docs/spec/mutations/revisions.yaml, Made
        revisions: std::sync::Arc<[RemoteRevisionMap]>,
        /// docs/spec/sync/pages.yaml, Newer
        committed_at: Option<i64>,
    },
    Rejected {
        rejection: Rejection,
        schedules: Vec<String>,
        targets: Vec<RemoteRowTarget<'a>>,
        projections: Vec<AuthoritativeRow>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    LimitExceeded,
}

impl Refusal {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::LimitExceeded => "limitExceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Rejected,
    Inadmissible(Refusal),
    /// docs/spec/sync/reclaim.yaml, Reclaimed
    Reclaimed,
}

impl Rejection {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Rejected => "EMBEDDED_REJECTED",
            Self::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Self::Reclaimed => "EMBEDDED_REPLAY_RECLAIMED",
        }
    }

    /// docs/spec/mutations/settlement.yaml, Receipted
    #[must_use]
    pub fn refused(data: &value::Value) -> Option<String> {
        if let Some(nested) = super::DocumentSize::nested(1 + data.nesting()) {
            return Some(nested);
        }
        let receipt = value::Object::from([
            (
                "error",
                value::Value::String(Self::Rejected.code().to_owned()),
            ),
            ("data", value::Value::Null),
        ]);
        value::Large::refusal(super::DocumentSize::sized(
            receipt.size() - value::Value::Null.size() + data.size(),
            value::Limits::SHORTEST_ID,
        ))
    }

    /// docs/spec/mutations/settlement.yaml, Receipted
    #[must_use]
    pub fn record(self) -> String {
        match self {
            Self::Inadmissible(refusal) => format!("{}:{}", self.code(), refusal.code()),
            _ => self.code().to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSettlementWriteResult {
    pub projection: AuthoritativeApplyResult,
    /// docs/spec/fields/log.yaml, Flipped: the revisions this push's own rows kept when its answer
    /// named them refused at head, and those of the unsent records its respelling refused
    /// (docs/spec/fields/merge.yaml, Assigned).
    pub flipped: Vec<RetainedRevision>,
    /// docs/spec/fields/merge.yaml, Assigned: the rejection of each unsent record the respelling
    /// of a held field of a row this push inserted refused.
    pub refused: Vec<Rejection>,
}

impl SettledRows {
    pub(crate) const fn archives(&self) -> bool {
        match self {
            Self::Stamped { archives, .. } => *archives,
            Self::Refused { .. } => true,
        }
    }
}

pub(crate) enum RecordOrder {
    Adopt,
    Known,
    Stale,
}

impl AuthoritativeRow {
    /// docs/spec/sync/push.yaml, Answered: the plain hash the store keeps of `row`, its id, its
    /// creation time and its `collaborative` fields left out; a deleted row's is that of `null`.
    #[must_use]
    pub fn plain(row: Option<&value::Object>, collaborative: &[&str]) -> String {
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        match row {
            None => hasher.value(&value::Value::Null),
            Some(row) => {
                let kept = |(name, _): &(&str, &value::Value)| Self::kept(name, collaborative);
                hasher.object(
                    row.iter().filter(kept).count(),
                    &mut row.iter().filter(kept),
                )
            }
        };
        value::Hex::encode(&hasher.finish())
    }

    pub(crate) fn kept(name: &str, collaborative: &[&str]) -> bool {
        name != "_id" && name != "_creationTime" && !collaborative.contains(&name)
    }

    #[must_use]
    pub fn plain_encoded(row: Option<value::Entries<'_>>, collaborative: &[&str]) -> String {
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        match row {
            None => hasher.value(&value::Value::Null),
            Some(row) => {
                let kept = |(name, _): &(&str, &[u8])| Self::kept(name, collaborative);
                hasher.entries(row.clone().filter(kept).count(), &mut row.filter(kept))
            }
        };
        value::Hex::encode(&hasher.finish())
    }

    #[must_use]
    pub(crate) fn with_row(&self, row: Option<value::Shared>) -> Self {
        Self {
            table: self.table.clone(),
            local_document_id: self.local_document_id.clone(),
            server_document_id: self.server_document_id.clone(),
            plain_hash: self.plain_hash.clone(),
            row,
            logical_clock: self.logical_clock,
            received_time: self.received_time,
        }
    }

    pub(crate) fn clock(&self, existing: Option<&RowHead>) -> i64 {
        self.logical_clock
            .or_else(|| existing.map(|state| state.logical_clock))
            .unwrap_or(0)
    }

    pub(crate) fn order(&self, existing: Option<&RowHead>) -> RecordOrder {
        let Some(existing) = existing else {
            return RecordOrder::Adopt;
        };
        let known = || {
            if existing.held && existing.server_base.as_deref() == Some(self.plain_hash.as_str()) {
                RecordOrder::Known
            } else {
                RecordOrder::Adopt
            }
        };
        let Some(clock) = self.logical_clock else {
            return known();
        };
        if existing.server_base.is_none() {
            return RecordOrder::Adopt;
        }
        match clock.cmp(&existing.logical_clock) {
            Ordering::Greater => RecordOrder::Adopt,
            Ordering::Equal => known(),
            Ordering::Less => RecordOrder::Stale,
        }
    }
}
