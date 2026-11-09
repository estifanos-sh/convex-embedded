//! What one transaction has read, written and scheduled, counted as convex-backend counts it and
//! refused where it refuses (docs/spec/runtime/meta.yaml, Members). A row is charged as an index
//! yields it, before any filter; a `get`, and each row a search returns, reads one point of its
//! table's id index; an index read files the keys it walked, and the index ranges counted are the
//! disjoint spans those leave per index; a write counts once whatever it rewrites, at its new
//! document's size; a scheduled function at its arguments' size. A local function's transaction
//! never reaches Convex, so its meter counts and refuses nothing past what its own nested calls'
//! `transactionLimits` ask (docs/spec/runtime/limits/local.yaml, Metered). A replicated mutation's
//! run of a record it will push is held, besides, to what the deployment's replay of the record
//! would spend: its handler's own work and the replay's beyond it ([`Replay`]), within what the
//! push leaves the record, so a record the replay would carry past a limit is refused here first.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::Checkpoint;
use storage::{ColValue, RunMerged, StorageError};
use value::{Limits, Minted, Value};

/// A metric Convex limits one transaction by, in the order it checks them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Metric {
    DocumentsRead,
    BytesRead,
    DatabaseQueries,
    DocumentsWritten,
    BytesWritten,
    FunctionsScheduled,
    ScheduledFunctionArgsBytes,
    FilesWritten,
    FileWriteBytes,
    FilesRead,
    FileReadBytes,
}

/// How many metrics Convex limits a transaction by.
pub(crate) const COUNT: usize = 11;

pub(crate) const METRICS: [Metric; COUNT] = [
    Metric::DocumentsRead,
    Metric::BytesRead,
    Metric::DatabaseQueries,
    Metric::DocumentsWritten,
    Metric::BytesWritten,
    Metric::FunctionsScheduled,
    Metric::ScheduledFunctionArgsBytes,
    Metric::FilesWritten,
    Metric::FileWriteBytes,
    Metric::FilesRead,
    Metric::FileReadBytes,
];

/// Where a component's functions are named: a call of one the deployment runs in the component.
const COMPONENT: &str = "_component/";

const OVER_LIMIT_HELP: &str = "Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

impl Metric {
    const fn at(self) -> usize {
        self as usize
    }

    const fn limit(self) -> u64 {
        (match self {
            Self::DocumentsRead => Limits::DOCUMENTS_READ,
            Self::BytesRead => Limits::BYTES_READ,
            Self::DatabaseQueries => Limits::INDEX_RANGES,
            Self::DocumentsWritten => Limits::DOCUMENTS_WRITTEN,
            Self::BytesWritten => Limits::BYTES_WRITTEN,
            Self::FunctionsScheduled => Limits::FUNCTIONS_SCHEDULED,
            Self::ScheduledFunctionArgsBytes => Limits::SCHEDULED_ARGUMENT_BYTES,
            Self::FilesWritten => Limits::FILES_WRITTEN,
            Self::FileWriteBytes => Limits::FILE_WRITE_BYTES,
            Self::FilesRead => Limits::FILES_READ,
            Self::FileReadBytes => Limits::FILE_READ_BYTES,
        }) as u64
    }

    /// The name `ctx.meta.getTransactionMetrics` reports the metric by.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::DocumentsRead => "documentsRead",
            Self::BytesRead => "bytesRead",
            Self::DatabaseQueries => "databaseQueries",
            Self::DocumentsWritten => "documentsWritten",
            Self::BytesWritten => "bytesWritten",
            Self::FunctionsScheduled => "functionsScheduled",
            Self::ScheduledFunctionArgsBytes => "scheduledFunctionArgsBytes",
            Self::FilesWritten => "filesWritten",
            Self::FileWriteBytes => "fileWriteBytes",
            Self::FilesRead => "filesRead",
            Self::FileReadBytes => "fileReadBytes",
        }
    }

    /// Convex's text refusing a transaction past `limit` of the metric.
    fn text(self, limit: u64) -> String {
        match self {
            Self::DocumentsRead => {
                format!("Too many documents read in a single function execution (limit: {limit}). {OVER_LIMIT_HELP}")
            }
            Self::DatabaseQueries => {
                format!("Too many reads in a single function execution (limit: {limit}). {OVER_LIMIT_HELP}")
            }
            Self::BytesRead => format!(
                "Too many bytes read in a single function execution (limit: {limit} bytes). {OVER_LIMIT_HELP}"
            ),
            Self::DocumentsWritten => {
                format!("Too many writes in a single function execution (limit: {limit})")
            }
            Self::BytesWritten => format!(
                "Too many bytes written in a single function execution (limit: {})",
                bytes(limit)
            ),
            Self::FunctionsScheduled => {
                format!("Too many functions scheduled by this mutation (limit: {limit})")
            }
            Self::ScheduledFunctionArgsBytes => format!(
                "Too large total size of the arguments of scheduled functions from this mutation (limit: {limit} bytes)"
            ),
            Self::FilesWritten => {
                format!("Too many files stored by this mutation (limit: {limit})")
            }
            Self::FileWriteBytes => format!(
                "Too large total size of the files stored by this mutation (limit: {limit} bytes)"
            ),
            Self::FilesRead => format!("Too many files read by this mutation (limit: {limit})"),
            Self::FileReadBytes => format!(
                "Too large total size of the files read by this mutation (limit: {limit} bytes)"
            ),
        }
    }
}

/// convex-backend `common/src/fmt.rs` `format_bytes`.
fn bytes(count: u64) -> String {
    const UNITS: [(u64, &str); 6] = [
        (1 << 30, "GiB"),
        (1_000_000_000, "GB"),
        (1 << 20, "MiB"),
        (1_000_000, "MB"),
        (1 << 10, "KiB"),
        (1_000, "KB"),
    ];
    if count == 0 {
        return "0 bytes".to_owned();
    }
    for (unit, name) in UNITS {
        if count < unit {
            continue;
        }
        if count.is_multiple_of(unit) {
            return format!("{} {name}", count / unit);
        }
        if (count * 10).is_multiple_of(unit) {
            return format!("{}.{} {name}", count / unit, (count * 10 / unit) % 10);
        }
    }
    format!("{count} bytes")
}

#[cold]
#[inline(never)]
fn refuse(metric: Metric, limit: u64) -> StorageError {
    StorageError::Exceeded(metric.text(limit))
}

/// convex-backend `udf/src/helpers.rs`: a call of `name` whose arguments measure `bytes`.
#[cold]
#[inline(never)]
fn too_large(name: &str, bytes: usize) -> StorageError {
    StorageError::Exceeded(format!(
        "Arguments for {name} are too large (actual: {}, limit: {})",
        super::sized(bytes),
        super::sized(Limits::FUNCTION_ARGUMENT_BYTES)
    ))
}

const fn field(name: &str, value: usize) -> usize {
    name.len() + 1 + value
}

const fn string(len: usize) -> usize {
    2 + len
}

/// `server/batch.ts`, `checkpointValidator`.
fn carried(checkpoint: &Checkpoint) -> usize {
    2 + field("ordinal", 9)
        + field("insert", 9)
        + field("operation", string(checkpoint.operation.len()))
        + field("table", string(checkpoint.table.len()))
        + field("rowId", string(checkpoint.row_id.len()))
        + checkpoint
            .revision
            .as_ref()
            .map_or(0, |revision| field("revision", revision.size()))
}

/// `component/uploads.ts`, `carriedValidator`, its storage id counted as empty.
const FILE: usize =
    2 + field("storageId", string(0)) + field("sha256", string(44)) + field("size", 9);

/// One end of a range over index keys: a key prefix and the side of every key extending it that
/// the end stands on. The empty prefix stands before every key (`-1`), or after them all (`1`).
#[derive(Clone, Debug)]
pub(crate) struct End {
    pub(crate) key: Vec<ColValue>,
    pub(crate) side: i8,
}

/// A range of index keys: an absent end is unbounded.
#[derive(Clone, Debug, Default)]
pub(crate) struct Interval {
    pub(crate) lower: Option<End>,
    pub(crate) upper: Option<End>,
}

impl PartialEq for End {
    fn eq(&self, other: &Self) -> bool {
        self.order(other) == Ordering::Equal
    }
}

impl Eq for End {}

impl PartialOrd for End {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for End {
    fn cmp(&self, other: &Self) -> Ordering {
        self.order(other)
    }
}

impl End {
    const FIRST: Self = Self {
        key: Vec::new(),
        side: -1,
    };
    const LAST: Self = Self {
        key: Vec::new(),
        side: 1,
    };

    fn order(&self, other: &Self) -> Ordering {
        for (a, b) in self.key.iter().zip(&other.key) {
            let ordered = a.compare(b);
            if ordered != Ordering::Equal {
                return ordered;
            }
        }
        match self.key.len().cmp(&other.key.len()) {
            Ordering::Less => self.side.cmp(&0),
            Ordering::Greater => 0.cmp(&other.side),
            Ordering::Equal => self.side.cmp(&other.side),
        }
    }
}

/// What a transaction may still read and write, in bytes.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub(crate) read: usize,
    pub(crate) written: usize,
}

/// The metrics a nested mutation's rollback restores: its writes, schedules and files stored.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    written: [u64; 6],
    widened: usize,
    files: usize,
    checkpoints: usize,
}

/// The values a join holds, by table and row: each field's Convex JSON at its longest.
type Held = FxHashMap<String, FxHashMap<String, FxHashMap<Arc<str>, usize>>>;

/// The collaborative fields of rows, by table and row.
type Seen = FxHashMap<String, FxHashMap<String, FxHashSet<Arc<str>>>>;

/// The entry of `map` under `key`, made when it holds none: a key is allocated only on the miss.
fn slot<'a, V: Default>(
    map: &'a mut FxHashMap<String, V>,
    key: &str,
) -> Result<&'a mut V, StorageError> {
    if !map.contains_key(key) {
        map.insert(key.to_owned(), V::default());
    }
    map.get_mut(key).ok_or_else(missing)
}

#[cold]
#[inline(never)]
fn missing() -> StorageError {
    StorageError::Invariant("a meter entry made a moment ago is gone".to_owned())
}

/// What one `joinParts` document holds of a value's JSON: half a document (`component/joins.ts`).
const PART: usize = Limits::DOCUMENT_BYTES / 2;

/// The `joinParts` documents a value's JSON `bytes` long takes.
fn parts(bytes: usize) -> usize {
    bytes.div_ceil(PART).max(1)
}

/// The deployment's replay of a record (`server/mutation.ts` `replay`) beyond what its handler's
/// reads and writes count, as `LIMITS` bounds each part (`contract/limits.ts`): what the push holds
/// back, once; each insert's lineage rows, its reading again, and the `mints` pages its ids reach;
/// each stored row a write reads again; each
/// collaborative field written, its view, its fold and the sequencer's wake at the first; each row
/// with collaborative fields read or deleted, and each field of a deleted one detached; and each
/// nested call, its function's load once, a call of the component's, and a mutation's `flush`,
/// `heads`, `values`, `drain` and `leave` of the run's join (docs/spec/mutations/nested.yaml,
/// Join), a nested call's value read once more, and each revision call's take from the join. None
/// of it is rolled back with a nested call's writes, but for what a call carries
/// (docs/spec/runtime/limits/transactions.yaml, Carried).
#[derive(Default)]
struct Replay {
    loaded: FxHashSet<String>,
    joined: bool,
    handed: bool,
    pages: FxHashSet<(String, u64, u64)>,
    fields: Seen,
    /// The rows the run read since it last called or left an application function, and the rows it
    /// inserted.
    viewed: FxHashMap<String, FxHashSet<String>>,
    minted: FxHashMap<String, FxHashSet<String>>,
    /// How many fields `fields` holds, and what the push holds back to fold them.
    placed: usize,
    born: usize,
    /// What the run made since its join last took it up: rows, effects, and values by field.
    rows: usize,
    effects: usize,
    flushes: bool,
    values: Held,
    held: Held,
    carried: Option<(usize, String)>,
    files: usize,
    checkpoints: usize,
    widened: usize,
}

pub(crate) struct Meter {
    used: [u64; COUNT],
    limits: [u64; COUNT],
    limited: bool,
    points: FxHashMap<String, FxHashSet<String>>,
    spans: FxHashMap<String, FxHashMap<String, BTreeMap<End, End>>>,
    replay: Option<Replay>,
    /// What the replay is predicted to spend beyond `used`, held to Convex's own limits whatever
    /// a nested call narrowed `limits` to.
    predicted: [u64; COUNT],
    /// The run is a page's, held to its limits ([`Self::pages`]).
    page: bool,
    /// The documents and bytes a page's paginated read yielded, which count toward Convex's limits
    /// alone.
    paged: [u64; 2],
}

impl Meter {
    /// A meter held to Convex's limits when `limited`, else to none.
    pub(crate) fn new(limited: bool) -> Self {
        let mut limits = [u64::MAX; COUNT];
        if limited {
            for metric in METRICS {
                limits[metric.at()] = metric.limit();
            }
        }
        Self {
            used: [0; COUNT],
            limits,
            limited,
            points: FxHashMap::default(),
            spans: FxHashMap::default(),
            replay: None,
            predicted: [0; COUNT],
            page: false,
            paged: [0; 2],
        }
    }

    /// Holds a replicated query's run to what the deployment's run of its page may read
    /// (`server/query.ts`, `PAGE_LIMITS`), so a query the deployment refuses `limitExceeded` is
    /// refused here too (docs/spec/runtime/limits/transactions.yaml, Query). Its paginated read is
    /// the exception: the deployment reads its rows as pieces of the page, each a run of its own
    /// ([`Self::paged`]).
    pub(crate) fn pages(&mut self) {
        for (metric, limit) in [
            (Metric::DocumentsRead, Limits::PAGE_DOCUMENTS_READ),
            (Metric::BytesRead, Limits::PAGE_BYTES_READ),
            (Metric::DatabaseQueries, Limits::PAGE_INDEX_RANGES),
        ] {
            let held = &mut self.limits[metric.at()];
            *held = (*held).min(limit as u64);
        }
        self.page = true;
    }

    /// Holds the run to its record's replay from here on, starting with what the push holds back
    /// for the record and what the replay spends once: the loads of the run's own call and of its
    /// enqueue, and a call's load, held to the end, since every call, the deployment's after the
    /// handler among them, starts only with it free
    /// (docs/spec/runtime/limits/transactions.yaml, Guarded).
    pub(crate) fn replays(&mut self) {
        self.replay = Some(Replay::default());
        for (metric, held) in [
            (
                Metric::DocumentsRead,
                Limits::SETTLE_DOCUMENTS_READ + Limits::REPLAY_DOCUMENTS_READ,
            ),
            (
                Metric::BytesRead,
                Limits::SETTLE_BYTES_READ + Limits::REPLAY_BYTES_READ,
            ),
            (
                Metric::DatabaseQueries,
                Limits::SETTLE_INDEX_RANGES
                    + Limits::REPLAY_INDEX_RANGES
                    + 2 * Limits::LOAD_INDEX_RANGES
                    + Limits::CALL_INDEX_RANGES,
            ),
            (Metric::DocumentsWritten, Limits::REPLAY_DOCUMENTS_WRITTEN),
            (Metric::BytesWritten, Limits::REPLAY_BYTES_WRITTEN),
        ] {
            self.predicted[metric.at()] = held as u64;
        }
    }

    /// Adds `cost` to what the replay is predicted to spend, then refuses at the first metric it
    /// carries past Convex's limit.
    fn predict(&mut self, cost: &[(Metric, usize)]) -> Result<(), StorageError> {
        for &(metric, added) in cost {
            let predicted = &mut self.predicted[metric.at()];
            *predicted = predicted.saturating_add(added as u64);
        }
        for &(metric, _) in cost {
            self.check(metric)?;
        }
        Ok(())
    }

    /// Adds a cost by metric, as [`Self::predict`] does.
    fn predict_all(&mut self, cost: [usize; COUNT]) -> Result<(), StorageError> {
        self.predict(&METRICS.map(|metric| (metric, cost[metric.at()])))
    }

    /// A row the run writes, which its join carries.
    fn wrote(&mut self) {
        if let Some(replay) = &mut self.replay {
            replay.rows += 1;
        }
    }

    /// An insert of `id`, a row `size` bytes long, into `table`: its lineage rows, its reading
    /// again, and the `mints` page of its counter when no earlier insert reached it.
    pub(crate) fn inserted(
        &mut self,
        table: &str,
        id: &str,
        size: usize,
    ) -> Result<(), StorageError> {
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        if table.starts_with('_') {
            return Ok(());
        }
        slot(&mut replay.minted, table)?.insert(id.to_owned());
        let (prefix, counter) = Minted::decode(id).map_or((0, 0), |minted| {
            let [prefix, counter] = [&minted.bits[..8], &minted.bits[8..]]
                .map(|half| u64::from_be_bytes(half.try_into().unwrap_or_default()));
            (prefix, counter)
        });
        let reached =
            replay
                .pages
                .insert((table.to_owned(), prefix, counter / Limits::MINT_PAGE as u64));
        self.wrote();
        self.predict(&[
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, size),
            (Metric::DatabaseQueries, 1),
            (Metric::DocumentsWritten, 2),
            (
                Metric::BytesWritten,
                Limits::INSERT_BYTES_WRITTEN + 4 * table.len(),
            ),
        ])?;
        if !reached {
            return Ok(());
        }
        let page = Limits::MINT_BYTES + 2 * table.len();
        self.predict(&[
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, page),
            (Metric::DatabaseQueries, 1),
            (Metric::DocumentsWritten, 1),
            (Metric::BytesWritten, page),
        ])
    }

    /// A patch or replace of a row `read` bytes long, which the replay reads again, setting the
    /// collaborative fields of `merged` to values of their JSON's lengths.
    pub(crate) fn rewritten(
        &mut self,
        table: &str,
        id: &str,
        read: usize,
        merged: &[RunMerged],
    ) -> Result<(), StorageError> {
        if self.replay.is_none() || table.starts_with('_') {
            return Ok(());
        }
        self.wrote();
        self.predict(&[(Metric::DocumentsRead, 1), (Metric::BytesRead, read)])?;
        self.merged(table, id, merged)
    }

    /// The collaborative fields of `merged` set, each to a value of its JSON's length: its record
    /// and queue rows, its `B` and its view and its `joinFields` row once a record, what the push
    /// holds back to fold it, each by the lists and trees its kind declares, and the value a join's
    /// next flush carries. A record of more fields than a push
    /// starts one of (`server/push.ts`, its reserve and `Meter.record`) is refused.
    pub(crate) fn merged(
        &mut self,
        table: &str,
        id: &str,
        merged: &[RunMerged],
    ) -> Result<(), StorageError> {
        for RunMerged {
            field,
            json,
            containers,
        } in merged
        {
            let Some(replay) = &mut self.replay else {
                return Ok(());
            };
            let values = slot(slot(&mut replay.values, table)?, id)?;
            match values.get_mut(&**field) {
                Some(longest) => *longest = (*longest).max(*json),
                None => {
                    values.insert(Arc::clone(field), *json);
                }
            }
            let seen = slot(slot(&mut replay.fields, table)?, id)?;
            if seen.contains(&**field) {
                continue;
            }
            seen.insert(Arc::clone(field));
            replay.placed += 1;
            let fields = replay.placed;
            let born = Limits::BORN_INDEX_RANGES + containers * Limits::BORN_CONTAINER_INDEX_RANGES;
            replay.born += born;
            let start = Limits::SETTLE_INDEX_RANGES
                + Limits::REPLAY_INDEX_RANGES
                + 3 * Limits::CALL_INDEX_RANGES
                + Limits::FOLD_INDEX_RANGES
                + fields * Limits::FIELD_INDEX_RANGES
                + replay.born;
            if start > Limits::INDEX_RANGES {
                let metric = Metric::DatabaseQueries;
                return Err(refuse(metric, metric.limit()));
            }
            self.base(1)?;
            self.predict(&[
                (Metric::DocumentsRead, Limits::FIELD_DOCUMENTS_READ),
                (Metric::BytesRead, Limits::FIELD_BYTES_READ),
                (
                    Metric::DatabaseQueries,
                    usize::from(fields == 1) * Limits::FOLD_INDEX_RANGES
                        + born
                        + Limits::VIEW_INDEX_RANGES
                        + containers * Limits::VIEW_CONTAINER_INDEX_RANGES,
                ),
                (Metric::DocumentsWritten, Limits::FIELD_DOCUMENTS_WRITTEN),
                (Metric::BytesWritten, Limits::FIELD_BYTES_WRITTEN),
                (Metric::FunctionsScheduled, usize::from(fields == 1)),
                (
                    Metric::ScheduledFunctionArgsBytes,
                    usize::from(fields == 1) * Limits::STEP_ARGUMENT_BYTES,
                ),
            ])?;
        }
        Ok(())
    }

    /// `count` fields of rows the run read or wrote, which a run of the join views once it is open.
    fn base(&mut self, count: usize) -> Result<(), StorageError> {
        let Some(replay) = &self.replay else {
            return Ok(());
        };
        if !replay.joined {
            return Ok(());
        }
        self.predict(&[
            (Metric::DocumentsRead, count),
            (Metric::BytesRead, count * Limits::JOIN_ROW_BYTES),
            (Metric::DatabaseQueries, count),
        ])
    }

    /// A delete of a row with `fields` collaborative fields: its lineage, read, and each field
    /// detached, whose reap the component schedules.
    pub(crate) fn deleted(&mut self, fields: usize) -> Result<(), StorageError> {
        if self.replay.is_none() {
            return Ok(());
        }
        self.wrote();
        if fields == 0 {
            return Ok(());
        }
        self.predict(&[
            (
                Metric::DocumentsRead,
                1 + fields * Limits::DETACH_DOCUMENTS_READ,
            ),
            (
                Metric::BytesRead,
                Limits::LINEAGE_BYTES_READ + fields * Limits::DETACH_BYTES_READ,
            ),
            (
                Metric::DatabaseQueries,
                2 + fields * Limits::DETACH_INDEX_RANGES,
            ),
            (
                Metric::DocumentsWritten,
                fields * Limits::DETACH_DOCUMENTS_WRITTEN,
            ),
            (Metric::BytesWritten, fields * Limits::DETACH_BYTES_WRITTEN),
            (Metric::FunctionsScheduled, fields),
            (
                Metric::ScheduledFunctionArgsBytes,
                fields * Limits::STEP_ARGUMENT_BYTES,
            ),
        ])
    }

    /// A row `id` of `table`, with `fields` collaborative fields, the run read: its lineage, its
    /// fields' bases, and once a join is open, the values the join holds of it, read back.
    pub(crate) fn collaborative(
        &mut self,
        table: &str,
        id: &str,
        fields: usize,
    ) -> Result<(), StorageError> {
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        if fields == 0 || !slot(&mut replay.viewed, table)?.insert(id.to_owned()) {
            return Ok(());
        }
        self.predict(&[
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, Limits::LINEAGE_BYTES_READ),
            (Metric::DatabaseQueries, 2),
        ])?;
        self.base(fields)?;
        let Some(replay) = &self.replay else {
            return Ok(());
        };
        if !replay.joined {
            return Ok(());
        }
        let held = replay.held.get(table).and_then(|rows| rows.get(id));
        let (count, bytes, documents) = held.map_or((0, 0, 0), |values| {
            values
                .values()
                .fold((0, 0, 0), |(count, bytes, documents), &json| {
                    (count + 1, bytes + json, documents + parts(json))
                })
        });
        self.predict(&[
            (Metric::DocumentsRead, count + documents),
            (Metric::BytesRead, count * Limits::JOIN_VALUE_BYTES + bytes),
            (Metric::DatabaseQueries, 1 + count),
        ])
    }

    /// The lineage lookup that names row `id` as every replica does, unless the run inserted it.
    pub(crate) fn addressed(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let Some(replay) = &self.replay else {
            return Ok(());
        };
        if replay.minted.get(table).is_some_and(|ids| ids.contains(id)) {
            return Ok(());
        }
        self.predict(&[(Metric::DatabaseQueries, Limits::ADDRESS_INDEX_RANGES)])
    }

    /// A revision call of row `id`: the lookup that addresses its revision, or for a row the run
    /// inserted, the place its take reads once the run handed its join the record.
    pub(crate) fn revised(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let Some(replay) = &self.replay else {
            return Ok(());
        };
        if !replay.minted.get(table).is_some_and(|ids| ids.contains(id)) {
            return self.addressed(table, id);
        }
        let place = usize::from(replay.handed);
        self.predict(&[(Metric::DatabaseQueries, place)])
    }

    /// An effect the run made, which its join carries: a function scheduled or an upload URL.
    pub(crate) fn effect(&mut self) {
        if let Some(replay) = &mut self.replay {
            replay.effects += 1;
        }
    }

    /// A nested call of `name`: the `takes` checkpoints it takes from the join once the run handed
    /// it, the modules it loads, once a function, since a call's reads of them merge with the
    /// last's; for a query of the component's, the call; for a mutation, its join's reads and writes, or the component's call in their
    /// place, the join's opening besides at the first, and the flush of what the calling run made
    /// since the last, a component call of its own once the join is open, its values' JSON when
    /// `nested`; and for one of the component's, the revision
    /// it names.
    pub(crate) fn called(
        &mut self,
        name: &str,
        mutation: bool,
        nested: bool,
        arguments: usize,
        takes: usize,
    ) -> Result<(), StorageError> {
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        let component = name.starts_with(COMPONENT);
        let carried = arguments.saturating_add(replay.files);
        if mutation && !component && carried > Limits::FUNCTION_ARGUMENT_BYTES {
            return Err(too_large(name, carried));
        }
        if replay.handed && takes > 0 {
            self.predict(&[
                (Metric::DocumentsRead, takes * Limits::TAKE_DOCUMENTS_READ),
                (
                    Metric::BytesRead,
                    takes * Limits::TAKE_DOCUMENTS_READ * Limits::JOIN_ROW_BYTES,
                ),
                (Metric::DatabaseQueries, takes * Limits::TAKE_INDEX_RANGES),
                (Metric::DocumentsWritten, takes),
            ])?;
        }
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        let load = if replay.loaded.insert(name.to_owned()) {
            Limits::LOAD_INDEX_RANGES
        } else {
            0
        };
        replay.handed |= mutation && !component;
        if !component {
            replay.viewed.clear();
        }
        if !mutation {
            let call = usize::from(component) * Limits::COMPONENT_INDEX_RANGES;
            return self.predict(&[(Metric::DatabaseQueries, load + call)]);
        }
        let opens = !replay.joined;
        replay.joined = true;
        let joins = if opens { 2 } else { 1 };
        let pending =
            replay.flushes || replay.rows > 0 || replay.effects > 0 || !replay.values.is_empty();
        let ranges = if component {
            Limits::COMPONENT_INDEX_RANGES
        } else {
            Limits::JOIN_INDEX_RANGES + usize::from(!opens && pending) * Limits::FLUSH_INDEX_RANGES
        };
        let component = usize::from(component);
        replay.effects += component;
        let mut cost = [0_usize; COUNT];
        for (metric, added) in [
            (
                Metric::DocumentsRead,
                joins * Limits::JOIN_DOCUMENTS_READ + component,
            ),
            (
                Metric::BytesRead,
                joins * Limits::JOIN_BYTES_READ + component * Limits::JOIN_ROW_BYTES,
            ),
            (Metric::DatabaseQueries, load + joins * ranges),
            (
                Metric::DocumentsWritten,
                joins * Limits::JOIN_DOCUMENTS_WRITTEN + component,
            ),
            (
                Metric::BytesWritten,
                joins * Limits::JOIN_BYTES_WRITTEN + component * Limits::JOIN_ROW_BYTES,
            ),
            (Metric::FunctionsScheduled, usize::from(opens)),
            (
                Metric::ScheduledFunctionArgsBytes,
                usize::from(opens) * Limits::STEP_ARGUMENT_BYTES,
            ),
        ] {
            cost[metric.at()] = added;
        }
        self.predict_all(cost)?;
        if let Some(replay) = &mut self.replay {
            replay.flushes = component != 0;
        }
        self.flush(nested)?;
        if component == 0 {
            self.carries(name, carried);
        }
        Ok(())
    }

    /// A nested mutation's return, which hands its join what it made. A call of the component's
    /// leaves its revision for the calling run's next flush.
    pub(crate) fn answered(&mut self, name: &str) -> Result<(), StorageError> {
        if let Some(replay) = &mut self.replay {
            replay.flushes &= name.starts_with(COMPONENT);
        }
        self.flush(true)
    }

    /// A nested call of `name` returned or threw: the caller views again what an application
    /// function's run of its own viewed.
    pub(crate) fn returned(&mut self, name: &str) {
        if let Some(replay) = &mut self.replay {
            if !name.starts_with(COMPONENT) {
                replay.viewed.clear();
            }
        }
    }

    /// The flush of what a run made since its join last took it up: each row, effect and value the
    /// join writes and the record's drain reads back, and, from a `nested` call, each value's JSON,
    /// which the record's run takes back from the join as it drains it; a value the join held
    /// before is read, and its parts deleted, first.
    fn flush(&mut self, nested: bool) -> Result<(), StorageError> {
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        if !replay.joined {
            return Ok(());
        }
        let rows = std::mem::take(&mut replay.rows);
        let effects = std::mem::take(&mut replay.effects);
        let mut cost = [0_usize; COUNT];
        let mut add = |metric: Metric, added: usize| {
            let at = &mut cost[metric.at()];
            *at = at.saturating_add(added);
        };
        let row = Limits::JOIN_ROW_BYTES;
        add(Metric::DatabaseQueries, rows);
        add(Metric::DocumentsRead, 2 * rows + effects);
        add(Metric::BytesRead, (2 * rows + effects) * row);
        add(Metric::DocumentsWritten, rows + effects);
        add(Metric::BytesWritten, (rows + effects) * row);
        let value = Limits::JOIN_VALUE_BYTES;
        for (table, rows) in std::mem::take(&mut replay.values) {
            let held_rows = replay.held.entry(table).or_default();
            for (id, fields) in rows {
                let held = held_rows.entry(id).or_default();
                for (field, json) in fields {
                    let before = held.insert(Arc::clone(&field), json);
                    let back = usize::from(nested);
                    add(Metric::DatabaseQueries, 1 + back);
                    add(Metric::DocumentsRead, 2 + back * parts(json));
                    add(Metric::BytesRead, 2 * value + back * json);
                    add(Metric::DocumentsWritten, 1 + parts(json));
                    add(Metric::BytesWritten, value + json);
                    if let Some(before) = before {
                        held.insert(field, before.max(json));
                        add(Metric::DatabaseQueries, 1);
                        add(Metric::DocumentsRead, parts(before));
                        add(Metric::BytesRead, before);
                        add(Metric::DocumentsWritten, parts(before));
                    }
                }
            }
        }
        self.predict_all(cost)
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    fn carries(&mut self, name: &str, carried: usize) {
        if let Some(replay) = &mut self.replay {
            if replay
                .carried
                .as_ref()
                .is_none_or(|(widest, _)| carried > *widest)
            {
                replay.carried = Some((carried, name.to_owned()));
            }
        }
    }

    /// The revision checkpoints the run named since the meter last counted them, and once the
    /// run handed its join the record, the revision each restore's take reads back.
    pub(crate) fn checkpoints(&mut self, named: &[Checkpoint]) -> Result<(), StorageError> {
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        let fresh = named.get(replay.checkpoints..).unwrap_or_default();
        let bytes = fresh.iter().map(carried).sum();
        let taken = if replay.handed {
            fresh
                .iter()
                .filter_map(|checkpoint| checkpoint.revision.as_ref())
                .map(Value::size)
                .sum()
        } else {
            0
        };
        replay.checkpoints = named.len();
        self.wider(bytes)?;
        self.predict(&[(Metric::BytesRead, taken)])
    }

    fn wider(&mut self, bytes: usize) -> Result<(), StorageError> {
        let Some(Replay {
            carried: Some((widest, name)),
            widened,
            ..
        }) = &mut self.replay
        else {
            return Ok(());
        };
        *widened = widened.saturating_add(bytes);
        *widest = widest.saturating_add(bytes);
        if *widest > Limits::FUNCTION_ARGUMENT_BYTES {
            return Err(too_large(name, *widest));
        }
        Ok(())
    }

    /// Whether the run is held to its record's replay besides.
    pub(crate) const fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    /// Whether the transaction is held to Convex's limits: a replicated function's.
    pub(crate) const fn limited(&self) -> bool {
        self.limited
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            written: [
                self.used[Metric::DocumentsWritten.at()],
                self.used[Metric::BytesWritten.at()],
                self.used[Metric::FunctionsScheduled.at()],
                self.used[Metric::ScheduledFunctionArgsBytes.at()],
                self.used[Metric::FilesWritten.at()],
                self.used[Metric::FileWriteBytes.at()],
            ],
            widened: self.replay.as_ref().map_or(0, |replay| replay.widened),
            files: self.replay.as_ref().map_or(0, |replay| replay.files),
            checkpoints: self.replay.as_ref().map_or(0, |replay| replay.checkpoints),
        }
    }

    pub(crate) fn rewind(&mut self, mark: Mark) {
        for (metric, used) in [
            Metric::DocumentsWritten,
            Metric::BytesWritten,
            Metric::FunctionsScheduled,
            Metric::ScheduledFunctionArgsBytes,
            Metric::FilesWritten,
            Metric::FileWriteBytes,
        ]
        .into_iter()
        .zip(mark.written)
        {
            self.used[metric.at()] = used;
        }
        if let Some(replay) = &mut self.replay {
            let rolled = replay.widened.saturating_sub(mark.widened);
            if let Some((widest, _)) = &mut replay.carried {
                *widest = widest.saturating_sub(rolled);
            }
            replay.widened = mark.widened;
            replay.files = mark.files;
            replay.checkpoints = mark.checkpoints;
            replay.viewed.clear();
        }
    }

    /// Spends `cost`, then refuses at the first metric past its limit.
    fn charge(&mut self, cost: &[(Metric, i64)]) -> Result<(), StorageError> {
        for &(metric, added) in cost {
            let used = &mut self.used[metric.at()];
            *used = used.saturating_add_signed(added);
        }
        for &(metric, _) in cost {
            self.check(metric)?;
        }
        Ok(())
    }

    fn check(&self, metric: Metric) -> Result<(), StorageError> {
        let (limit, used) = (self.limits[metric.at()], self.used[metric.at()]);
        if used > limit {
            return Err(refuse(metric, limit));
        }
        if self.replay.is_some()
            && used.saturating_add(self.predicted[metric.at()]) > metric.limit()
        {
            return Err(refuse(metric, metric.limit()));
        }
        Ok(())
    }

    /// What is left of `metric`: within the limit in force, and within Convex's beside what the
    /// replay is predicted to spend.
    fn left(&self, metric: Metric) -> u64 {
        let used = self.used[metric.at()];
        let left = self.limits[metric.at()].saturating_sub(used);
        if self.replay.is_none() {
            return left;
        }
        left.min(
            metric
                .limit()
                .saturating_sub(used.saturating_add(self.predicted[metric.at()])),
        )
    }

    /// Refuses, spending nothing, when `cost` would carry a metric past its limit.
    pub(crate) fn reserve(&self, cost: &[(Metric, u64)]) -> Result<(), StorageError> {
        for metric in METRICS {
            let added = cost
                .iter()
                .find(|(held, _)| *held == metric)
                .map_or(0, |(_, added)| *added);
            if added > self.left(metric) {
                let limit = self.limits[metric.at()];
                return Err(refuse(
                    metric,
                    if self.used[metric.at()].saturating_add(added) > limit {
                        limit
                    } else {
                        metric.limit()
                    },
                ));
            }
        }
        Ok(())
    }

    /// What the transaction may still read and write, in bytes.
    pub(crate) fn room(&self) -> Room {
        let left = |metric: Metric| {
            usize::try_from(self.left(metric))
                .unwrap_or(usize::MAX)
                .min(u32::MAX as usize)
        };
        Room {
            read: left(Metric::BytesRead),
            written: left(Metric::BytesWritten),
        }
    }

    /// What the transaction may still spend of each metric: the documents and bytes left to read.
    pub(crate) fn residual(&self) -> (usize, usize) {
        let left = |metric: Metric| usize::try_from(self.left(metric)).unwrap_or(usize::MAX);
        (left(Metric::DocumentsRead), left(Metric::BytesRead))
    }

    /// Runs a nested call under `budget`: each metric it names may grow by at most that much past
    /// what the transaction has spent, never past the limit in force. Answers the limits to
    /// restore with [`Self::restore`].
    pub(crate) fn within(&mut self, budget: &[(Metric, u64)]) -> [u64; COUNT] {
        let held = self.limits;
        for &(metric, amount) in budget {
            let narrowed = self.used[metric.at()].saturating_add(amount);
            self.limits[metric.at()] = narrowed.min(self.limits[metric.at()]);
        }
        held
    }

    pub(crate) fn restore(&mut self, limits: [u64; COUNT]) {
        self.limits = limits;
    }

    /// A row an index read of a user table yielded, before any filter tests it; `size` as Convex
    /// counts the document.
    pub(crate) fn read(&mut self, table: &str, size: usize) -> Result<(), StorageError> {
        if table.starts_with('_') {
            return Ok(());
        }
        self.rows(table, 1, size)
    }

    /// `rows` rows an index read yielded, before any filter, `size` their size in bytes.
    pub(crate) fn rows(
        &mut self,
        table: &str,
        rows: usize,
        size: usize,
    ) -> Result<(), StorageError> {
        if table.starts_with('_') {
            return Ok(());
        }
        self.charge(&[
            (
                Metric::DocumentsRead,
                i64::try_from(rows).unwrap_or(i64::MAX),
            ),
            (Metric::BytesRead, i64::try_from(size).unwrap_or(i64::MAX)),
        ])
    }

    /// `rows` rows a paginated read yielded, `size` their size in bytes: a page's count toward
    /// Convex's limits alone, any other run's as every read's do.
    pub(crate) fn paged(
        &mut self,
        table: &str,
        rows: usize,
        size: usize,
    ) -> Result<(), StorageError> {
        if !self.page {
            return self.rows(table, rows, size);
        }
        if table.starts_with('_') {
            return Ok(());
        }
        for (at, (metric, added)) in [(Metric::DocumentsRead, rows), (Metric::BytesRead, size)]
            .into_iter()
            .enumerate()
        {
            self.paged[at] = self.paged[at].saturating_add(added as u64);
            if self.used[metric.at()].saturating_add(self.paged[at]) > metric.limit() {
                return Err(refuse(metric, metric.limit()));
            }
        }
        Ok(())
    }

    /// The documents and bytes a paginated read may still yield: within Convex's limits beside
    /// what the run read for a page's, within the limits in force for any other run.
    pub(crate) fn paged_residual(&self) -> (usize, usize) {
        if !self.page {
            return self.residual();
        }
        let left = |metric: Metric, paged: u64| {
            usize::try_from(
                metric
                    .limit()
                    .saturating_sub(self.used[metric.at()].saturating_add(paged)),
            )
            .unwrap_or(usize::MAX)
        };
        (
            left(Metric::DocumentsRead, self.paged[0]),
            left(Metric::BytesRead, self.paged[1]),
        )
    }

    /// A point read of `id` in `table`: one read of its id index, charged once.
    pub(crate) fn point(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        if self.points.get(table).is_some_and(|ids| ids.contains(id)) {
            return Ok(());
        }
        slot(&mut self.points, table)?.insert(id.to_owned());
        self.charge(&[(Metric::DatabaseQueries, 1)])
    }

    /// Files the keys one read of `index` walked. The spans of an index stay sorted and disjoint,
    /// so filing one merges the spans it overlaps or touches.
    pub(crate) fn range(
        &mut self,
        table: &str,
        index: &str,
        interval: &Interval,
    ) -> Result<(), StorageError> {
        let spans = slot(slot(&mut self.spans, table)?, index)?;
        let mut lower = interval.lower.clone().unwrap_or(End::FIRST);
        let mut upper = interval.upper.clone().unwrap_or(End::LAST);
        let start = match spans.range(..=&lower).next_back() {
            Some((at, ends)) if ends.order(&lower) != Ordering::Less => at.clone(),
            _ => lower.clone(),
        };
        let absorbed: Vec<End> = spans
            .range(&start..)
            .take_while(|(at, _)| at.order(&upper) != Ordering::Greater)
            .map(|(at, _)| at.clone())
            .collect();
        let merged = i64::try_from(absorbed.len()).unwrap_or(i64::MAX);
        for at in absorbed {
            if let Some(ends) = spans.remove(&at) {
                if ends.order(&upper) == Ordering::Greater {
                    upper = ends;
                }
            }
            if at.order(&lower) == Ordering::Less {
                lower = at;
            }
        }
        spans.insert(lower, upper);
        self.charge(&[(Metric::DatabaseQueries, 1 - merged)])
    }

    /// One insert, patch, replace or delete, leaving a document `size` bytes long.
    pub(crate) fn write(&mut self, size: usize) -> Result<(), StorageError> {
        self.charge(&[
            (Metric::DocumentsWritten, 1),
            (
                Metric::BytesWritten,
                i64::try_from(size).unwrap_or(i64::MAX),
            ),
        ])
    }

    /// One scheduled function, refused before it counts, as Convex checks before it schedules.
    pub(crate) fn schedule(&mut self, args: &Value) -> Result<(), StorageError> {
        let size = args.size() + 2;
        self.reserve(&[
            (Metric::FunctionsScheduled, 1),
            (Metric::ScheduledFunctionArgsBytes, size as u64),
        ])?;
        self.charge(&[
            (Metric::FunctionsScheduled, 1),
            (
                Metric::ScheduledFunctionArgsBytes,
                i64::try_from(size).unwrap_or(i64::MAX),
            ),
        ])?;
        self.effect();
        Ok(())
    }

    /// A file the mutation stores, `size` bytes long, refused before it counts, as Convex checks
    /// before it stores; the deployment's replay reads the upload its device bound the file to.
    pub(crate) fn stored(&mut self, size: usize) -> Result<(), StorageError> {
        self.reserve(&[
            (Metric::FilesWritten, 1),
            (Metric::FileWriteBytes, size as u64),
        ])?;
        self.charge(&[
            (Metric::FilesWritten, 1),
            (
                Metric::FileWriteBytes,
                i64::try_from(size).unwrap_or(i64::MAX),
            ),
        ])?;
        let Some(replay) = &mut self.replay else {
            return Ok(());
        };
        replay.files = replay.files.saturating_add(FILE);
        self.wider(FILE)?;
        self.predict(&[
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, Limits::UPLOAD_BYTES_READ),
            (Metric::DatabaseQueries, 1),
        ])
    }

    /// A file the mutation reads, `size` bytes long, which it did not store: refused before it
    /// counts, as Convex checks before it downloads.
    pub(crate) fn fetched(&mut self, size: usize) -> Result<(), StorageError> {
        self.reserve(&[(Metric::FilesRead, 1), (Metric::FileReadBytes, size as u64)])?;
        self.charge(&[
            (Metric::FilesRead, 1),
            (
                Metric::FileReadBytes,
                i64::try_from(size).unwrap_or(i64::MAX),
            ),
        ])
    }

    /// The meter of a query a mutation runs on a stale snapshot (convex-backend
    /// `clone_for_snapshot_query`): the limits in force and the functions scheduled carry over,
    /// its reads and writes start from none, and nothing it reads is charged to the mutation.
    pub(crate) fn stale(&self) -> Self {
        let mut meter = Self::new(self.limited);
        meter.limits = self.limits;
        for metric in [
            Metric::FunctionsScheduled,
            Metric::ScheduledFunctionArgsBytes,
        ] {
            meter.used[metric.at()] = self.used[metric.at()];
        }
        meter
    }

    /// `ctx.meta.getTransactionMetrics()`: each metric's use and what is left of its limit, which
    /// is unbounded where none holds.
    pub(crate) fn metrics(&self) -> Value {
        let mut out = value::Object::new();
        let metric = |used: u64, limit: u64, left: u64| {
            let mut pair = value::Object::new();
            pair.insert("used", Value::Float64(used as f64));
            pair.insert(
                "remaining",
                Value::Float64(if limit == u64::MAX {
                    f64::INFINITY
                } else {
                    left as f64
                }),
            );
            Value::Object(pair)
        };
        for held in METRICS {
            out.insert(
                held.name(),
                metric(
                    self.used[held.at()],
                    self.limits[held.at()],
                    self.left(held),
                ),
            );
        }
        Value::Object(out)
    }
}
