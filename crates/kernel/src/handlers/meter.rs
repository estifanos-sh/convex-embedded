//! docs/spec/runtime/dispatch.yaml, Metered, Foreseen; docs/spec/runtime/meta.yaml, Members; docs/spec/runtime/limits/local.yaml, Metered

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::mem;
use std::sync::Arc;

use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use storage::push::{Call, Checkpoint, File};
use storage::{ColValue, RunMerged, StorageError};
use value::{Large, Limits, Minted, Value};

use super::finish::bounded;
use super::session::{Fault, system};

/// docs/spec/runtime/meta.yaml, Nested
pub(crate) const JOBS: &str = "_scheduled_functions";
/// docs/spec/runtime/meta.yaml, Nested
pub(crate) const FILES: &str = "_storage";
/// docs/spec/runtime/meta.yaml, Nested
const ARGS: &str = "_scheduled_functions/args";
/// docs/spec/runtime/meta.yaml, Nested
const MODULES: &str = "_modules";
/// docs/spec/runtime/meta.yaml, Nested
const SCHEDULED: &str = "_modules/scheduled";
/// docs/spec/runtime/dispatch.yaml, Foreseen
const COMPONENT: &str = "_component/";
/// docs/spec/runtime/dispatch.yaml, Foreseen
const LINEAGES: &str = "_component/embedded/fields:lineages";
/// docs/spec/runtime/dispatch.yaml, Foreseen
const NAMED: &str = "_component/embedded/fields:named";

/// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/files/storage.yaml, Counted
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

/// docs/spec/runtime/dispatch.yaml, Metered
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

const HELP: &str = ". Consider using smaller limits in your queries, paginating your queries, or using indexed queries with a selective index range expressions.";

/// docs/spec/runtime/dispatch.yaml, Metered
const TABLE: [(&str, usize, &str, &str, &str); COUNT] = [
    (
        "documentsRead",
        Limits::DOCUMENTS_READ,
        "Too many documents read in a single function execution",
        "",
        HELP,
    ),
    (
        "bytesRead",
        Limits::BYTES_READ,
        "Too many bytes read in a single function execution",
        " bytes",
        HELP,
    ),
    (
        "databaseQueries",
        Limits::INDEX_RANGES,
        "Too many reads in a single function execution",
        "",
        HELP,
    ),
    (
        "documentsWritten",
        Limits::DOCUMENTS_WRITTEN,
        "Too many writes in a single function execution",
        "",
        "",
    ),
    (
        "bytesWritten",
        Limits::BYTES_WRITTEN,
        "Too many bytes written in a single function execution",
        "",
        "",
    ),
    (
        "functionsScheduled",
        Limits::FUNCTIONS_SCHEDULED,
        "Too many functions scheduled by this mutation",
        "",
        "",
    ),
    (
        "scheduledFunctionArgsBytes",
        Limits::SCHEDULED_ARGUMENT_BYTES,
        "Too large total size of the arguments of scheduled functions from this mutation",
        " bytes",
        "",
    ),
    (
        "filesWritten",
        Limits::FILES_WRITTEN,
        "Too many files stored by this mutation",
        "",
        "",
    ),
    (
        "fileWriteBytes",
        Limits::FILE_WRITE_BYTES,
        "Too large total size of the files stored by this mutation",
        " bytes",
        "",
    ),
    (
        "filesRead",
        Limits::FILES_READ,
        "Too many files read by this mutation",
        "",
        "",
    ),
    (
        "fileReadBytes",
        Limits::FILE_READ_BYTES,
        "Too large total size of the files read by this mutation",
        " bytes",
        "",
    ),
];

impl Metric {
    const fn at(self) -> usize {
        self as usize
    }

    const fn limit(self) -> u64 {
        TABLE[self.at()].1 as u64
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) const fn name(self) -> &'static str {
        TABLE[self.at()].0
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn named(message: &str) -> Option<Self> {
        METRICS
            .into_iter()
            .find(|metric| message.contains(&metric.text(metric.limit())))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn text(self, limit: u64) -> String {
        let (_, _, said, unit, help) = TABLE[self.at()];
        let shown = if self == Self::BytesWritten {
            bytes(limit)
        } else {
            limit.to_string()
        };
        format!("{said} (limit: {shown}{unit}){help}")
    }
}

/// docs/spec/runtime/dispatch.yaml, Metered
fn bytes(count: u64) -> String {
    const UNITS: [(u64, &str); 6] = [
        (1 << 30, "GiB"),
        (1_000_000_000, "GB"),
        (1 << 20, "MiB"),
        (1_000_000, "MB"),
        (1 << 10, "KiB"),
        (1_000, "KB"),
    ];
    let whole = |&(unit, name): &(u64, &str)| {
        (count >= unit && (count * 10).is_multiple_of(unit)).then(|| {
            let tenths = count * 10 / unit % 10;
            if count.is_multiple_of(unit) {
                format!("{} {name}", count / unit)
            } else {
                format!("{}.{tenths} {name}", count / unit)
            }
        })
    };
    let shown = UNITS.iter().filter(|_| count > 0).find_map(whole);
    shown.unwrap_or_else(|| format!("{count} bytes"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refuse(metric: Metric, limit: u64) -> StorageError {
    StorageError::Exceeded(metric.text(limit))
}

/// docs/spec/runtime/dispatch.yaml, Metered
#[cold]
#[optimize(size)]
#[inline(never)]
fn too_large(name: &str, bytes: usize) -> StorageError {
    StorageError::Exceeded(arguments_text(name, bytes))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn arguments_text(name: &str, bytes: usize) -> String {
    format!(
        "Arguments for {} are too large (actual: {}, limit: {})",
        super::registry::path(name).concat(),
        Large::format(bytes),
        Large::format(Limits::FUNCTION_ARGUMENT_BYTES)
    )
}

/// docs/spec/sync/keys.yaml, Paged
#[derive(Clone, Copy)]
pub(crate) enum Appended {
    Page,
    Staged,
    Key,
}

impl Appended {
    /// docs/spec/sync/keys.yaml, Paged
    const ROW: usize = 4;
    /// docs/spec/sync/keys.yaml, Paged
    const CALL: usize = 5;
    /// docs/spec/sync/keys.yaml, Paged
    const REWRITE: usize = 1;
    /// docs/spec/sync/keys.yaml, Paged, Succeeded
    const SUCCEEDS: usize = 2;
    /// docs/spec/sync/keys.yaml, Paged, Succeeded
    const PREFIX: usize = 4;
    /// docs/spec/sync/keys.yaml, Paged, Staged
    const STAGING: usize = 3;
    /// docs/spec/sync/keys.yaml, Paged, Staged
    const GENERATION: usize = 1;
    /// docs/spec/sync/keys.yaml, Paged
    const TIP: usize = 1;
    /// docs/spec/sync/keys.yaml, Paged
    const ROWED: usize = 3;

    /// docs/spec/sync/keys.yaml, Paged
    const fn own(self) -> usize {
        match self {
            Self::Page => Self::CALL + Self::REWRITE + Self::SUCCEEDS,
            Self::Staged => Self::CALL + Self::STAGING + Self::GENERATION,
            Self::Key => {
                Self::CALL
                    + Self::REWRITE
                    + Self::TIP
                    + Self::STAGING
                    + Self::ROWED
                    + Self::SUCCEEDS
                    + Self::PREFIX
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Paged
    pub(crate) const fn rows(self) -> usize {
        (Limits::INDEX_RANGES - self.own()) / Self::ROW
    }
}

const fn field(name: &str, value: usize) -> usize {
    name.len() + 1 + value
}

const fn string(len: usize) -> usize {
    2 + len
}

/// docs/spec/runtime/limits/transactions.yaml, Carried
fn framed(frame: &[Call], depth: usize) -> usize {
    let calls = frame.get(depth..).unwrap_or_default().iter();
    let call = |call: &Call| 3 + field("function", string(call.function.len())) + field("index", 9);
    field("frame", 2 + calls.map(call).sum::<usize>())
}

/// docs/spec/runtime/limits/transactions.yaml, Carried
pub(crate) fn carried(checkpoint: &Checkpoint, depth: usize) -> usize {
    2 + field("ordinal", 9)
        + framed(&checkpoint.frame, depth)
        + field("insert", 9)
        + field("operation", string(checkpoint.operation.len()))
        + field("table", string(checkpoint.table.len()))
        + field("rowId", string(checkpoint.row_id.len()))
        + checkpoint
            .revision
            .as_ref()
            .map_or_default(|revision| field("revision", revision.size()))
}

/// docs/spec/runtime/limits/transactions.yaml, Carried
pub(crate) fn filed(file: &File, depth: usize) -> usize {
    2 + field("ordinal", 9)
        + framed(&file.frame, depth)
        + field(
            "file",
            2 + field("storageId", string(0)) + field("sha256", string(44)) + field("size", 9),
        )
}

/// docs/spec/runtime/dispatch.yaml, Ends
#[derive(Clone, Debug)]
pub(crate) struct End {
    pub(crate) key: Vec<ColValue>,
    pub(crate) side: i8,
}

/// docs/spec/runtime/dispatch.yaml, Ends
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Interval {
    pub(crate) lower: End,
    pub(crate) upper: End,
}

impl Default for Interval {
    fn default() -> Self {
        Self {
            lower: End::FIRST,
            upper: End::LAST,
        }
    }
}

impl PartialEq for End {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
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
        let parts = self.key.iter().zip(&other.key).map(|(a, b)| a.compare(b));
        let mut differing = parts.filter(|part| part.is_ne());
        let shared = self.key.len().min(other.key.len());
        let side = |end: &Self| end.side * i8::from(end.key.len() == shared);
        differing
            .next()
            .unwrap_or_else(|| side(self).cmp(&side(other)))
    }
}

impl End {
    pub(crate) const FIRST: Self = Self {
        key: Vec::new(),
        side: -1,
    };
    pub(crate) const LAST: Self = Self {
        key: Vec::new(),
        side: 1,
    };

    /// docs/spec/runtime/dispatch.yaml, Ends
    pub(crate) fn follows(&self, key: &[ColValue]) -> bool {
        let parts = self.key.iter().enumerate();
        parts
            .map(|(at, part)| part.compare(key.get(at).unwrap_or(&ColValue::Undefined)))
            .find(|part| part.is_ne())
            .map_or(self.side > 0, Ordering::is_gt)
    }
}

/// docs/spec/runtime/dispatch.yaml, Ends
type Spans = BTreeMap<End, End>;

/// docs/spec/runtime/dispatch.yaml, Ends
fn joined(spans: &mut Spans, interval: &Interval) -> usize {
    let (mut lower, mut upper) = (interval.lower.clone(), interval.upper.clone());
    let start = spans
        .range(..=&lower)
        .next_back()
        .filter(|(_, ends)| **ends >= lower)
        .map_or(&lower, |(at, _)| at)
        .clone();
    let mut merged = 0;
    while let Some(at) = (spans.range(&start..).next())
        .map(|(at, _)| at)
        .filter(|at| **at <= interval.upper)
        .cloned()
    {
        upper = spans
            .remove(&at)
            .map_or_else(|| upper.clone(), |ends| ends.max(upper.clone()));
        lower = lower.min(at);
        merged += 1;
    }
    spans.insert(lower, upper);
    merged
}

type Named<V> = hashbrown::HashMap<String, V, FxBuildHasher>;

/// docs/spec/queries/watches.yaml, Rebuilt
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Proves {
    Whole,
    /// docs/spec/queries/watches.yaml, Rebuilt
    Unmet,
    Nothing,
}

/// docs/spec/queries/watches.yaml, Rebuilt
enum Met {
    Free(FxHashSet<String>),
    Written,
}

/// docs/spec/queries/watches.yaml, Rebuilt
type Alone<'a> = &'a mut dyn FnMut((&str, &str), Option<&ColValue>) -> Result<bool, StorageError>;

/// docs/spec/queries/watches.yaml, Rebuilt
#[derive(Clone, Default)]
pub(crate) struct Walked(Named<Named<Spans>>);

impl Walked {
    fn spans(&mut self, table: &str, index: &str) -> &mut Spans {
        self.0
            .entry_ref(table)
            .or_default()
            .entry_ref(index)
            .or_default()
    }

    fn each(&self) -> impl Iterator<Item = ((&str, &str), &Spans)> {
        self.0.iter().flat_map(|(table, indexes)| {
            let named = indexes.iter();
            named.map(move |(index, spans)| ((table.as_str(), index.as_str()), spans))
        })
    }

    pub(crate) fn join(&mut self, other: Self) {
        for (table, indexes) in other.0 {
            for (index, spans) in indexes {
                let held = self.spans(&table, &index);
                for (lower, upper) in spans {
                    joined(held, &Interval { lower, upper });
                }
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn within(&self, base: &Self, alone: Alone<'_>) -> Result<bool, StorageError> {
        let walked = self.each().flat_map(|(at, spans)| {
            let base = base.0.get(at.0).and_then(|indexes| indexes.get(at.1));
            spans.iter().map(move |span| (at, base, span))
        });
        for (at, base, (lower, upper)) in walked {
            let covered = base
                .and_then(|base| base.range(..=lower).next_back())
                .is_some_and(|(_, ends)| ends >= upper);
            let first = lower.key.first();
            let first = first.filter(|first| upper.key.first() == Some(first));
            if !covered && !alone(at, first)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    used: [u64; COUNT],
    replay: Depth,
}

/// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
#[derive(Clone, Copy, Default)]
struct Depth {
    unseated: bool,
    opened: usize,
    births: usize,
    prefixed: usize,
    holds: usize,
    credits: usize,
    sittings: usize,
    placed: usize,
    callers: usize,
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
pub(crate) struct Reference {
    pub(crate) id: String,
    pub(crate) moved: bool,
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
#[derive(Clone, Copy)]
pub(crate) struct Held {
    pub(crate) epoch: bool,
    pub(crate) answered: bool,
}

type Row = (String, String);

/// docs/spec/fields/log.yaml, Born
pub(crate) type Born = FxHashMap<Row, usize>;

/// docs/spec/fields/log.yaml, Hold, Snapshot
#[derive(Clone, Copy)]
struct Settles {
    row: usize,
    read: bool,
}

/// docs/spec/fields/log.yaml, Snapshot
#[derive(Clone, Copy)]
enum Settled {
    Held(usize),
    Written,
}

/// docs/spec/fields/log.yaml, Snapshot
struct Credit {
    row: Row,
    hold: Option<(usize, Settles)>,
}

/// docs/spec/fields/log.yaml, Born
struct Hold {
    row: Row,
    field: Arc<str>,
    once: bool,
    woke: bool,
    born: bool,
    /// docs/spec/fields/log.yaml, Hold, Snapshot
    settles: Option<Settles>,
}

/// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/fields/log.yaml, Hold
const ADMITTED: usize = 1;

/// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/fields/log.yaml, Hold
const CONTROL: usize = 1;

/// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/fields/log.yaml, Hold
const FENCE: [(Metric, usize); 2] = [
    (Metric::DocumentsWritten, 1),
    (Metric::BytesWritten, 2 * Limits::COMPONENT_ROW_BYTES),
];

/// docs/spec/fields/log.yaml, Collected
const FENCES: [(Metric, usize); 4] = [
    (Metric::DocumentsWritten, 1),
    (Metric::BytesWritten, Limits::COMPONENT_ROW_BYTES),
    (Metric::FunctionsScheduled, 1),
    (
        Metric::ScheduledFunctionArgsBytes,
        Limits::STEP_ARGUMENT_BYTES,
    ),
];

/// docs/spec/fields/log.yaml, Collected
const FENCED: usize = Limits::ARRAY_ITEMS;
const _: () = assert!(
    FENCED * (18 + Limits::IDENTIFIER_LENGTH + Limits::LONGEST_ID)
        <= Limits::DOCUMENT_BYTES - Limits::COMPONENT_ROW_BYTES
);

/// docs/spec/fields/log.yaml, Snapshot
const fn row_read(bytes: usize) -> [(Metric, usize); 2] {
    [
        (Metric::DocumentsRead, (bytes > 0) as usize),
        (Metric::BytesRead, bytes),
    ]
}

impl Hold {
    /// docs/spec/fields/log.yaml, Snapshot
    fn row(&self) -> usize {
        let read = self.settles.filter(|settles| settles.read);
        read.map_or_default(|settles| usize::from(!self.born) * settles.row)
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay
    fn cost(&self) -> [(Metric, usize); 7] {
        let (once, woke) = (usize::from(self.once), usize::from(self.woke));
        let read = usize::from(!self.born);
        let bare = woke * usize::from(self.born);
        let row = self.row();
        [
            (
                Metric::DocumentsRead,
                once + read + usize::from(row > 0) + bare,
            ),
            (
                Metric::BytesRead,
                once * Limits::COMPONENT_ROW_BYTES + read * Limits::HELD_FIELD_BYTES_READ + row,
            ),
            (
                Metric::DatabaseQueries,
                once * ADMITTED + read * (CONTROL + woke * Limits::HELD_ROW_INDEX_RANGES),
            ),
            (
                Metric::DocumentsWritten,
                once * Limits::HELD_DOCUMENTS_WRITTEN + read * Limits::HELD_FIELD_DOCUMENTS_WRITTEN,
            ),
            (
                Metric::BytesWritten,
                once * Limits::HELD_BYTES_WRITTEN + read * Limits::HELD_FIELD_BYTES_WRITTEN,
            ),
            (Metric::FunctionsScheduled, once),
            (
                Metric::ScheduledFunctionArgsBytes,
                read * Limits::STEP_ARGUMENT_BYTES,
            ),
        ]
    }
}

fn counted(id: &str) -> Option<(u64, u64)> {
    let minted = Minted::decode(id)?;
    let &[prefix, counter] = minted.bits.as_chunks::<8>().0 else {
        return None;
    };
    Some((u64::from_be_bytes(prefix), u64::from_be_bytes(counter)))
}

/// docs/spec/fields/lineage.yaml, Filed
const fn block(table: usize) -> usize {
    Limits::COMPONENT_ROW_BYTES + 2 * table + Limits::MINT_BLOCK * (2 + Limits::LONGEST_ID)
}

/// docs/spec/fields/lineage.yaml, Filed
#[derive(Clone, Copy)]
struct Tail {
    next: u64,
    room: usize,
}

/// docs/spec/fields/lineage.yaml, Filed; docs/spec/runtime/dispatch.yaml, Foreseen
struct Opened {
    key: (String, u64),
    prior: Option<Tail>,
    cost: [(Metric, usize); 5],
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
#[derive(Default)]
struct Frame {
    named: FxHashSet<String>,
    unnamed: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pass: (usize, usize),
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
#[derive(Default)]
struct Written {
    fields: FxHashSet<Arc<str>>,
    held: usize,
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
type Seats = FxHashMap<String, FxHashMap<String, (usize, bool)>>;

/// docs/spec/mutations/nested.yaml, Seated
#[derive(Default)]
struct Foresees {
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    prefixes: FxHashSet<u64>,
    /// docs/spec/fields/lineage.yaml, Filed
    tails: FxHashMap<(String, u64), Tail>,
    opened: Vec<Opened>,
    /// docs/spec/fields/log.yaml, Born
    born: Born,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    births: Vec<Row>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    prefixed: Vec<u64>,
    /// docs/spec/sync/keys.yaml, Borne
    sittings: Vec<crate::sealer::Seat>,
    /// docs/spec/fields/log.yaml, Hold
    fenced: FxHashSet<Row>,
    /// docs/spec/fields/log.yaml, Snapshot
    settled: FxHashMap<Row, Settled>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    credits: Vec<Credit>,
    /// docs/spec/fields/log.yaml, Hold
    mixed: bool,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    written: FxHashMap<Row, Written>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    bound: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    looked: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    placed: usize,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    holds: Vec<Hold>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    seats: Seats,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    frame: Frame,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    callers: Vec<Frame>,
}

/// docs/spec/runtime/dispatch.yaml, Metered
fn add(totals: &mut [u64; COUNT], cost: &[(Metric, usize)]) {
    for &(metric, added) in cost {
        let total = &mut totals[metric.at()];
        *total = total.saturating_add(added as u64);
    }
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
fn take(totals: &mut [u64; COUNT], cost: &[(Metric, usize)]) {
    for &(metric, taken) in cost {
        let total = &mut totals[metric.at()];
        *total = total.saturating_sub(taken as u64);
    }
}

/// docs/spec/runtime/limits/transactions.yaml, Guarded
const fn reserved(context: usize) -> usize {
    if context == 0 {
        Limits::CALL_INDEX_RANGES
    } else {
        context
    }
}

/// docs/spec/runtime/dispatch.yaml, Metered
pub(crate) struct Bounds {
    /// docs/spec/mutations/nested.yaml, Depth
    pub(crate) depth: usize,
    /// docs/spec/runtime/kernel.yaml, Bounded
    pub(crate) returned: fn(&str, &[u8]) -> Result<(), Fault>,
    /// docs/spec/runtime/limits/transactions.yaml, Carried
    arguments: usize,
    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) documents: usize,
    /// docs/spec/runtime/dispatch.yaml, Cursored
    pub(crate) bytes: usize,
    metric: fn(Metric) -> u64,
    /// docs/spec/runtime/engine.yaml, Port
    pub(crate) calls: bool,
}

impl Bounds {
    pub(crate) const CONVEX: Self = Self {
        depth: 8,
        returned: bounded,
        arguments: Limits::FUNCTION_ARGUMENT_BYTES,
        documents: Limits::DOCUMENTS_READ,
        bytes: Limits::BYTES_READ,
        metric: Metric::limit,
        calls: true,
    };

    pub(crate) const DEVICE: Self = Self {
        depth: usize::MAX,
        returned: |_, _| Ok(()),
        arguments: usize::MAX,
        documents: usize::MAX,
        bytes: usize::MAX,
        metric: |_| u64::MAX,
        calls: false,
    };
}

/// docs/spec/runtime/dispatch.yaml, Metered
struct Tally {
    /// docs/spec/runtime/meta.yaml, Nested
    used: [u64; COUNT],
    handed: [u64; COUNT],
    limits: [u64; COUNT],
    bounds: &'static Bounds,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    predicted: [u64; COUNT],
    /// docs/spec/runtime/limits/transactions.yaml, Query
    paged: [u64; COUNT],
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    loaded: FxHashSet<String>,
    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fields: usize,
}

impl Tally {
    fn new(bounds: &'static Bounds) -> Self {
        Self {
            used: [0; COUNT],
            handed: [u64::MAX; COUNT],
            limits: METRICS.map(bounds.metric),
            bounds,
            predicted: [0; COUNT],
            paged: [0; COUNT],
            loaded: FxHashSet::default(),
            fields: 0,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Nested
    fn charge(&mut self, cost: &[(Metric, usize)]) -> Result<(), StorageError> {
        add(&mut self.used, cost);
        self.check(cost, &self.handed)
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn predict(&mut self, cost: &[(Metric, usize)]) -> Result<(), StorageError> {
        add(&mut self.predicted, cost);
        self.check(cost, &[u64::MAX; COUNT])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn check(&self, cost: &[(Metric, usize)], handed: &[u64; COUNT]) -> Result<(), StorageError> {
        for &(metric, _) in cost {
            let (at, used) = (metric.at(), self.used[metric.at()]);
            if used > handed[at] {
                return Err(refuse(metric, handed[at]));
            }
            if self.spent(at) > self.limits[at] {
                return Err(refuse(metric, self.limits[at]));
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/transactions.yaml, Query
    fn spent(&self, at: usize) -> u64 {
        self.used[at].saturating_add(self.predicted[at].saturating_sub(self.paged[at]))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn spare(&self, metric: Metric) -> u64 {
        let at = metric.at();
        self.limits[at].saturating_sub(self.spent(at))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Nested
    fn left(&self, metric: Metric) -> u64 {
        self.spare(metric).min(self.unused(metric))
    }

    /// docs/spec/runtime/limits/transactions.yaml, Predicted
    fn unused(&self, metric: Metric) -> u64 {
        let at = metric.at();
        self.limits[at]
            .min(self.handed[at])
            .saturating_sub(self.used[at])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn reserve(&self, cost: &[(Metric, u64)]) -> Result<(), StorageError> {
        METRICS.into_iter().try_for_each(|metric| {
            let held = cost.iter().find(|(held, _)| *held == metric);
            let added = held.map_or_default(|&(_, added)| added);
            // docs/spec/runtime/limits/transactions.yaml, Predicted
            if added <= self.unused(metric) {
                return Ok(());
            }
            let (at, handed) = (metric.at(), self.handed[metric.at()]);
            let over_handed = self.used[at].saturating_add(added) > handed;
            let limit = if over_handed { handed } else { self.limits[at] };
            Err(refuse(metric, limit))
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn spend(&mut self, cost: &[(Metric, usize); 2]) -> Result<(), StorageError> {
        self.reserve(&cost.map(|(metric, added)| (metric, added as u64)))?;
        self.charge(cost)
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded, Predicted
    fn guarded(&mut self, context: usize, replays: bool) -> Result<(), StorageError> {
        let metric = Metric::DatabaseQueries;
        let ranges = reserved(context);
        if ranges as u64 <= self.spare(metric) {
            return Ok(());
        }
        if replays && ranges as u64 <= self.unused(metric) {
            return self.predict(&[(metric, ranges)]);
        }
        Err(refuse(metric, self.limits[metric.at()]))
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fn load(&mut self, name: &str) -> usize {
        if self.loaded.contains(name) {
            return 0;
        }
        self.loaded.insert(name.to_owned());
        Limits::LOAD_INDEX_RANGES
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fn lookup(&mut self, name: &str) -> usize {
        let load = self.load(name);
        if load == 0 || self.fields == 0 {
            load
        } else {
            self.fields
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/fields/log.yaml, Snapshot
    fn patch(&mut self, size: usize, reads: bool) -> Result<(), StorageError> {
        let read = usize::from(reads);
        self.predict(&[
            (Metric::DatabaseQueries, 1),
            (Metric::DocumentsRead, read),
            (Metric::BytesRead, read * size),
            (Metric::DocumentsWritten, 1),
            (Metric::BytesWritten, size),
        ])
    }
}

impl Foresees {
    /// docs/spec/fields/lineage.yaml, Shared
    fn bind(&mut self, tally: &mut Tally, texts: &[&str]) -> Result<(), StorageError> {
        let tables = texts.iter().filter_map(|&text| {
            let Some(value::RowId::Minted { table, .. }) = value::RowId::decode(text) else {
                return None;
            };
            let new = Minted::decode(text).is_some() && self.bound.insert(text.to_owned());
            new.then_some(block(table.len()))
        });
        let (rows, read) = tables.fold((0, 0), |(rows, read), size| (rows + 1, read + size));
        if rows == 0 {
            return Ok(());
        }
        let load = tally.lookup(NAMED);
        tally.guarded(tally.fields, true)?;
        tally.predict(&[
            (Metric::DatabaseQueries, load + rows),
            (Metric::DocumentsRead, rows),
            (Metric::BytesRead, read),
        ])
    }

    /// docs/spec/fields/lineage.yaml, Filed; docs/spec/sync/push.yaml, Answered
    fn inserted(
        &mut self,
        tally: &mut Tally,
        (table, id): (&str, &str),
        size: usize,
        named: bool,
    ) -> Result<(), StorageError> {
        let nested = usize::from(!self.callers.is_empty());
        let row = (table.to_owned(), id.to_owned());
        let order = self.born.len();
        if self.born.insert(row.clone(), order).is_none() {
            self.births.push(row);
        }
        self.mixed(tally)?;
        let place = counted(id);
        // docs/spec/runtime/dispatch.yaml, Foreseen
        let prefix = place.map_or_default(|(prefix, _)| prefix);
        let minter = usize::from(self.prefixes.insert(prefix));
        if minter == 1 {
            self.prefixed.push(prefix);
        }
        let mint = block(table.len());
        // docs/spec/fields/lineage.yaml, Filed
        let (opened, started) = place.map_or((1, 1), |(prefix, counter)| {
            let key = (table.to_owned(), prefix);
            let prior = self.tails.get(&key).copied();
            let room = prior
                .filter(|tail| tail.next == counter)
                .map(|tail| tail.room);
            let left = room.and_then(|room| room.checked_sub(1));
            let (opened, started) = (usize::from(room.is_none()), usize::from(left.is_none()));
            let room = left.unwrap_or(Limits::MINT_BLOCK - 1);
            let next = counter.saturating_add(1);
            self.tails.insert(key.clone(), Tail { next, room });
            let cost = [
                (Metric::DocumentsRead, opened),
                (Metric::BytesRead, opened * mint),
                (Metric::DatabaseQueries, opened),
                (Metric::DocumentsWritten, started),
                (Metric::BytesWritten, started * mint),
            ];
            self.opened.push(Opened { key, prior, cost });
            (opened, started)
        });
        tally.predict(&[
            (Metric::DocumentsRead, nested + minter + opened),
            (
                Metric::BytesRead,
                nested * size + minter * Limits::COMPONENT_ROW_BYTES + opened * mint,
            ),
            (Metric::DatabaseQueries, nested + minter + opened),
            (
                Metric::DocumentsWritten,
                usize::from(named) * Limits::INSERT_DOCUMENTS_WRITTEN + minter + started,
            ),
            (
                Metric::BytesWritten,
                usize::from(named) * (Limits::INSERT_BYTES_WRITTEN + 4 * table.len())
                    + minter * Limits::COMPONENT_ROW_BYTES
                    + started * mint,
            ),
        ])
    }

    /// docs/spec/fields/log.yaml, Hold
    fn fence(&mut self, tally: &mut Tally, table: &str, id: &str) -> Result<(), StorageError> {
        let row = (table.to_owned(), id.to_owned());
        if self.born.contains_key(&row) || !self.fenced.insert(row) {
            return Ok(());
        }
        if self.fenced.len() % FENCED == 1 {
            tally.predict(&FENCES)?;
        }
        tally.predict(&FENCE)
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn merged(
        &mut self,
        tally: &mut Tally,
        (table, id): (&str, &str),
        size: usize,
        merged: &[RunMerged],
        deferred: bool,
    ) -> Result<(), StorageError> {
        if !merged.is_empty() {
            self.bind(tally, &[id])?;
        }
        for RunMerged {
            field,
            containers,
            held,
            keyed: _,
        } in merged
        {
            let rows = self.seats.entry(table.to_owned()).or_default();
            let seat = rows.entry(id.to_owned()).or_default();
            *seat = (seat.0.max(size), seat.1 || deferred);
            let row = (table.to_owned(), id.to_owned());
            if !self.written.is_empty() && !self.written.contains_key(&row) {
                self.mixed(tally)?;
            }
            let seen = self.written.entry(row.clone()).or_default();
            if !seen.fields.insert(Arc::clone(field)) {
                continue;
            }
            if !*held {
                self.placed(tally, *containers)?;
                continue;
            }
            seen.held += 1;
            let woke = seen.held == 1;
            let settles = (woke && !self.settled.contains_key(&row)).then(|| {
                self.settled
                    .insert(row.clone(), Settled::Held(self.holds.len()));
                Settles {
                    row: size,
                    read: self.mixed,
                }
            });
            let hold = Hold {
                field: Arc::clone(field),
                once: self.holds.is_empty(),
                woke,
                born: self.born.contains_key(&row),
                settles,
                row,
            };
            let cost = hold.cost();
            self.holds.push(hold);
            tally.predict(&cost)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn placed(&mut self, tally: &mut Tally, containers: usize) -> Result<(), StorageError> {
        self.placed += 1;
        let born = Limits::BORN_INDEX_RANGES + containers * Limits::BORN_CONTAINER_INDEX_RANGES;
        let first = usize::from(self.placed == 1);
        tally.predict(&[
            (Metric::DocumentsRead, Limits::FIELD_DOCUMENTS_READ + first),
            (
                Metric::BytesRead,
                Limits::FIELD_BYTES_READ + first * Limits::COMPONENT_ROW_BYTES,
            ),
            (
                Metric::DatabaseQueries,
                first * (Limits::FOLD_INDEX_RANGES + Limits::STALE_INDEX_RANGES + 1)
                    + born
                    + Limits::VIEW_INDEX_RANGES
                    + containers * Limits::VIEW_CONTAINER_INDEX_RANGES,
            ),
            (Metric::DocumentsWritten, Limits::FIELD_DOCUMENTS_WRITTEN),
            (Metric::BytesWritten, Limits::FIELD_BYTES_WRITTEN),
            (Metric::FunctionsScheduled, first),
            (
                Metric::ScheduledFunctionArgsBytes,
                first * Limits::STEP_ARGUMENT_BYTES,
            ),
        ])
    }

    /// docs/spec/fields/log.yaml, Hold; docs/spec/runtime/dispatch.yaml, Foreseen
    fn mixed(&mut self, tally: &mut Tally) -> Result<(), StorageError> {
        if self.mixed {
            return Ok(());
        }
        self.mixed = true;
        let read = self.holds.iter_mut().filter_map(|hold| {
            let settles = hold.settles.as_mut().filter(|settles| !settles.read)?;
            settles.read = true;
            Some(hold.row())
        });
        let (rows, bytes) = read.fold((0, 0), |(rows, bytes), row| {
            (rows + usize::from(row > 0), bytes + row)
        });
        tally.predict(&[(Metric::DocumentsRead, rows), (Metric::BytesRead, bytes)])
    }

    /// docs/spec/mutations/nested.yaml, Seated
    fn seat(&mut self, tally: &mut Tally) -> Result<(), StorageError> {
        mem::take(&mut self.seats)
            .into_iter()
            .flat_map(|(table, rows)| {
                rows.into_iter()
                    .map(move |(id, seat)| ((table.clone(), id), seat))
            })
            .filter(|&(_, (_, deferred))| !deferred)
            .try_for_each(|(row, (size, _))| {
                let reads = self.settled.insert(row, Settled::Written).is_none();
                tally.patch(size, reads)
            })
    }

    /// docs/spec/fields/log.yaml, Snapshot
    fn undo(&mut self, tally: &mut Tally, credit: Credit) {
        let hold = credit.hold.and_then(|(at, settles)| {
            let hold = self.holds.get_mut(at)?;
            hold.settles = Some(settles);
            Some((at, hold.row()))
        });
        if let Some((at, read)) = hold {
            self.settled.insert(credit.row, Settled::Held(at));
            add(&mut tally.predicted, &row_read(read));
        } else {
            self.settled.remove(&credit.row);
        }
    }

    fn depth(&self) -> Depth {
        Depth {
            unseated: self.seats.is_empty(),
            opened: self.opened.len(),
            births: self.births.len(),
            prefixed: self.prefixed.len(),
            holds: self.holds.len(),
            credits: self.credits.len(),
            sittings: self.sittings.len(),
            placed: self.placed,
            callers: self.callers.len(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn rewind(&mut self, tally: &mut Tally, depth: Depth) {
        // docs/spec/fields/lineage.yaml, Filed
        let opened = self.opened.split_off(depth.opened.min(self.opened.len()));
        for opened in opened.into_iter().rev() {
            match opened.prior {
                Some(tail) => self.tails.insert(opened.key, tail),
                None => self.tails.remove(&opened.key),
            };
            take(&mut tally.predicted, &opened.cost);
        }
        if self.callers.len() < depth.callers {
            for row in self.births.split_off(depth.births.min(self.births.len())) {
                self.born.remove(&row);
            }
            let prefixed = depth.prefixed.min(self.prefixed.len());
            for prefix in self.prefixed.split_off(prefixed) {
                self.prefixes.remove(&prefix);
            }
        }
        self.sittings.truncate(depth.sittings);
        self.placed = depth.placed;
        if depth.unseated {
            self.seats.clear();
        }
        let holds = self.holds.split_off(depth.holds.min(self.holds.len()));
        for hold in holds {
            // docs/spec/runtime/dispatch.yaml, Foreseen
            take(&mut tally.predicted, &hold.cost());
            add(&mut tally.predicted, &row_read(hold.row()));
            if hold.settles.is_some() {
                self.settled.remove(&hold.row);
            }
            let emptied = self.written.get_mut(&hold.row).is_some_and(|seen| {
                seen.fields.remove(&hold.field);
                seen.held = seen.held.saturating_sub(1);
                seen.fields.is_empty()
            });
            if emptied {
                self.written.remove(&hold.row);
            }
        }
        let credits = self
            .credits
            .split_off(depth.credits.min(self.credits.len()));
        for credit in credits.into_iter().rev() {
            self.undo(tally, credit);
        }
    }
}

/// docs/spec/runtime/limits/transactions.yaml, Query; docs/spec/runtime/limits/transactions.yaml, Replay
#[expect(
    clippy::large_enum_variant,
    reason = "a box adds an allocation to every replicated run"
)]
enum Mode {
    Plain,
    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    Page,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    Pushed(Foresees),
}

/// docs/spec/runtime/meta.yaml, Nested
fn module(name: &str) -> &str {
    name.split_once(':').map_or(name, |(module, _)| module)
}

/// docs/spec/fields/lineage.yaml, Shared
fn texts(value: &Value) -> Vec<&str> {
    let (mut left, mut found): (_, Vec<&str>) = (vec![value], Vec::new());
    while let Some(value) = left.pop() {
        match value {
            Value::String(text) => found.push(text),
            Value::Array(items) => left.extend(items.iter()),
            Value::Object(fields) => fields.iter().for_each(|(key, item)| {
                found.push(key);
                left.push(item);
            }),
            Value::Null
            | Value::Int64(_)
            | Value::Float64(_)
            | Value::Boolean(_)
            | Value::Bytes(_)
            | Value::CommitTs => {}
        }
    }
    found
}

pub(crate) struct Meter {
    tally: Tally,
    mode: Mode,
    points: Named<hashbrown::HashSet<String, FxBuildHasher>>,
    spans: Walked,
    /// docs/spec/queries/watches.yaml, Rebuilt
    walked: Walked,
    proved: Walked,
    met: Met,
}

impl Meter {
    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn new(bounds: &'static Bounds) -> Self {
        Self {
            tally: Tally::new(bounds),
            mode: Mode::Plain,
            points: Named::default(),
            spans: Walked::default(),
            walked: Walked::default(),
            proved: Walked::default(),
            met: Met::Free(FxHashSet::default()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    pub(crate) fn pages(&mut self) {
        add(
            &mut self.tally.predicted,
            &[
                (Metric::DocumentsRead, Limits::PAGE_DOCUMENTS_READ),
                (Metric::BytesRead, Limits::PAGE_BYTES_READ),
                (Metric::DatabaseQueries, Limits::PAGE_INDEX_RANGES),
            ],
        );
        self.mode = Mode::Page;
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay, Component, Guarded; docs/spec/mutations/replay.yaml, Held
    pub(crate) fn replays(
        &mut self,
        args: &Value,
        held: Held,
        [context, fields, push, _, _]: [usize; 5],
    ) -> Result<(), StorageError> {
        self.tally.fields = fields;
        let stamped = usize::from(!held.epoch);
        let ancestry = usize::from(!held.answered);
        let filed = 3 * ancestry;
        let admit = Limits::START_INDEX_RANGES + stamped * Limits::STAMP_INDEX_RANGES;
        // docs/spec/fields/log.yaml, Hold
        let file_documents = Limits::REPLAY_DOCUMENTS_READ + Limits::SETTLE_DOCUMENTS_READ + 1;
        let file_bytes =
            Limits::REPLAY_BYTES_READ + Limits::SETTLE_BYTES_READ + Limits::DOCUMENT_BYTES;
        add(
            &mut self.tally.predicted,
            &[
                (
                    Metric::DocumentsRead,
                    Limits::REPLAY_DOCUMENTS_READ
                        + (filed + 2) * Limits::SETTLE_DOCUMENTS_READ
                        + file_documents,
                ),
                (
                    Metric::BytesRead,
                    Limits::REPLAY_BYTES_READ
                        + (filed + 2) * Limits::SETTLE_BYTES_READ
                        + file_bytes,
                ),
                (
                    Metric::DatabaseQueries,
                    push + Limits::LOAD_INDEX_RANGES
                        + admit.max(reserved(fields))
                        + context
                        + (filed + 2) * Limits::SETTLE_INDEX_RANGES,
                ),
                (
                    Metric::DocumentsWritten,
                    stamped * Limits::STAMP_DOCUMENTS_WRITTEN
                        + Limits::REPLAY_DOCUMENTS_WRITTEN
                        + ancestry,
                ),
                (
                    Metric::BytesWritten,
                    stamped * Limits::STAMP_BYTES_WRITTEN + Limits::REPLAY_BYTES_WRITTEN,
                ),
                (Metric::FunctionsScheduled, 1),
                (
                    Metric::ScheduledFunctionArgsBytes,
                    Limits::STEP_ARGUMENT_BYTES,
                ),
            ],
        );
        let mut foresees = Foresees::default();
        let bound = foresees.bind(&mut self.tally, &texts(args));
        self.mode = Mode::Pushed(foresees);
        bound
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn born(&self) -> Option<(&Born, &[crate::sealer::Seat])> {
        match &self.mode {
            Mode::Pushed(foresees) => Some((&foresees.born, foresees.sittings.as_slice())),
            Mode::Plain | Mode::Page => None,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn foreseen<T>(
        &mut self,
        otherwise: T,
        forecast: impl FnOnce(&mut Foresees, &mut Tally) -> T,
    ) -> T {
        match &mut self.mode {
            Mode::Pushed(foresees) => forecast(foresees, &mut self.tally),
            Mode::Plain | Mode::Page => otherwise,
        }
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn seated(&mut self, seat: crate::sealer::Seat) {
        self.foreseen((), |foresees, _| foresees.sittings.push(seat));
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/sync/keys.yaml, Borne
    pub(crate) fn rooted(&mut self, roots: usize) -> Result<(), StorageError> {
        let ranges = roots * Limits::ROOT_INDEX_RANGES;
        self.tally.predict(&[
            (Metric::DatabaseQueries, ranges),
            (Metric::DocumentsRead, ranges),
            (
                Metric::BytesRead,
                ranges * (Limits::BYTES_READ / Limits::INDEX_RANGES),
            ),
        ])
    }

    /// docs/spec/fields/lineage.yaml, Filed; docs/spec/sync/push.yaml, Answered
    pub(crate) fn inserted(
        &mut self,
        table: &str,
        id: &str,
        size: usize,
        named: bool,
    ) -> Result<(), StorageError> {
        if table.starts_with('_') {
            return Ok(());
        }
        self.foreseen(Ok(()), |foresees, tally| {
            foresees.inserted(tally, (table, id), size, named)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) fn rewritten(
        &mut self,
        table: &str,
        id: &str,
        size: usize,
        merged: &[RunMerged],
        deferred: bool,
        fenced: bool,
    ) -> Result<(), StorageError> {
        if table.starts_with('_') {
            return Ok(());
        }
        self.foreseen(Ok(()), |foresees, tally| {
            if fenced && !deferred {
                foresees.fence(tally, table, id)?;
            }
            if !deferred {
                foresees.mixed(tally)?;
            }
            foresees.merged(tally, (table, id), size, merged, deferred)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) fn merged(
        &mut self,
        table: &str,
        id: &str,
        size: usize,
        merged: &[RunMerged],
        deferred: bool,
    ) -> Result<(), StorageError> {
        self.foreseen(Ok(()), |foresees, tally| {
            foresees.merged(tally, (table, id), size, merged, deferred)
        })
    }

    /// docs/spec/fields/log.yaml, Collected; docs/spec/sync/keys.yaml, Gone
    pub(crate) fn deleted(
        &mut self,
        table: &str,
        id: &str,
        fields: usize,
        audience: bool,
    ) -> Result<(), StorageError> {
        self.foreseen(Ok(()), |foresees, tally| {
            foresees.mixed(tally)?;
            if fields == 0 && !audience {
                return Ok(());
            }
            if fields > 0 {
                foresees.fence(tally, table, id)?;
            }
            let entry = 2
                + field("table", string(table.len()))
                + field("rowId", string(id.len()))
                + field("fields", 2 + fields * string(64));
            let (rows, bytes) = foresees.frame.pass;
            let first = rows == 0
                || rows >= Limits::ARRAY_ITEMS
                || bytes + entry > Limits::DOCUMENT_BYTES - Limits::COMPONENT_ROW_BYTES;
            let (rows, bytes) = if first { (0, 0) } else { (rows, bytes) };
            foresees.frame.pass = (rows + 1, bytes + entry);
            let first = usize::from(first);
            tally.guarded(tally.fields, true)?;
            tally.predict(&[
                (Metric::DocumentsWritten, first),
                (
                    Metric::BytesWritten,
                    first * Limits::COMPONENT_ROW_BYTES + entry,
                ),
                (Metric::FunctionsScheduled, first),
                (
                    Metric::ScheduledFunctionArgsBytes,
                    first * Limits::STEP_ARGUMENT_BYTES,
                ),
            ])
        })
    }

    /// docs/spec/fields/log.yaml, Snapshot; docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) fn credit(&mut self, table: &str, id: &str) -> bool {
        self.foreseen(false, |foresees, tally| {
            let row = (table.to_owned(), id.to_owned());
            let hold = match foresees.settled.insert(row.clone(), Settled::Written) {
                Some(Settled::Written) => return false,
                None => None,
                Some(Settled::Held(at)) => {
                    let taken = foresees.holds.get_mut(at).and_then(|hold| {
                        let read = hold.row();
                        hold.settles.take().map(|settles| (read, settles))
                    });
                    let Some((read, settles)) = taken else {
                        return false;
                    };
                    take(&mut tally.predicted, &row_read(read));
                    Some((at, settles))
                }
            };
            foresees.credits.push(Credit { row, hold });
            true
        })
    }

    /// docs/spec/fields/log.yaml, Snapshot
    pub(crate) fn debit(&mut self) {
        self.foreseen((), |foresees, tally| {
            let Some(credit) = foresees.credits.pop() else {
                return;
            };
            foresees.undo(tally, credit);
        });
    }

    /// docs/spec/fields/lineage.yaml, Filed
    pub(crate) fn addressed(
        &mut self,
        id: &str,
        kept: bool,
        moved: bool,
        checkpointed: bool,
        references: &[Reference],
    ) -> Result<(), StorageError> {
        self.foreseen(Ok(()), |foresees, tally| {
            let frame = &mut foresees.frame;
            let named = checkpointed
                && matches!(value::RowId::decode(id), Some(value::RowId::Minted { .. }));
            let asked: FxHashMap<&str, bool> = (kept && !named)
                .then_some((id, moved))
                .into_iter()
                .chain(references.iter().map(|held| (held.id.as_str(), held.moved)))
                .filter(|&(id, _)| !frame.named.contains(id) && !frame.unnamed.contains(id))
                .collect();
            if named {
                frame.named.insert(id.to_owned());
            }
            let rows = asked.len();
            if rows == 0 {
                return Ok(());
            }
            let mut ranges = 0;
            for (asked, moved) in asked {
                ranges += usize::from(foresees.looked.insert(asked.to_owned()));
                match (moved, checkpointed) {
                    (true, _) => frame.named.insert(asked.to_owned()),
                    (false, false) => frame.unnamed.insert(asked.to_owned()),
                    (false, true) => false,
                };
            }
            let load = tally.lookup(LINEAGES);
            tally.guarded(tally.fields, true)?;
            tally.predict(&[
                (
                    Metric::DatabaseQueries,
                    load + ranges * Limits::ADDRESS_INDEX_RANGES,
                ),
                (Metric::DocumentsRead, rows),
                (Metric::BytesRead, rows * Limits::LINEAGE_BYTES_READ),
            ])
        })
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    pub(crate) fn sent(&self, name: &str, arguments: usize) -> Result<(), StorageError> {
        if !name.starts_with(COMPONENT) && arguments > self.tally.bounds.arguments {
            return Err(too_large(name, arguments));
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded; docs/spec/runtime/meta.yaml, Nested; docs/spec/mutations/nested.yaml, Seated
    pub(crate) fn called(
        &mut self,
        name: &str,
        mutation: bool,
        context: usize,
        turned: bool,
        budget: &[(Metric, u64)],
    ) -> Result<[u64; COUNT], StorageError> {
        if !matches!(self.mode, Mode::Plain) {
            let replays = self.replaying();
            self.tally.guarded(context, replays)?;
            let load = self.tally.load(name).saturating_sub(usize::from(turned));
            self.tally
                .predict(&[(Metric::DatabaseQueries, load + context)])?;
            self.foreseen(Ok(()), |foresees, tally| {
                if !name.starts_with(COMPONENT) {
                    let caller = mem::take(&mut foresees.frame);
                    foresees.callers.push(caller);
                } else if mutation {
                    return tally.predict(&[
                        (Metric::DocumentsRead, 1),
                        (Metric::BytesRead, Limits::COMPONENT_ROW_BYTES),
                        (Metric::DocumentsWritten, 1),
                        (Metric::BytesWritten, Limits::COMPONENT_ROW_BYTES),
                    ]);
                }
                Ok(())
            })?;
        }
        Ok(self.within(budget))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn attempted(&mut self) {
        self.foreseen((), |foresees, _| foresees.frame.unnamed.clear());
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen; docs/spec/runtime/meta.yaml, Nested
    pub(crate) fn close(&mut self, name: &str, handed: [u64; COUNT]) {
        self.tally.handed = handed;
        self.foreseen((), |foresees, _| {
            if !name.starts_with(COMPONENT)
                && let Some(caller) = foresees.callers.pop()
            {
                foresees.frame = caller;
            }
        });
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn answered(&mut self, name: &str) -> Result<(), StorageError> {
        if name.starts_with(COMPONENT) {
            return Ok(());
        }
        self.foreseen(Ok(()), Foresees::seat)
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    pub(crate) fn carries(&self, name: &str, bytes: usize) -> Option<String> {
        (self.replaying() && bytes > Limits::FUNCTION_ARGUMENT_BYTES)
            .then(|| arguments_text(name, bytes))
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) const fn replaying(&self) -> bool {
        matches!(self.mode, Mode::Pushed(_))
    }

    /// docs/spec/runtime/limits/transactions.yaml, Predicted
    pub(crate) fn foretold(&self, refusal: &str) -> bool {
        self.replaying()
            && METRICS.into_iter().any(|metric| {
                let (at, limit) = (metric.at(), self.tally.limits[metric.at()]);
                self.tally.used[at] <= limit
                    && self.tally.spent(at) > limit
                    && metric.text(limit) == refusal
            })
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) const fn bounds(&self) -> &'static Bounds {
        self.tally.bounds
    }

    pub(crate) fn mark(&mut self) -> Mark {
        Mark {
            used: self.tally.used,
            replay: self.foreseen(Depth::default(), |foresees, _| foresees.depth()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) fn rewind(&mut self, mark: Mark) {
        let written = Metric::DocumentsWritten.at()..Metric::FilesRead.at();
        self.tally.used[written.clone()].copy_from_slice(&mark.used[written]);
        self.foreseen((), |foresees, tally| foresees.rewind(tally, mark.replay));
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn reserve(&self, cost: &[(Metric, u64)]) -> Result<(), StorageError> {
        self.tally.reserve(cost)
    }

    fn remaining(&self, metric: Metric) -> usize {
        usize::try_from(self.tally.left(metric)).unwrap_or(usize::MAX)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn residual(&self) -> (usize, usize) {
        (
            self.remaining(Metric::DocumentsRead),
            self.remaining(Metric::BytesRead),
        )
    }

    /// docs/spec/runtime/meta.yaml, Nested
    fn within(&mut self, budget: &[(Metric, u64)]) -> [u64; COUNT] {
        let held = self.tally.handed;
        for &(metric, amount) in budget {
            let narrowed = self.tally.used[metric.at()].saturating_add(amount);
            self.tally.handed[metric.at()] = narrowed.min(held[metric.at()]);
        }
        held
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn read(&mut self, table: &str, size: usize) -> Result<(), StorageError> {
        self.rows(table, 1, size)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn rows(
        &mut self,
        table: &str,
        rows: usize,
        size: usize,
    ) -> Result<(), StorageError> {
        if system(table) {
            return Ok(());
        }
        self.tally
            .charge(&[(Metric::DocumentsRead, rows), (Metric::BytesRead, size)])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    pub(crate) fn paged(
        &mut self,
        table: &str,
        rows: usize,
        size: usize,
    ) -> Result<(), StorageError> {
        if matches!(self.mode, Mode::Page) && !system(table) {
            add(
                &mut self.tally.paged,
                &[(Metric::DocumentsRead, rows), (Metric::BytesRead, size)],
            );
        }
        self.rows(table, rows, size)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    pub(crate) fn paged_residual(&self) -> (usize, usize) {
        let Mode::Page = self.mode else {
            return self.residual();
        };
        let left =
            |metric: Metric| usize::try_from(self.tally.unused(metric)).unwrap_or(usize::MAX);
        (left(Metric::DocumentsRead), left(Metric::BytesRead))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn scans(&mut self, table: &str, id: &str) -> bool {
        let ids = self.points.entry_ref(table).or_default();
        let new = !ids.contains(id);
        ids.get_or_insert_with(id, str::to_owned);
        new
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn point(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let new = usize::from(self.scans(table, id));
        self.tally.charge(&[(Metric::DatabaseQueries, new)])
    }

    /// docs/spec/runtime/meta.yaml, Nested
    pub(crate) fn arguments(&mut self, job: &str) -> Result<(), StorageError> {
        self.point(ARGS, job)
    }

    /// docs/spec/runtime/meta.yaml, Nested
    fn loads(&mut self, caller: &str, name: &str) -> Result<bool, StorageError> {
        self.scans(MODULES, module(caller));
        let new = self.scans(MODULES, module(name));
        self.tally
            .charge(&[(Metric::DatabaseQueries, usize::from(new))])?;
        Ok(new)
    }

    /// docs/spec/runtime/meta.yaml, Nested, Stale; docs/spec/mutations/nested.yaml, Seated
    pub(crate) fn turned(
        &mut self,
        caller: &str,
        name: &str,
        stale: bool,
    ) -> Result<bool, StorageError> {
        if name.starts_with(COMPONENT) {
            return Ok(false);
        }
        if !stale {
            self.foreseen(Ok(()), |foresees, tally| {
                foresees.seat(tally)?;
                foresees.mixed(tally)
            })?;
        }
        self.loads(caller, name)
    }

    /// docs/spec/runtime/meta.yaml, Load
    pub(crate) fn apart(&mut self, name: &str, load: usize) -> Result<(), StorageError> {
        self.scans(MODULES, module(name));
        self.tally.charge(&[(Metric::DatabaseQueries, load)])
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn walked(&mut self) -> (Walked, Walked) {
        (mem::take(&mut self.walked), mem::take(&mut self.proved))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn meet(
        &mut self,
        table: &str,
        whole: bool,
        written: &mut dyn FnMut(&str) -> Result<bool, StorageError>,
    ) -> Result<Proves, StorageError> {
        let Met::Free(free) = &mut self.met else {
            return Ok(Proves::Nothing);
        };
        let free = free.contains(table) || !written(table)? && free.insert(table.to_owned());
        if !free {
            self.met = Met::Written;
        }
        Ok(match (whole, free) {
            (true, _) => Proves::Whole,
            (false, true) => Proves::Unmet,
            (false, false) => Proves::Nothing,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn range(
        &mut self,
        table: &str,
        index: &str,
        interval: &Interval,
    ) -> Result<(), StorageError> {
        let merged = joined(self.spans.spans(table, index), interval);
        let used = &mut self.tally.used[Metric::DatabaseQueries.at()];
        *used = used.saturating_sub(merged as u64);
        self.tally.charge(&[(Metric::DatabaseQueries, 1)])
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn walk(
        &mut self,
        table: &str,
        (index, filter): (&str, &str),
        interval: &Interval,
        proved: Option<(&Interval, Proves)>,
    ) {
        let walk = if filter.is_empty() {
            Cow::Borrowed(index)
        } else {
            Cow::Owned(format!("{index}\0{filter}"))
        };
        joined(self.walked.spans(table, &walk), interval);
        let proved = proved.filter(|(_, proves)| match proves {
            Proves::Whole => true,
            Proves::Unmet => matches!(self.met, Met::Free(_)),
            Proves::Nothing => false,
        });
        if let Some((proved, _)) = proved {
            joined(self.proved.spans(table, &walk), proved);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn write(&mut self, size: usize) -> Result<(), StorageError> {
        self.tally
            .charge(&[(Metric::DocumentsWritten, 1), (Metric::BytesWritten, size)])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn schedule(
        &mut self,
        caller: &str,
        name: &str,
        id: &str,
        args: &Value,
    ) -> Result<(), StorageError> {
        self.foreseen(Ok(()), Foresees::mixed)?;
        let size = args.size() + 2;
        // docs/spec/runtime/meta.yaml, Nested
        let read = self.scans(SCHEDULED, module(name));
        let new = self.loads(caller, name)?;
        self.tally
            .predict(&[(Metric::DatabaseQueries, usize::from(read && !new))])?;
        self.tally.spend(&[
            (Metric::FunctionsScheduled, 1),
            (Metric::ScheduledFunctionArgsBytes, size),
        ])?;
        self.scans(JOBS, id);
        self.scans(ARGS, id);
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn stored(&mut self, size: usize) -> Result<(), StorageError> {
        self.tally
            .spend(&[(Metric::FilesWritten, 1), (Metric::FileWriteBytes, size)])?;
        self.foreseen(Ok(()), |foresees, tally| {
            foresees.mixed(tally)?;
            tally.predict(&[
                (Metric::DocumentsRead, 1),
                (Metric::BytesRead, Limits::UPLOAD_BYTES_READ),
                (Metric::DatabaseQueries, 1),
            ])
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn fetched(&mut self, size: usize) -> Result<(), StorageError> {
        self.tally
            .spend(&[(Metric::FilesRead, 1), (Metric::FileReadBytes, size)])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Uncharged, Load
    pub(crate) fn stale(&self) -> Self {
        let mut meter = Self::new(self.tally.bounds);
        meter.tally.limits = self.tally.limits;
        meter.tally.handed = self.tally.handed;
        meter.tally.handed[Metric::DatabaseQueries.at()] = u64::MAX;
        let scheduled = Metric::FunctionsScheduled.at()..Metric::FilesWritten.at();
        meter.tally.used[scheduled.clone()].copy_from_slice(&self.tally.used[scheduled]);
        let files = Metric::FilesRead.at()..COUNT;
        meter.tally.used[files.clone()].copy_from_slice(&self.tally.used[files]);
        meter
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn metrics(&self) -> Value {
        let mut out = value::Object::new();
        for metric in METRICS {
            let limit = self.tally.limits[metric.at()].min(self.tally.handed[metric.at()]);
            let left = if limit == u64::MAX {
                f64::INFINITY
            } else {
                self.tally.left(metric) as f64
            };
            let mut pair = value::Object::new();
            pair.insert("used", Value::Float64(self.tally.used[metric.at()] as f64));
            pair.insert("remaining", Value::Float64(left));
            out.insert(metric.name(), Value::Object(pair));
        }
        Value::Object(out)
    }
}
