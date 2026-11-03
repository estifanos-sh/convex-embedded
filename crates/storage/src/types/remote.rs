use crate::keyspace::record::{Record, Values};
use crate::StorageError;
use rustc_hash::FxHashSet;
use std::cmp::Ordering;

use super::mutation::{CommitResult, Digest};

/// Durable remote work retained by the local store.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RemotePending {
    pub mutations: usize,
    /// One while a record its push answered merged awaits its entries through the feed, which
    /// holds the replica's next batch (docs/spec/sync/push.yaml, Serial), else none.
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
    /// The row as the deployment holds it, its id and creation time among its fields.
    pub row: Option<value::Value>,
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
    /// Where each collaborative value goes in the skeleton.
    pub fields: Vec<ResultField>,
    /// The subscription of the page whose part this is, when that page answered rows: the part
    /// holds the page's members, which the store holds once, as the page's membership, and the
    /// part only whether it holds them, so a part read back names none.
    pub page: Option<String>,
    /// A digest of the skeleton and the rows it splices in.
    pub skeleton_hash: Digest,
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

/// One collaborative value a retained result names by reference
/// (docs/spec/fields/feeds.yaml, References): at `path` in its skeleton goes the value at `at` in
/// `field` at `seq`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultField {
    pub path: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub seq: u64,
    pub at: String,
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
        fields: Vec<ResultField>,
        page: Option<String>,
    ) -> Self {
        let skeleton_hash = Self::digest(&skeleton, &rows, &fields);
        Self {
            key,
            position,
            skeleton,
            rows,
            fields,
            page,
            skeleton_hash,
        }
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn pending(key: String, position: String) -> Self {
        Self::new(
            key,
            position,
            value::Value::Null,
            Vec::new(),
            Vec::new(),
            None,
        )
    }

    #[inline(never)]
    fn digest(skeleton: &value::Value, rows: &[ResultRow], fields: &[ResultField]) -> Digest {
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
        for field in fields {
            for text in [
                &field.path,
                &field.table,
                &field.row_id,
                &field.field,
                &field.at,
            ] {
                hash.bytes(text.as_bytes());
            }
            hash.fixed(&field.seq.to_be_bytes());
        }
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
        record = record
            .flag(self.page.is_some())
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
        record = record.count(self.fields.len());
        let (mut path, mut table) = ("", "");
        for field in &self.fields {
            record = record
                .text_after(path, &field.path)
                .text_after(table, &field.table)
                .text(&field.row_id)
                .text(&field.field)
                .int(i64::try_from(field.seq).unwrap_or(i64::MAX))
                .text(&field.at);
            (path, table) = (&field.path, &field.table);
        }
        record.bytes(&self.skeleton_hash)
    }

    /// Whether the part stored as `bytes` holds its page's members, read from its first byte.
    pub(crate) fn holds(bytes: &[u8]) -> Result<bool, StorageError> {
        Values::new(bytes).flag()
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
            for field in part.fields {
                if let Some(path) = Self::shifted(&field.path, offset) {
                    first.fields.push(ResultField { path, ..field });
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
            fields: first.fields,
            page: None,
            skeleton_hash: hash.finish(),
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
        let count = values.count()?;
        let mut fields: Vec<ResultField> = Vec::with_capacity(count);
        for _ in 0..count {
            let (path, table) = fields.last().map_or(("", ""), |field| {
                (field.path.as_str(), field.table.as_str())
            });
            fields.push(ResultField {
                path: values.text_after(path)?,
                table: values.text_after(table)?,
                row_id: values.text()?,
                field: values.text()?,
                seq: u64::try_from(values.int()?).map_err(|_| StorageError::Decode {
                    expected: "a field's seq",
                    index: 0,
                    got: "a negative number".to_owned(),
                })?,
                at: values.text()?,
            });
        }
        let entry = Self {
            key,
            position,
            skeleton,
            rows,
            fields,
            page: None,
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
/// (docs/spec/fields/feeds.yaml, Durable; docs/spec/fields/disclosure.yaml, Absent for `lazy`),
/// the hosted files it names, and its fingerprint where it discloses a field
/// (docs/spec/sync/pages.yaml, Moved). A row the write does not carry keeps what it held.
#[derive(Debug, Clone, PartialEq)]
pub struct Holding {
    pub member: RemoteMember,
    pub fields: Vec<String>,
    pub lazy: Vec<String>,
    pub files: Vec<String>,
    pub fingerprint: Option<Fingerprint>,
}

/// docs/spec/sync/pages.yaml, Moved
#[derive(Debug, Clone, PartialEq)]
pub struct Fingerprint {
    pub print: [u8; 8],
    digested: value::Value,
}

impl Fingerprint {
    #[must_use]
    pub fn new(table: &str, id: &str, digested: value::Object) -> Self {
        let mut digested = value::Value::Object(digested);
        let print = Self::digest(table, id, &mut digested);
        Self { print, digested }
    }

    #[inline(never)]
    fn digest(table: &str, id: &str, digested: &mut value::Value) -> [u8; 8] {
        if let value::Value::Object(object) = digested {
            object.insert("rowId", value::Value::String(id.to_owned()));
            object.insert("table", value::Value::String(table.to_owned()));
        }
        let mut member = value::Hasher::new(value::Domain::MEMBER);
        member.value(digested);
        if let value::Value::Object(object) = digested {
            object.remove("rowId");
            object.remove("table");
        }
        let mut print = [0; 8];
        print.copy_from_slice(&member.finish()[..8]);
        print
    }

    /// docs/spec/sync/pages.yaml, Moved
    #[must_use]
    pub fn moved(
        &self,
        table: &str,
        id: &str,
        field: &str,
        (from, to): (u64, u64),
    ) -> Option<Self> {
        let value::Value::Object(mut digested) = self.digested.clone() else {
            return None;
        };
        let Some(value::Value::Array(merge)) = digested.get_mut("merge") else {
            return None;
        };
        let held = merge.iter_mut().find_map(|manifest| match manifest {
            value::Value::Object(manifest)
                if manifest.get("field").and_then(value::Value::as_str) == Some(field) =>
            {
                manifest.get_mut("seq")
            }
            _ => None,
        })?;
        let typed = |seq: u64| match held {
            value::Value::Float64(_) => Self::float(seq).map(value::Value::Float64),
            value::Value::Int64(_) => i64::try_from(seq).ok().map(value::Value::Int64),
            _ => None,
        };
        let moved = typed(to)?;
        if from == to || *held != typed(from)? {
            return None;
        }
        *held = moved;
        Some(Self::new(table, id, digested))
    }

    /// `seq` as the double the wire carries it as, where one holds it exactly.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the round trip keeps only a double that holds the seq exactly"
    )]
    fn float(seq: u64) -> Option<f64> {
        let float = seq as f64;
        (float as u64 == seq).then_some(float)
    }

    pub(crate) fn record(&self, record: Record) -> Record {
        record.opt_bytes(Some(&self.print)).value(&self.digested)
    }

    pub(crate) fn decode(values: &mut Values<'_>) -> Result<Option<Self>, StorageError> {
        let Some(print) = values.opt_bytes()? else {
            return Ok(None);
        };
        let print = print.try_into().map_err(|_| unprinted())?;
        let digested = values.value()?;
        if !matches!(digested, value::Value::Object(_)) {
            return Err(unprinted());
        }
        Ok(Some(Self { print, digested }))
    }
}

#[cold]
#[inline(never)]
fn unprinted() -> StorageError {
    StorageError::IncompatibleStore("a held row's fingerprint is not one".to_owned())
}

/// docs/spec/sync/pages.yaml, Moved
pub(crate) type Movable<'a> = &'a dyn Fn(&str, [u8; 8]) -> bool;

/// docs/spec/sync/pages.yaml, Moved
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reprint {
    pub subscription: String,
    pub from: [u8; 8],
    pub to: [u8; 8],
}

/// One indivisible page write: its projections, its membership and its retained result commit
/// together or not at all.
#[derive(Debug, Clone, PartialEq)]
pub struct RemotePageWrite {
    pub subscription: String,
    pub members: Membership,
    pub projections: Vec<AuthoritativeRow>,
    /// What the page holds under each row it carries.
    pub holdings: Vec<Holding>,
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
    /// The row-sync era the deployment opened the page at.
    pub era: i64,
    /// The retained result the page's query answers into, which leaves with the query's last
    /// page when the query leaves the scope, even one it left while no driver ran.
    pub result_key: String,
    /// docs/spec/sync/pages.yaml, Fingerprint: each row the page holds, by fingerprint.
    pub prints: std::sync::Arc<[RemotePrint]>,
    /// The digest of the page's part as the store holds it; None while another page's write
    /// lands it.
    pub part: Option<String>,
    /// docs/spec/sync/pages.yaml, Owed
    pub owed: bool,
    pub seam: Option<value::Value>,
    /// docs/spec/sync/pages.yaml, Held: the app dropped the page and the lane has yet to let it go.
    pub closing: bool,
}

impl RemoteHeldPage {
    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn pending(&self) -> Self {
        Self {
            answered: false,
            cursor: None,
            last: None,
            prints: std::sync::Arc::from([]),
            part: None,
            owed: false,
            ..self.clone()
        }
    }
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
    pub(crate) opened_by: [u8; 16],
    pub(crate) ready_to_repull: bool,
}

impl RemotePageAttempt {
    pub(crate) fn decode(&self) -> Result<(), StorageError> {
        if self.subscription.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "remote page attempt subscription must not be empty".to_owned(),
            ));
        }
        RemotePageReceipt::decode_id(&self.page_id)?;
        if self.opened_by == [0; 16] {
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
    /// docs/spec/storage/ids.md, Unnamed
    pub named: Vec<String>,
}

/// A server re-root: a local edit lost a compare-and-swap and was archived instead of destroyed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedRevision {
    pub table: String,
    pub local_document_id: String,
    pub archived_rev_id: String,
}

#[derive(Debug, Clone, PartialEq)]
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
}

/// One hosted/local document-ID binding accepted with an applied push verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIdMapping {
    pub table: String,
    pub server_document_id: String,
    pub local_document_id: String,
}

/// One local/hosted schedule-ID binding accepted with an applied push verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteScheduleMapping {
    pub local_id: String,
    pub server_id: String,
}

/// The revision a deployment's run made for one create or retain checkpoint of a push, by the
/// checkpoint's ordinal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRevisionMapping {
    pub ordinal: usize,
    pub rev_id: String,
}

/// The row an id names, as the id view resolves it (docs/spec/storage/ids.md, Reached): the id
/// the store files it under, and what a push names it by. A minted id whose settlement filed its
/// row under its hosted id resolves through its lineage to that hosted id. Only the id view
/// builds one, so a lookup handed a `Filing` reads the row where it is filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filing<'a> {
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

impl Filing<'_> {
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
    pub fn into_owned(self) -> Filing<'static> {
        match self {
            Self::Hosted(id) => Filing::Hosted(id),
            Self::Minted { id, hosted } => Filing::Minted {
                id: std::borrow::Cow::Owned(id.into_owned()),
                hosted,
            },
            Self::Unbound(id) => Filing::Unbound(std::borrow::Cow::Owned(id.into_owned())),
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
pub struct RemoteRowTarget {
    pub table: String,
    pub local_document_id: String,
    /// Whether the rejected local after-image actually diverges and must remain inspectable.
    pub retain: bool,
}

/// All local state implied by one terminal hosted push verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSettlementWrite {
    pub mutation_id: String,
    pub expected_commit_seq: i64,
    pub now_ms: i64,
    pub outcome: RemoteSettlementOutcome,
    /// The push's answer for the mutation's record, which settles its collaborative writes in
    /// the transaction that settles the mutation: a record answered and its mutation not, or
    /// the reverse, is never what a crash leaves.
    pub record: Option<sequence::Answer>,
    /// Where each field a Head'ed record's run queued a Head entry in beyond those it writes is
    /// filed (table, row, field), of those the device follows: the record waits in each for that
    /// entry.
    pub heads: Vec<(String, String, String)>,
    /// The `fieldRef` of each other such field, whose Head entry the device's receipt waits for.
    pub awaited: Vec<String>,
    /// The newest deployment timestamp the session had seen when it settled the mutation, at or
    /// past every `db.vars.commitTs` the rows it lands carry.
    pub observed: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteSettlementOutcome {
    Applied {
        ids: Vec<RemoteIdMapping>,
        /// The rows this mutation inserted that the deployment's run did not make: the device
        /// drops each in the settling transaction.
        dropped: Vec<RemoteRowTarget>,
        schedules: Vec<RemoteScheduleMapping>,
        projections: Vec<AuthoritativeRow>,
        /// The revision the run made for each create and retain checkpoint: a revision this
        /// device wrote for a checkpoint the run made none or another for leaves the device.
        revisions: std::sync::Arc<[RemoteRevisionMapping]>,
        /// The deployment's commit timestamp, the clock its rows carry: a page read before it
        /// never takes back what the push wrote.
        committed_at: Option<i64>,
    },
    Rejected {
        rejection: Rejection,
        schedules: Vec<String>,
        targets: Vec<RemoteRowTarget>,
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
        super::DocumentSize::refusal(super::DocumentSize::sized(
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
    pub fields: Vec<(String, String)>,
    pub awaited: Vec<(String, String, String)>,
}

pub(crate) enum RecordOrder {
    Adopt,
    Known,
    Stale,
}

impl AuthoritativeRow {
    /// The record with `row` in place of its own, every other field copied.
    #[must_use]
    pub(crate) fn with_row(&self, row: Option<value::Value>) -> Self {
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
