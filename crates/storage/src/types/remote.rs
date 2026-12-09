use crate::StorageError;
use crate::keyspace::record::{Record, Values};
use rustc_hash::FxHashSet;
use std::cmp::Ordering;

use super::mutation::{CommitResult, Digest};

/// Durable remote work retained by the local store.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RemoteWork {
    pub mutations: usize,
    /// The driver's count (docs/spec/fields/sequencer.yaml, Lag); the store reads none.
    pub settlements: usize,
    pub uploads: usize,
}

/// The pushes the device committed and the deployment has not settled: how many, and the wall
/// time in milliseconds the first by commit sequence was queued at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Queued {
    pub count: usize,
    pub since: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowHead {
    pub table: String,
    pub local_document_id: String,
    /// The rev id currently projecting to the visible row.
    pub current_rev_id: String,
    pub server_document_id: String,
    /// The documents hold the row `server_base` names: a pending write that stood over the row
    /// when its base moved leaves it unset, so a later delivery of that base is adopted.
    pub held: bool,
    /// The last server-adopted projection hash. `None` means this row was never confirmed by the
    /// server (locally-created and not yet round-tripped) — the DIRTY/CLEAN deletion guard key.
    /// While a pending local write stands on the row, the row the server last accepted is kept
    /// in the row's origin record (`Origin::RemoteProjection`), which a rejection restores
    /// from; otherwise the documents hold it.
    pub server_base: Option<String>,
    pub logical_clock: i64,
    pub updated_time: i64,
}

/// One row a pull delivered, as the store is asked whether it already holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldRow<'a> {
    pub table: &'a str,
    pub server_document_id: &'a str,
    pub plain_hash: &'a str,
    /// The delivery carries the row rather than its deletion.
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthoritativeRow {
    pub table: String,
    pub local_document_id: Option<String>,
    pub server_document_id: String,
    /// Stable hash of the app-visible plain fields, excluding ids, creation time, and merge fields.
    pub plain_hash: String,
    /// The row's object as the deployment holds it, in its encoding: its creation time among its
    /// fields, its id not, which is `server_document_id`.
    pub row: Option<value::Shared>,
    pub logical_clock: Option<i64>,
    pub received_time: i64,
}

/// Hosted identity of one row in an authorized query result.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RemoteMember {
    pub table: String,
    pub server_document_id: String,
}

/// One retained authored-result cache entry, or one page's part of it. `key` is the precomputed
/// hash; a paginated query's result is held a part per page, under the page's
/// `position` among its query's pages, and read whole by joining the parts in position order
/// (`ResultEntry::join`), so a page that lands writes its own part and nothing else. The store
/// fills the partition column from its active identity, and `skeleton_hash` gates the zero-write
/// fast path.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultEntry {
    pub key: String,
    /// The page's position among its query's pages; empty for a result no page holds and for
    /// the first page.
    pub position: String,
    /// The result with each row it splices in left `null`.
    pub skeleton: value::Value,
    /// Where each row goes in the skeleton.
    pub rows: Vec<ResultRow>,
    /// The subscription of the page whose part this is, when that page answered rows: the part
    /// holds the page's members, which the store holds once, as the page's membership, and the
    /// part only whether it holds them, so a part read back names none.
    pub page: Option<String>,
    /// A digest of the skeleton and the rows it splices in.
    pub skeleton_hash: Digest,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub withheld: bool,
}

/// A retained result as its digest, the SHA-256 of the record the store holds, and its entry
/// unless the digest was the one its reader already held.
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

/// A retained result's part as the store holds it: its entry, and the rows it splices in that its
/// page does not hold, which the store indexes under the part itself.
pub(crate) struct StoredPart {
    pub(crate) entry: ResultEntry,
    pub(crate) unheld: FxHashSet<RemoteMember>,
}

impl ResultEntry {
    /// Its `skeleton_hash` covers the rows and values it splices in, so a change to them alone writes.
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

    /// `value`'s encoding as a length-prefixed part of `hash`, streamed rather than built.
    fn frame(hash: &mut value::Hasher, value: &value::Value) {
        let mut size = value::Writer::measure();
        value.write(&mut size);
        let length = u32::try_from(size.size()).unwrap_or(u32::MAX);
        hash.fixed(&length.to_be_bytes()).value(value);
    }

    /// The part's record, `held` saying of each row it splices in, in order, whether its page
    /// holds it.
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

    /// Whether the part stored as `bytes` holds its page's members, read from its first byte.
    pub(crate) fn holds(bytes: &[u8]) -> Result<bool, StorageError> {
        Values::new(bytes).flag()
    }

    /// The subscription of the page whose members the part stored as `bytes` withholds.
    pub(crate) fn withheld_page(bytes: &[u8]) -> Result<Option<String>, StorageError> {
        let mut values = Values::new(bytes);
        values.flag()?;
        if !values.flag()? {
            return Ok(None);
        }
        values.text().map(Some)
    }

    /// The rows the part splices in that its page does not hold (`held`, as [`Self::record`]
    /// takes it): what the store indexes under the part, since the page's membership holds the
    /// rest.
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

    /// What the store files this part under where one part stands for another: its key, and its
    /// page's position after a NUL when it has one.
    pub(crate) fn part(&self) -> String {
        Self::part_of(&self.key, &self.position)
    }

    /// What the store files the part at `key` and `position` under ([`Self::part`]).
    pub(crate) fn part_of(key: &str, position: &str) -> String {
        if position.is_empty() {
            key.to_owned()
        } else {
            format!("{key}\u{0}{position}")
        }
    }

    /// The result `parts`, in position order, read as one: a paginated result's `page` arrays
    /// joined, each row path moved past the items of the parts before it, and `isDone` and
    /// `continueCursor` the last part's; any other result is the first part's. Its digest covers
    /// every part's. A part that holds no page beside others is a page the deployment has not
    /// answered yet (pending, or refused until its watch answers again): the parts are then not
    /// the deployment's copy of the result, and there is none to join.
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

    /// A row path under `/page/<index>` moved `offset` items along; any other path has no place
    /// in a later page.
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

    /// Every row the result splices in. The rows its page holds are the page's membership,
    /// which holds them apart from the part.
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

/// The rows a page write names its page as holding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    /// An open or a re-run, which reads the page whole: every row it holds.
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
    /// The member digest of the object `{files, merge, plainHash, rowId, table}` a row the page
    /// holds is named by, streamed from the encodings of its `table` and `id` and of each file it
    /// names, its id and the hosted `sha256` (`null` once none is held): written as that object's
    /// encoding is, its five fields in ascending order of names, `merge` empty.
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

    /// `text` as an encoding spells a name or a string's text: its length, then itself.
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

/// One indivisible page write: its projections, its membership and its retained result commit
/// together or not at all.
#[derive(Debug, Clone, PartialEq)]
pub struct RemotePageWrite {
    pub subscription: String,
    pub members: Membership,
    /// docs/spec/sync/pages.yaml, Unreturned: none of them among `members` or `projections`.
    pub withheld: Vec<RemoteMember>,
    pub projections: Vec<AuthoritativeRow>,
    /// What the page holds under each row it carries.
    pub holdings: Vec<PageRow>,
    /// The files the rows it carries name, as the deployment answered them.
    pub files: Vec<super::RemoteFile>,
    pub received_time: i64,
    /// The parts of retained results this write lands, each a page's own result with the rows
    /// its page holds, written inside this page's transaction so they commit atomically with
    /// membership and projection: a write carries the parts of every page of its query a
    /// turn answered, so a reader never joins one page's new part beside another's old one.
    pub results: Vec<ResultEntry>,
    /// The page keeps the rows and files it holds: a refused answer, which changes only its
    /// record and its part of the result, and carries no members, rows or files.
    pub kept: bool,
    /// The page's part of its query's result stands as it is: a `rows` answer that left it
    /// unchanged. Every row the part splices in is still a member, so the members this write
    /// lets go of leave with it rather than being kept by the part.
    pub stands: bool,
    /// The newest deployment timestamp the session had seen when it prepared the write, at or
    /// past every `db.vars.commitTs` its rows carry: the store's commit timestamps follow it.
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

/// A page the replica holds through its row-sync inbox, as it opened it: what a restarted replica
/// knows of the pages it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteHeldPage {
    /// The store subscription the page's rows are held under.
    pub subscription: String,
    /// The scope entry the page was opened for.
    pub scope: String,
    pub function: String,
    /// The page's query arguments.
    pub args: value::Value,
    /// Where the page sits among its scope entry's pages, in byte order; the page the entry
    /// opened is the empty position.
    pub position: String,
    /// Whether the page holds a result of its own, which is its part of its entry's result.
    pub answered: bool,
    /// Where a later page continues this one while its result is not done: its continue cursor,
    /// and the row its last item is.
    pub cursor: Option<String>,
    pub last: Option<String>,
    /// The retained result the page's query answers into, which leaves with the query's last
    /// page when the query leaves the scope, even one it left while no driver ran.
    pub result_key: String,
    /// docs/spec/sync/pages.yaml, Fingerprint: each row the page holds, by fingerprint.
    pub prints: std::sync::Arc<[RemotePrint]>,
    /// The digest of the page's part as the store holds it.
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
    /// The held fields the verdicts move, under the names the store files them by once
    /// `refiled`, each held field the store refiled under its row's hosted id since the driver
    /// last took them, as `(minted, hosted)`, which the driver takes up here.
    fn names(&mut self, refiled: Vec<(String, String)>) -> Vec<String>;
    /// Answers the verdicts over the held fields: those whose view they moved, which the commit
    /// shows; any other's view stays as it stands for the next pass that names it.
    fn answer(&mut self, holds: &mut crate::store::Holds) -> Result<Vec<String>, StorageError>;
}

/// The entries a turn takes up, in order, each reached by its place.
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
    /// Staged by the store instance `by`, whose write may have landed.
    Staged {
        by: [u8; 16],
    },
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
    /// Documents the server authoritatively re-rooted (a CAS reject): the local edit lost and was
    /// preserved as an archived rev. Surfaced as a conflict the app can act on.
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

/// A server re-root: a local edit lost a compare-and-swap and was archived instead of destroyed.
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
    /// The retained-result cache key this page durably rewrote, or `None` when the page
    /// carried no result or hit the zero-write fast path. Surfaces the membership-free result
    /// change so the tick can re-emit a watch whose reconstruction changed with no
    /// member/projection row.
    pub result_changed: Option<String>,
    /// The page named live a row this replica holds as deleted by the deployment: an answer read
    /// before that delete, so it wrote nothing and the page is read again.
    pub stale: bool,
    /// The device's ids of the files the page found the deployment no longer holds, which left
    /// the device.
    pub files: Vec<String>,
    /// Whether the page left a file waiting for its bytes.
    pub downloads: bool,
    pub fed: Vec<((String, String, String), crate::fields::Fed)>,
    pub tailed: Vec<CommitResult>,
    pub flipped: Vec<RetainedRevision>,
    pub filed: Vec<String>,
    /// docs/spec/sync/peers.yaml, Released: the held records the page's feeds woke a member's
    /// frames to place, each pending on its author's push.
    pub placed: Vec<crate::PlacedHeld>,
}

/// One hosted/local document-ID binding accepted with an applied push verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIdMap {
    pub table: String,
    pub server_document_id: String,
    pub local_document_id: String,
}

/// One local/hosted schedule-ID binding accepted with an applied push verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteScheduleMap {
    pub local_id: String,
    pub server_id: String,
}

/// The revision a deployment's run made for one create or retain checkpoint of a push, by the
/// checkpoint's ordinal.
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
    /// Filed under its hosted id, which a push names it by.
    #[non_exhaustive]
    Hosted(String),
    /// Filed under `id`, an id this device minted, which a push names by `hosted` once its
    /// settlement answered one and holds back while it is `None`.
    #[non_exhaustive]
    Minted {
        id: std::borrow::Cow<'a, str>,
        hosted: Option<String>,
    },
    /// No row a replicated table maps: the id as it was named.
    #[non_exhaustive]
    Unbound(std::borrow::Cow<'a, str>),
}

impl Locus<'_> {
    /// The id the store files the row under.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Hosted(id) => id,
            Self::Minted { id, .. } | Self::Unbound(id) => id,
        }
    }

    /// [`Self::id`], owned.
    #[must_use]
    pub fn into_id(self) -> String {
        match self {
            Self::Hosted(id) => id,
            Self::Minted { id, .. } | Self::Unbound(id) => id.into_owned(),
        }
    }

    /// The same filing, owning the id it borrowed.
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

    /// The hosted id a push names the row by, once its settlement answered one.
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
    /// Whether the rejected local after-image actually diverges and must remain inspectable.
    pub retain: bool,
}

/// All local state implied by one terminal hosted push verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSettlementWrite<'a> {
    pub mutation_id: &'a str,
    pub expected_commit_seq: i64,
    pub now_ms: i64,
    pub outcome: RemoteSettlementOutcome<'a>,
    /// How the push's answer resolved the record's rows, in the transaction that settles the
    /// mutation: a record answered and its mutation not, or the reverse, is never what a crash
    /// leaves.
    pub rows: Option<SettledRows>,
    /// The newest deployment timestamp the session had seen when it settled the mutation, at or
    /// past every `db.vars.commitTs` the rows it lands carry.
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
        /// The rows this mutation inserted that the deployment's run did not make: the device
        /// drops each in the settling transaction.
        dropped: Vec<RemoteRowTarget<'a>>,
        schedules: Vec<RemoteScheduleMap>,
        projections: Vec<AuthoritativeRow>,
        /// The revision the run made for each create and retain checkpoint: a revision this
        /// device wrote for a checkpoint the run made none or another for leaves the device.
        revisions: std::sync::Arc<[RemoteRevisionMap]>,
        /// The deployment's commit timestamp, the clock its rows carry: a page read before it
        /// never takes back what the push wrote.
        committed_at: Option<i64>,
    },
    Rejected {
        rejection: Rejection,
        schedules: Vec<String>,
        targets: Vec<RemoteRowTarget<'a>>,
        projections: Vec<AuthoritativeRow>,
    },
}

/// Why an append was refused by a bound it crossed rather than by the application's handler: the
/// one admission refusal the device and the deployment share (`ADMISSION_CODES`,
/// `packages/embedded/src/lib/refusal.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    LimitExceeded,
}

impl Refusal {
    /// The code the deployment and the device spell this refusal with.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::LimitExceeded => "limitExceeded",
        }
    }
}

/// Why the deployment settled a write without applying it: the closed code a rejected mutation
/// keeps durably, beside the `ConvexError` data its settlement carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Rejected,
    /// The field refused the append, by the admission law it names.
    Inadmissible(Refusal),
    /// The deployment had already settled and reclaimed it, so its outcome is not known here:
    /// the next pull carries the authoritative rows.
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

    /// Convex's refusal of the receipt that would keep `data` beside [`Self::Rejected`]'s code,
    /// measured as Convex measures a stored document holding the two (`error`, `data`): nested
    /// one level past `data`, and sized with `_creationTime` and the shortest hosted `_id`, which
    /// never refuses data the deployment's ledger, holding the same settlement deeper and larger
    /// to the same bounds, accepted.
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

    /// What the settled mutation keeps as its error: the code, and an inadmissible append's
    /// refusal after a colon, so a same-id retry answers the refusal too.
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
    /// Whether the rows the device wrote keep a revision of what it showed.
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

    /// Whether the plain hash covers the field `name`: not the id, the creation time or a
    /// collaborative field.
    pub(crate) fn kept(name: &str, collaborative: &[&str]) -> bool {
        name != "_id" && name != "_creationTime" && !collaborative.contains(&name)
    }

    /// [`Self::plain`] of a row read off its encoding.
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

    /// The record with `row` in place of its own, every other field copied.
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

    /// The deployment time a projection of this row carries: the row's own, else the existing
    /// head's, else zero.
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
