use crate::StorageError;
use crate::keyspace::record::{Record, Values};
use rustc_hash::FxHashSet;
use std::cmp::Ordering;

use super::mutation::{CommitResult, Digest};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RemoteWork {
    pub mutations: usize,
    /// docs/spec/fields/sequencer.yaml, Lag
    pub settlements: usize,
    pub uploads: usize,
}

/// docs/spec/sync/push.yaml, Queued
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Queued {
    pub count: usize,
    pub since: Option<i64>,
}

/// docs/spec/sync/pages.yaml, Release; docs/spec/queries/watches.yaml, Upgraded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Birth {
    Elsewhere,
    Unreleased,
    Released,
}

impl Birth {
    pub(crate) const fn holds(self) -> bool {
        !matches!(self, Self::Elsewhere)
    }

    pub(crate) const fn byte(self) -> i64 {
        match self {
            Self::Elsewhere => 0,
            Self::Unreleased => 1,
            Self::Released => 2,
        }
    }

    pub(crate) fn decode(byte: i64) -> Result<Self, StorageError> {
        match byte {
            0 => Ok(Self::Elsewhere),
            1 => Ok(Self::Unreleased),
            2 => Ok(Self::Released),
            _ => Err(unborn()),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unborn() -> StorageError {
    StorageError::corrupt("a row's birth", "an unknown state".to_owned())
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowHead {
    pub table: String,
    pub local_document_id: String,
    pub current_rev_id: String,
    pub server_document_id: String,
    /// docs/spec/storage/layout.md, Accepted
    pub held: bool,
    /// docs/spec/sync/pages.yaml, Release
    pub birth: Birth,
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
    /// docs/spec/fields/lineage.yaml, Packed
    pub pairs: super::Packed,
    pub logical_clock: Option<i64>,
    pub received_time: i64,
}

/// docs/spec/mutations/online.yaml, Woken
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStand {
    Counted,
    Asked,
    Dormant,
    Other,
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
    pub withheld: Option<Unreturned>,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreturned {
    Scan,
    Unique,
    Both,
}

impl Unreturned {
    #[must_use]
    pub fn decode(mark: &str) -> Option<Self> {
        match mark {
            "scan" => Some(Self::Scan),
            "unique" => Some(Self::Unique),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    #[must_use]
    pub const fn hides(self, empty: bool) -> bool {
        match self {
            Self::Scan | Self::Both => true,
            Self::Unique => empty,
        }
    }

    fn join(left: Option<Self>, right: Option<Self>) -> Option<Self> {
        match (left, right) {
            (None, mark) | (mark, None) => mark,
            (Some(left), Some(right)) if left == right => Some(left),
            (Some(_), Some(_)) => Some(Self::Both),
        }
    }

    const fn code(mark: Option<Self>) -> usize {
        match mark {
            None => 0,
            Some(Self::Scan) => 1,
            Some(Self::Unique) => 2,
            Some(Self::Both) => 3,
        }
    }

    fn stored(code: usize) -> Result<Option<Self>, StorageError> {
        match code {
            0 => Ok(None),
            1 => Ok(Some(Self::Scan)),
            2 => Ok(Some(Self::Unique)),
            3 => Ok(Some(Self::Both)),
            _ => Err(StorageError::corrupt(
                "a mark of withheld rows",
                code.to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResultSince {
    pub digest: [u8; 32],
    /// docs/spec/storage/layout.md, Parts
    pub entry: Option<(ResultParts, ResultEntry)>,
}

/// docs/spec/storage/layout.md, Parts; docs/spec/runtime/dispatch.yaml, Readback
#[derive(Debug, Clone, PartialEq)]
pub struct ResultParts {
    key: String,
    parts: Box<[Part]>,
}

/// docs/spec/storage/layout.md, Parts
type Part = (Box<str>, Box<[u8]>);

impl ResultParts {
    /// docs/spec/storage/layout.md, Parts
    pub(crate) fn held(
        key: &str,
        parts: Vec<(String, Vec<u8>)>,
    ) -> Result<Option<(Self, ResultEntry)>, StorageError> {
        let held = Self {
            key: key.to_owned(),
            parts: parts
                .into_iter()
                .map(|(position, bytes)| (position.into_boxed_str(), bytes.into_boxed_slice()))
                .collect(),
        };
        Ok(held.join()?.map(|joined| (held, joined)))
    }

    fn join(&self) -> Result<Option<ResultEntry>, StorageError> {
        let parts = self
            .parts
            .iter()
            .map(|(position, bytes)| {
                ResultEntry::decode(
                    self.key.clone(),
                    position.to_string(),
                    &mut Values::new(bytes),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ResultEntry::join(self.key.clone(), parts))
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub fn withheld(&self) -> Result<Option<Unreturned>, StorageError> {
        self.parts.iter().try_fold(None, |mark, (_, bytes)| {
            let part = ResultEntry::unreturned(&mut Values::new(bytes))?;
            Ok(Unreturned::join(mark, part))
        })
    }

    /// docs/spec/storage/layout.md, Parts
    pub fn decode(&self) -> Result<ResultEntry, StorageError> {
        self.join()?.ok_or_else(|| {
            StorageError::Invariant("a result's parts held whole no longer join".to_owned())
        })
    }
}

/// docs/spec/sync/pages.yaml, Projected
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
            withheld: None,
        }
    }

    #[inline(never)]
    fn digest(skeleton: &value::Value, rows: &[ResultRow]) -> Digest {
        use value::{Tag, Value, Writer};
        let mut hash = value::Hasher::new(value::Domain::SKELETON);
        Self::frame(&mut hash, skeleton);
        let addresses = &mut |out: &mut Writer<'_>| {
            out.byte(Tag::ARRAY);
            out.list(rows, &mut |out, row| {
                out.byte(Tag::OBJECT);
                out.count(3 + usize::from(!row.keys.is_empty()));
                if !row.keys.is_empty() {
                    out.str("keys");
                    out.byte(Tag::ARRAY);
                    out.list(&row.keys, &mut |out, key| Value::string(out, key));
                }
                for (name, text) in [
                    ("path", &row.path),
                    ("rowId", &row.row_id),
                    ("table", &row.table),
                ] {
                    out.str(name);
                    Value::string(out, text);
                }
            });
        };
        let mut size = Writer::measure();
        addresses(&mut size);
        let length = u32::try_from(size.size()).unwrap_or(u32::MAX);
        hash.fixed(&length.to_be_bytes()).written(addresses);
        hash.finish()
    }

    fn frame(hash: &mut value::Hasher, value: &value::Value) {
        let mut size = value::Writer::measure();
        value.write(&mut size);
        let length = u32::try_from(size.size()).unwrap_or(u32::MAX);
        hash.fixed(&length.to_be_bytes()).value(value);
    }

    pub(crate) fn record(&self, mut record: Record, held: &[bool]) -> Record {
        record = record
            .flag(self.page.is_some())
            .count(Unreturned::code(self.withheld))
            .value(&self.skeleton)
            .count(self.rows.len());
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

    /// docs/spec/sync/pages.yaml, Unchanged
    pub(crate) fn same(&self, bytes: &[u8]) -> Result<bool, StorageError> {
        let mut values = Values::new(bytes);
        Ok(values.flag()? == self.page.is_some()
            && values.count()? == Unreturned::code(self.withheld)
            && bytes.ends_with(&self.skeleton_hash))
    }

    pub(crate) fn holds(bytes: &[u8]) -> Result<bool, StorageError> {
        Values::new(bytes).flag()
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
            first.withheld = Unreturned::join(first.withheld, part.withheld);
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

    /// docs/spec/sync/pages.yaml, Unreturned
    fn unreturned(values: &mut Values<'_>) -> Result<Option<Unreturned>, StorageError> {
        values.flag()?;
        Unreturned::stored(values.count()?)
    }

    pub(crate) fn stored(
        key: String,
        position: String,
        values: &mut Values<'_>,
    ) -> Result<StoredPart, StorageError> {
        let withheld = Self::unreturned(values)?;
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
            skeleton_hash: values.bytes()?.try_into().map_err(|_| {
                StorageError::corrupt("a skeleton digest", "another width".to_owned())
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
    Whole(std::sync::Arc<[RemotePrint]>),
    /// docs/spec/sync/pages.yaml, Watch, Unchanged
    Changed {
        entered: std::sync::Arc<[RemotePrint]>,
        moved: std::sync::Arc<[RemotePrint]>,
        exited: std::sync::Arc<[RemotePrint]>,
        /// docs/spec/sync/pages.yaml, Lean
        items: usize,
    },
}

impl Membership {
    /// docs/spec/storage/layout.md, Member
    #[cfg(feature = "counters")]
    pub fn whole<'a>(rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>) -> Self {
        Self::Whole(
            rows.into_iter()
                .map(|(table, id, plain)| RemotePrint {
                    print: Fingerprint::new(
                        table.as_bytes(),
                        id.as_bytes(),
                        plain,
                        None,
                        (None, None),
                    )
                    .print,
                    table: table.into(),
                    id: id.into(),
                    rewritten: false,
                })
                .collect(),
        )
    }
}

/// docs/spec/fields/feeds.yaml, Durable
#[derive(Debug, Clone, PartialEq)]
pub struct PageRow {
    pub member: RemoteMember,
    /// docs/spec/fields/log.yaml, Feed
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
    pub fn new(
        table: &[u8],
        id: &[u8],
        plain: &str,
        units: Option<&[u8]>,
        (lineage, refs): (Option<&[u8]>, Option<&[u8]>),
    ) -> Self {
        use value::Tag;
        let mut member = value::Hasher::new(value::Domain::MEMBER);
        let present =
            u8::from(units.is_some()) + u8::from(lineage.is_some()) + u8::from(refs.is_some());
        member.fixed(&[Tag::OBJECT, 4 + present]);
        if let Some(lineage) = lineage {
            Self::spelled(&mut member, b"lineage");
            member.fixed(lineage);
        }
        Self::spelled(&mut member, b"merge");
        member.fixed(&[Tag::ARRAY, 0]);
        Self::spelled(&mut member, b"plainHash");
        member.fixed(&[Tag::STRING]);
        Self::spelled(&mut member, plain.as_bytes());
        if let Some(refs) = refs {
            Self::spelled(&mut member, b"refs");
            member.fixed(refs);
        }
        Self::spelled(&mut member, b"rowId");
        member.fixed(id);
        Self::spelled(&mut member, b"table");
        member.fixed(table);
        if let Some(units) = units {
            Self::spelled(&mut member, b"units");
            member.fixed(units);
        }
        let mut print = [0; 8];
        print.copy_from_slice(&member.finish()[..8]);
        Self { print }
    }

    /// docs/spec/sync/push.yaml, Answered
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
                let kept =
                    |(name, _): &(&str, &value::Value)| AuthoritativeRow::kept(name, false, &[]);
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
    /// docs/spec/queries/pagination.yaml, Complete
    pub read_at: Option<i64>,
    /// docs/spec/fields/feeds.yaml, Tail
    pub tails: Vec<PageTail>,
    /// docs/spec/sync/peers.yaml, Landed
    pub landed: crate::room::LandedUnits,
    /// docs/spec/sync/driver.yaml, Follow
    pub carried: Vec<RemoteMember>,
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
    /// docs/spec/fields/feeds.yaml, Walked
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
    pub part: Option<String>,
    /// docs/spec/sync/pages.yaml, Owed
    pub owed: bool,
    pub seam: Option<value::Value>,
    /// docs/spec/queries/pagination.yaml, Journal
    pub journal: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteHeldWrite {
    pub page: RemotePageWrite,
    pub receipt: RemotePageReceipt,
    pub record: RemoteHeldPage,
    /// docs/spec/sync/pages.yaml, Lent
    pub lent: Option<String>,
}

/// docs/spec/fields/log.yaml, Prepared
pub trait RemoteVerdicts {
    fn names(&mut self) -> Vec<String>;
    fn answer(
        &mut self,
        holds: &mut crate::store::Holds,
    ) -> Result<
        (
            std::collections::BTreeSet<String>,
            Vec<crate::store::Rejected>,
        ),
        StorageError,
    >;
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

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePrint {
    pub print: [u8; 8],
    pub table: std::sync::Arc<str>,
    pub id: std::sync::Arc<str>,
    /// docs/spec/sync/pages.yaml, Rewritten
    pub rewritten: bool,
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub table: u32,
    pub record: u32,
}

/// docs/spec/sync/pages.yaml, Fingerprint
pub trait Namer {
    fn name(&mut self, table: &str, id: &std::sync::Arc<str>) -> Name;
    fn rename(&mut self, name: Name);
    fn unname(&mut self, name: Name);
    fn table(&self, name: Name) -> Option<&std::sync::Arc<str>>;
    fn id(&self, name: Name) -> Option<&std::sync::Arc<str>>;

    fn spell(&self, print: [u8; 8], name: Name, rewritten: bool) -> Option<RemotePrint> {
        Some(RemotePrint {
            print,
            table: std::sync::Arc::clone(self.table(name)?),
            id: std::sync::Arc::clone(self.id(name)?),
            rewritten,
        })
    }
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
    /// docs/spec/sync/keys.yaml, Deleted
    pub deleted: FxHashSet<super::doc::RowKey>,
    /// docs/spec/queries/watches.yaml, `OwnWrites`
    pub kept: Vec<super::doc::RowKey>,
    /// docs/spec/sync/pages.yaml, Rewritten
    pub unprinted: Vec<(String, [u8; 8])>,
    /// docs/spec/sync/pages.yaml, Applied; docs/spec/sync/peers.yaml, Frame
    pub released: Vec<super::doc::RowKey>,
    /// docs/spec/sync/peers.yaml, Unsigned
    pub framed: Vec<(String, Vec<u32>)>,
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
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub paired: Vec<String>,
    /// docs/spec/fields/feeds.yaml, Renewed
    pub unlisted: Vec<String>,
    /// docs/spec/sync/peers.yaml, Switched
    pub landed: Vec<super::doc::RowKey>,
    /// docs/spec/sync/driver.yaml, Follow
    pub named: Vec<String>,
}

/// docs/spec/storage/ids.md, Unnamed; docs/spec/runtime/dispatch.yaml, Localized
#[derive(Debug, Default)]
pub struct Pairs {
    pub filed: Vec<String>,
    pub hosted: Vec<String>,
    /// docs/spec/storage/ids.md, Unnamed
    pub renamed: Option<super::mutation::CommitResult>,
}

impl Pairs {
    /// docs/spec/storage/ids.md, Unnamed
    pub fn moved(&mut self) -> impl Iterator<Item = (String, String)> + use<> {
        (self.renamed.take().into_iter())
            .flat_map(|commit| commit.rows)
            .map(|row| (row.table, row.document_id))
    }
}

/// docs/spec/storage/ids.md, Unnamed; docs/spec/runtime/dispatch.yaml, Localized
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paired {
    pub rows: Vec<(String, String)>,
    pub hosted: Vec<String>,
}

impl Paired {
    pub fn join(&mut self, other: Self) {
        self.rows.extend(other.rows);
        self.hosted.extend(other.hosted);
    }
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

/// docs/spec/storage/ids.md, Reached
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locus<'a> {
    #[non_exhaustive]
    Hosted(String),
    /// docs/spec/storage/ids.md, First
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

    /// docs/spec/storage/ids.md, First
    #[must_use]
    pub fn filed(self) -> Option<String> {
        match self {
            Self::Hosted(id) => Some(id),
            Self::Minted { id, .. } => Some(id.into_owned()),
            Self::Unbound(_) => None,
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

/// docs/spec/fields/log.yaml, Prepared
#[derive(Debug, Clone, PartialEq)]
pub enum SettledRows {
    /// docs/spec/fields/merge.yaml, Answered
    Stamped {
        stamp: u64,
        refused: Vec<String>,
        archives: bool,
    },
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
    /// docs/spec/fields/log.yaml, Flipped; docs/spec/fields/merge.yaml, Assigned
    pub flipped: Vec<RetainedRevision>,
    /// docs/spec/fields/merge.yaml, Assigned
    pub refused: Vec<Rejection>,
    /// docs/spec/fields/merge.yaml, Assigned
    pub unkeyed: Vec<(String, i64)>,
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
    /// docs/spec/sync/push.yaml, Answered
    #[must_use]
    pub fn plain(row: Option<&value::Object>, collaborative: &[&str]) -> String {
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        match row {
            None => hasher.value(&value::Value::Null),
            Some(row) => {
                let kept = |(name, value): &(&str, &value::Value)| {
                    Self::kept(name, matches!(value, value::Value::Bytes(_)), collaborative)
                };
                hasher.object(
                    row.iter().filter(kept).count(),
                    &mut row.iter().filter(kept),
                )
            }
        };
        value::Hex::encode(&hasher.finish())
    }

    /// docs/spec/fields/sealed.yaml, Unindexed
    pub(crate) fn kept(name: &str, veiled: bool, collaborative: &[&str]) -> bool {
        name != "_id" && name != "_creationTime" && (veiled || !collaborative.contains(&name))
    }

    #[must_use]
    pub fn plain_encoded(row: Option<value::Entries<'_>>, collaborative: &[&str]) -> String {
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        match row {
            None => hasher.value(&value::Value::Null),
            Some(row) => {
                let kept = |(name, value): &(&str, &[u8])| {
                    Self::kept(
                        name,
                        value.first() == Some(&value::Tag::BYTES),
                        collaborative,
                    )
                };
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
            pairs: self.pairs.clone(),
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
