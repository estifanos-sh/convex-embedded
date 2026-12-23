//! docs/spec/runtime/dispatch.yaml, Metered, Foreseen; docs/spec/runtime/meta.yaml, Members; docs/spec/runtime/limits/local.yaml, Metered

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::{Call, Checkpoint, File};
use storage::{ColValue, RunMerged, StorageError};
use value::{Large, Limits, Minted, Value};

/// docs/spec/runtime/meta.yaml, Nested
pub(crate) const JOBS: &str = "_scheduled_functions";
/// docs/spec/runtime/meta.yaml, Nested
pub(crate) const FILES: &str = "_storage";
/// docs/spec/runtime/meta.yaml, Nested
const ARGS: &str = "_scheduled_functions/args";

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

/// docs/spec/runtime/dispatch.yaml, Foreseen
const COMPONENT: &str = "_component/";

/// docs/spec/runtime/meta.yaml, Nested
const MODULES: &str = "_modules";

/// docs/spec/runtime/meta.yaml, Nested
const SCHEDULED: &str = "_modules/scheduled";

/// docs/spec/runtime/dispatch.yaml, Foreseen
const LINEAGES: &str = "_component/embedded/fields:lineages";
/// docs/spec/runtime/dispatch.yaml, Foreseen
const NAMED: &str = "_component/embedded/fields:named";
/// docs/spec/runtime/dispatch.yaml, Foreseen
const COLLECT: &str = "_component/embedded/fields:collect";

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

    /// docs/spec/runtime/dispatch.yaml, Metered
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

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn named(message: &str) -> Option<Self> {
        METRICS
            .into_iter()
            .find(|metric| message.contains(&metric.text(metric.limit())))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn text(self, limit: u64) -> String {
        match self {
            Self::DocumentsRead => {
                format!(
                    "Too many documents read in a single function execution (limit: {limit}). {OVER_LIMIT_HELP}"
                )
            }
            Self::DatabaseQueries => {
                format!(
                    "Too many reads in a single function execution (limit: {limit}). {OVER_LIMIT_HELP}"
                )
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

const fn field(name: &str, value: usize) -> usize {
    name.len() + 1 + value
}

const fn string(len: usize) -> usize {
    2 + len
}

/// docs/spec/runtime/limits/transactions.yaml, Carried
fn framed(frame: &[Call], depth: usize) -> usize {
    field(
        "frame",
        2 + frame
            .get(depth..)
            .unwrap_or_default()
            .iter()
            .map(|call| 3 + field("function", string(call.function.len())) + field("index", 9))
            .sum::<usize>(),
    )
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
    pub(crate) const FIRST: Self = Self {
        key: Vec::new(),
        side: -1,
    };
    pub(crate) const LAST: Self = Self {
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

    /// docs/spec/runtime/dispatch.yaml, Ends
    pub(crate) fn follows(&self, key: &[ColValue]) -> bool {
        for (at, part) in self.key.iter().enumerate() {
            let held = key.get(at).unwrap_or(&ColValue::Undefined);
            match part.compare(held) {
                Ordering::Equal => {}
                compared => return compared == Ordering::Greater,
            }
        }
        self.side > 0
    }
}

/// docs/spec/runtime/dispatch.yaml, Metered
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub(crate) read: usize,
    pub(crate) written: usize,
}

/// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    written: [u64; 6],
    unseated: bool,
    holds: usize,
    credits: usize,
    born: usize,
    sittings: usize,
    placed: usize,
    blocks: usize,
}

/// docs/spec/fields/log.yaml, Hold, Snapshot
#[derive(Clone, Copy)]
enum Settles {
    /// docs/spec/fields/log.yaml, Hold
    Pure(usize),
    /// docs/spec/fields/log.yaml, Snapshot
    Read(usize),
}

/// docs/spec/fields/log.yaml, Snapshot
#[derive(Clone, Copy)]
enum Settled {
    Held(usize),
    Written,
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
pub(crate) struct Credit {
    row: (String, String),
    hold: Option<(usize, Settles)>,
}

/// docs/spec/fields/log.yaml, Hold
#[derive(Default, Clone, Copy)]
enum Record {
    #[default]
    Pure,
    Mixed,
}

/// docs/spec/fields/log.yaml, Born
struct Hold {
    table: String,
    id: String,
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

impl Hold {
    /// docs/spec/fields/log.yaml, Snapshot
    fn row(&self) -> usize {
        match self.settles {
            Some(Settles::Read(row)) => usize::from(!self.born) * row,
            Some(Settles::Pure(_)) | None => 0,
        }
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

/// docs/spec/runtime/dispatch.yaml, Foreseen
type Seats = FxHashMap<String, FxHashMap<String, (usize, bool)>>;

type Rows = FxHashMap<String, FxHashSet<String>>;
/// docs/spec/fields/log.yaml, Born; docs/spec/runtime/dispatch.yaml, Foreseen
pub(crate) type Born = FxHashMap<(String, String), usize>;

/// docs/spec/runtime/dispatch.yaml, Foreseen
#[derive(Default)]
struct Frame {
    held: Rows,
    wrote: Rows,
    named: FxHashSet<String>,
    unnamed: FxHashSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pass_rows: usize,
    pass_bytes: usize,
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
type Added = [usize; 3];

/// docs/spec/runtime/dispatch.yaml, Foreseen
type Reach<'a> = dyn FnMut(&mut FxHashSet<String>, &mut Added) -> Result<(), StorageError> + 'a;

/// docs/spec/runtime/dispatch.yaml, Foreseen
#[derive(Default)]
struct Written {
    fields: FxHashSet<Arc<str>>,
    held: usize,
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
type Seen = FxHashMap<String, FxHashMap<String, Written>>;

/// docs/spec/runtime/dispatch.yaml, Foreseen
fn prefix(id: &str) -> u64 {
    match Minted::decode(id)
        .as_ref()
        .map(|minted| minted.bits.as_chunks::<8>().0)
    {
        Some(&[prefix, _]) => u64::from_be_bytes(prefix),
        _ => 0,
    }
}

/// docs/spec/fields/lineage.yaml, Filed
fn counted(id: &str) -> Option<(u64, u64)> {
    match Minted::decode(id)
        .as_ref()
        .map(|minted| minted.bits.as_chunks::<8>().0)
    {
        Some(&[prefix, counter]) => Some((u64::from_be_bytes(prefix), u64::from_be_bytes(counter))),
        _ => None,
    }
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

/// docs/spec/runtime/meta.yaml, Nested
fn module(name: &str) -> &str {
    name.split_once(':').map_or(name, |(module, _)| module)
}

/// docs/spec/runtime/dispatch.yaml, Foreseen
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
#[optimize(size)]
#[inline(never)]
fn missing() -> StorageError {
    StorageError::Invariant("a meter entry made a moment ago is gone".to_owned())
}

/// docs/spec/mutations/nested.yaml, Seated
#[derive(Default)]
struct Replay {
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    prefixes: FxHashMap<u64, usize>,
    /// docs/spec/fields/lineage.yaml, Filed
    tails: FxHashMap<(String, u64), Tail>,
    /// docs/spec/fields/lineage.yaml, Filed; docs/spec/runtime/dispatch.yaml, Foreseen
    blocks: Vec<Opened>,
    /// docs/spec/fields/log.yaml, Born
    born: Born,
    /// docs/spec/sync/keys.yaml, Borne
    sittings: Vec<crate::sealer::Seat>,
    /// docs/spec/fields/log.yaml, Hold
    fenced: FxHashSet<(String, String)>,
    /// docs/spec/fields/log.yaml, Snapshot
    settled: FxHashMap<(String, String), Settled>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    credits: Vec<Credit>,
    /// docs/spec/fields/log.yaml, Hold
    record: Record,
    fields: Seen,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    rows: usize,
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
    frames: Vec<Frame>,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    answering: Option<Frame>,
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

/// docs/spec/runtime/limits/transactions.yaml, Query; docs/spec/runtime/limits/transactions.yaml, Replay
#[expect(
    clippy::large_enum_variant,
    reason = "the meter held its replay inline as an Option; a box adds an allocation to every replicated run"
)]
enum Mode {
    Plain,
    Page,
    Replay(Replay),
}

impl Mode {
    const fn replay(&self) -> Option<&Replay> {
        match self {
            Self::Replay(replay) => Some(replay),
            Self::Plain | Self::Page => None,
        }
    }

    const fn replay_mut(&mut self) -> Option<&mut Replay> {
        match self {
            Self::Replay(replay) => Some(replay),
            Self::Plain | Self::Page => None,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Ends
fn joined(spans: &mut BTreeMap<End, End>, interval: &Interval) -> i64 {
    let mut lower = interval.lower.clone();
    let mut upper = interval.upper.clone();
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
        if let Some(ends) = spans.remove(&at)
            && ends.order(&upper) == Ordering::Greater
        {
            upper = ends;
        }
        if at.order(&lower) == Ordering::Less {
            lower = at;
        }
    }
    spans.insert(lower, upper);
    merged
}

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
type Alone<'a> = &'a mut dyn FnMut(&str, Option<&ColValue>) -> Result<bool, StorageError>;

/// docs/spec/queries/watches.yaml, Rebuilt
#[derive(Clone, Default)]
pub(crate) struct Walked(FxHashMap<String, FxHashMap<String, BTreeMap<End, End>>>);

impl Walked {
    pub(crate) fn join(&mut self, other: Self) {
        for (table, indexes) in other.0 {
            let held = self.0.entry(table).or_default();
            for (index, spans) in indexes {
                let held = held.entry(index).or_default();
                for (lower, upper) in spans {
                    joined(held, &Interval { lower, upper });
                }
            }
        }
    }

    pub(crate) fn tables(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn within(&self, base: &Self, alone: Alone<'_>) -> Result<bool, StorageError> {
        for (table, indexes) in &self.0 {
            for (index, spans) in indexes {
                let base = (base.0.get(table)).and_then(|base| base.get(index));
                for (lower, upper) in spans {
                    let covered = base
                        .and_then(|base| base.range(..=lower).next_back())
                        .is_some_and(|(_, ends)| ends >= upper);
                    let first = lower
                        .key
                        .first()
                        .filter(|first| upper.key.first() == Some(first));
                    if !covered && !alone(table, first)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }
}

pub(crate) struct Meter {
    /// docs/spec/runtime/meta.yaml, Nested
    used: [u64; COUNT],
    handed: [u64; COUNT],
    limits: [u64; COUNT],
    limited: bool,
    points: FxHashMap<String, FxHashSet<String>>,
    spans: FxHashMap<String, FxHashMap<String, BTreeMap<End, End>>>,
    /// docs/spec/queries/watches.yaml, Rebuilt
    walked: Walked,
    proved: Walked,
    met: Met,
    mode: Mode,
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    predicted: [u64; COUNT],
    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    paged: [u64; 2],
    /// docs/spec/runtime/dispatch.yaml, Foreseen
    loaded: FxHashSet<String>,
    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fields: usize,
}

impl Meter {
    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn new(limited: bool) -> Self {
        let mut limits = [u64::MAX; COUNT];
        if limited {
            for metric in METRICS {
                limits[metric.at()] = metric.limit();
            }
        }
        Self {
            used: [0; COUNT],
            handed: [u64::MAX; COUNT],
            limits,
            limited,
            points: FxHashMap::default(),
            spans: FxHashMap::default(),
            walked: Walked::default(),
            proved: Walked::default(),
            met: Met::Free(FxHashSet::default()),
            mode: Mode::Plain,
            predicted: [0; COUNT],
            paged: [0; 2],
            loaded: FxHashSet::default(),
            fields: 0,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    pub(crate) fn pages(&mut self) {
        for (metric, overhead) in [
            (Metric::DocumentsRead, Limits::PAGE_DOCUMENTS_READ),
            (Metric::BytesRead, Limits::PAGE_BYTES_READ),
            (Metric::DatabaseQueries, Limits::PAGE_INDEX_RANGES),
        ] {
            self.predicted[metric.at()] = overhead as u64;
        }
        self.mode = Mode::Page;
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay, Guarded; docs/spec/mutations/replay.yaml, Held
    pub(crate) fn replays(
        &mut self,
        args: &Value,
        held: Held,
        [context, fields, push, _, _]: [usize; 5],
    ) -> Result<(), StorageError> {
        self.mode = Mode::Replay(Replay::default());
        self.fields = fields;
        let stamped = usize::from(!held.epoch);
        let ancestry = usize::from(!held.answered);
        let filed = 3 * ancestry;
        let admit = Limits::START_INDEX_RANGES + stamped * Limits::STAMP_INDEX_RANGES;
        let [file_documents, file_bytes, file_ranges] = Self::file(admit, fields);
        for (metric, reserved) in [
            (
                Metric::DocumentsRead,
                Limits::REPLAY_DOCUMENTS_READ
                    + (filed + 2) * Limits::SETTLE_DOCUMENTS_READ
                    + file_documents,
            ),
            (
                Metric::BytesRead,
                Limits::REPLAY_BYTES_READ + (filed + 2) * Limits::SETTLE_BYTES_READ + file_bytes,
            ),
            (
                Metric::DatabaseQueries,
                push + Limits::LOAD_INDEX_RANGES
                    + admit.max(Self::reserved(fields))
                    + context
                    + (filed + 2) * Limits::SETTLE_INDEX_RANGES
                    + file_ranges,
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
        ] {
            self.predicted[metric.at()] = reserved as u64;
        }
        self.bound(&mut |looked, added| Self::mints(args, looked, added))
    }

    /// docs/spec/fields/lineage.yaml, Shared
    fn bound(&mut self, reach: &mut Reach<'_>) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let mut added = [0; 3];
        reach(&mut replay.bound, &mut added)?;
        if added == [0; 3] {
            return Ok(());
        }
        let load = self.lookup(NAMED);
        self.guarded(self.fields)?;
        self.predict(&[
            (Metric::DatabaseQueries, load + added[0]),
            (Metric::DocumentsRead, added[1]),
            (Metric::BytesRead, added[2]),
        ])
    }

    fn mints(
        value: &Value,
        looked: &mut FxHashSet<String>,
        added: &mut Added,
    ) -> Result<(), StorageError> {
        match value {
            Value::String(text) => Self::minted(text, looked, added),
            Value::Array(items) => {
                for item in items {
                    Self::mints(item, looked, added)?;
                }
            }
            Value::Object(fields) => {
                for (key, item) in fields.iter() {
                    Self::minted(key, looked, added);
                    Self::mints(item, looked, added)?;
                }
            }
            Value::Null
            | Value::Int64(_)
            | Value::Float64(_)
            | Value::Boolean(_)
            | Value::Bytes(_)
            | Value::CommitTs => {}
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen; docs/spec/fields/lineage.yaml, Shared
    fn minted(text: &str, looked: &mut FxHashSet<String>, added: &mut Added) {
        let Some(value::RowId::Minted { table, .. }) = value::RowId::decode(text) else {
            return;
        };
        if Minted::decode(text).is_some() && looked.insert(text.to_owned()) {
            added[0] += 1;
            added[1] += 1;
            added[2] += block(table.len());
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fn guarded(&self, context: usize) -> Result<(), StorageError> {
        let metric = Metric::DatabaseQueries;
        if Self::reserved(context) as u64 > self.spare(metric) {
            return Err(refuse(metric, self.limits[metric.at()]));
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/fields/log.yaml, Hold
    const fn file(admit: usize, fields: usize) -> [usize; 3] {
        [
            Limits::REPLAY_DOCUMENTS_READ + Limits::SETTLE_DOCUMENTS_READ + 1,
            Limits::REPLAY_BYTES_READ + Limits::SETTLE_BYTES_READ + Limits::DOCUMENT_BYTES,
            Self::reserved(fields) + admit + Limits::SETTLE_INDEX_RANGES + 1,
        ]
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    const fn reserved(context: usize) -> usize {
        if context == 0 {
            Limits::CALL_INDEX_RANGES
        } else {
            context
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fn lookup(&mut self, name: &str) -> usize {
        match Self::load(&mut self.loaded, name) {
            0 => 0,
            load if self.fields == 0 => load,
            _ => self.fields,
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded
    fn load(loaded: &mut FxHashSet<String>, name: &str) -> usize {
        if loaded.contains(name) {
            return 0;
        }
        loaded.insert(name.to_owned());
        Limits::LOAD_INDEX_RANGES
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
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

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn born(&self) -> Option<(&Born, &[crate::sealer::Seat])> {
        self.mode
            .replay()
            .map(|replay| (&replay.born, replay.sittings.as_slice()))
    }

    /// docs/spec/sync/keys.yaml, Borne
    pub(crate) fn seated(&mut self, seat: crate::sealer::Seat) {
        if let Some(replay) = self.mode.replay_mut() {
            replay.sittings.push(seat);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Replay; docs/spec/sync/keys.yaml, Borne
    pub(crate) fn rooted(&mut self, roots: usize) -> Result<(), StorageError> {
        let ranges = roots * Limits::ROOT_INDEX_RANGES;
        self.predict(&[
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
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        if table.starts_with('_') {
            return Ok(());
        }
        let nested = usize::from(replay.frames.len() > 1);
        slot(&mut Self::frame(replay)?.wrote, table)?.insert(id.to_owned());
        let order = replay.born.len();
        replay.born.insert((table.to_owned(), id.to_owned()), order);
        self.mixed()?;
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        // docs/spec/runtime/dispatch.yaml, Foreseen
        let minter = match replay.prefixes.entry(prefix(id)) {
            Entry::Occupied(_) => 0,
            Entry::Vacant(vacant) => {
                vacant.insert(order);
                1
            }
        };
        let mint = block(table.len());
        // docs/spec/fields/lineage.yaml, Filed
        let (opened, started) = match counted(id) {
            Some((reached, counter)) => {
                let key = (table.to_owned(), reached);
                let prior = replay.tails.get(&key).copied();
                let (opened, started, tail) = match prior {
                    Some(tail) if tail.next == counter && tail.room > 0 => (
                        0,
                        0,
                        Tail {
                            next: counter.saturating_add(1),
                            room: tail.room - 1,
                        },
                    ),
                    Some(tail) if tail.next == counter => (
                        0,
                        1,
                        Tail {
                            next: counter.saturating_add(1),
                            room: Limits::MINT_BLOCK - 1,
                        },
                    ),
                    _ => (
                        1,
                        1,
                        Tail {
                            next: counter.saturating_add(1),
                            room: Limits::MINT_BLOCK - 1,
                        },
                    ),
                };
                replay.tails.insert(key.clone(), tail);
                replay.blocks.push(Opened {
                    key,
                    prior,
                    cost: [
                        (Metric::DocumentsRead, opened),
                        (Metric::BytesRead, opened * mint),
                        (Metric::DatabaseQueries, opened),
                        (Metric::DocumentsWritten, started),
                        (Metric::BytesWritten, started * mint),
                    ],
                });
                (opened, started)
            }
            None => (1, 1),
        };
        self.predict(&[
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
        if self.mode.replay().is_none() || table.starts_with('_') {
            return Ok(());
        }
        if fenced && !deferred {
            self.fence(table, id)?;
        }
        if !deferred {
            self.mixed()?;
        }
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let frame = Self::frame(replay)?;
        slot(&mut frame.wrote, table)?.insert(id.to_owned());
        slot(&mut frame.held, table)?.insert(id.to_owned());
        self.merged(table, id, size, merged, deferred)
    }

    /// docs/spec/fields/log.yaml, Hold
    fn fence(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let row = (table.to_owned(), id.to_owned());
        if replay.born.contains_key(&row) || !replay.fenced.insert(row) {
            return Ok(());
        }
        if replay.fenced.len() % FENCED == 1 {
            self.predict(&FENCES)?;
        }
        self.predict(&FENCE)
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn frame(replay: &mut Replay) -> Result<&mut Frame, StorageError> {
        if replay.frames.is_empty() {
            replay.frames.push(Frame::default());
        }
        replay.frames.last_mut().ok_or_else(missing)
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
        if !merged.is_empty() {
            self.bound(&mut |looked, added| {
                Self::minted(id, looked, added);
                Ok(())
            })?;
        }
        for RunMerged {
            field,
            containers,
            held,
            keyed: _,
        } in merged
        {
            let Some(replay) = self.mode.replay_mut() else {
                return Ok(());
            };
            let seat = slot(slot(&mut replay.seats, table)?, id)?;
            *seat = (seat.0.max(size), seat.1 || deferred);
            let seen = slot(slot(&mut replay.fields, table)?, id)?;
            let second = seen.fields.is_empty() && {
                replay.rows += 1;
                replay.rows > 1
            };
            if second {
                self.mixed()?;
            }
            let Some(replay) = self.mode.replay_mut() else {
                return Ok(());
            };
            let seen = slot(slot(&mut replay.fields, table)?, id)?;
            if !seen.fields.insert(Arc::clone(field)) {
                continue;
            }
            if *held {
                seen.held += 1;
                let row = (table.to_owned(), id.to_owned());
                let settles = (seen.held == 1 && !replay.settled.contains_key(&row)).then(|| {
                    replay
                        .settled
                        .insert(row, Settled::Held(replay.holds.len()));
                    match replay.record {
                        Record::Pure => Settles::Pure(size),
                        Record::Mixed => Settles::Read(size),
                    }
                });
                let hold = Hold {
                    table: table.to_owned(),
                    id: id.to_owned(),
                    field: Arc::clone(field),
                    once: replay.holds.is_empty(),
                    woke: seen.held == 1,
                    born: replay.born.contains_key(&(table.to_owned(), id.to_owned())),
                    settles,
                };
                let cost = hold.cost();
                replay.holds.push(hold);
                self.predict(&cost)?;
                continue;
            }
            replay.placed += 1;
            let fields = replay.placed;
            let born = Limits::BORN_INDEX_RANGES + containers * Limits::BORN_CONTAINER_INDEX_RANGES;
            // docs/spec/runtime/dispatch.yaml, Foreseen
            let first = usize::from(fields == 1);
            self.predict(&[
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
            ])?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Hold; docs/spec/runtime/dispatch.yaml, Foreseen
    fn mixed(&mut self) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        if matches!(replay.record, Record::Mixed) {
            return Ok(());
        }
        replay.record = Record::Mixed;
        let (mut rows, mut bytes) = (0, 0);
        for hold in &mut replay.holds {
            if let Some(Settles::Pure(row)) = hold.settles {
                hold.settles = Some(Settles::Read(row));
                let row = hold.row();
                rows += usize::from(row > 0);
                bytes += row;
            }
        }
        self.predict(&[(Metric::DocumentsRead, rows), (Metric::BytesRead, bytes)])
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

    /// docs/spec/mutations/nested.yaml, Seated
    fn seat(&mut self) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let seats = std::mem::take(&mut replay.seats);
        let mut patches = Vec::new();
        for (table, rows) in seats {
            for (id, (size, deferred)) in rows {
                if !deferred {
                    let reads = replay
                        .settled
                        .insert((table.clone(), id), Settled::Written)
                        .is_none();
                    patches.push((size, reads));
                }
            }
        }
        for (size, reads) in patches {
            self.patch(size, reads)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Collected; docs/spec/sync/keys.yaml, Gone
    pub(crate) fn deleted(
        &mut self,
        table: &str,
        id: &str,
        fields: usize,
        audience: bool,
    ) -> Result<(), StorageError> {
        self.mixed()?;
        if fields == 0 && !audience {
            return Ok(());
        }
        if fields > 0 {
            self.fence(table, id)?;
        }
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let frame = Self::frame(replay)?;
        let entry = 2
            + field("table", string(table.len()))
            + field("rowId", string(id.len()))
            + field("fields", 2 + fields * string(64));
        let first = usize::from(
            frame.pass_rows == 0
                || frame.pass_rows >= Limits::ARRAY_ITEMS
                || frame.pass_bytes + entry > Limits::DOCUMENT_BYTES - Limits::COMPONENT_ROW_BYTES,
        );
        if first == 1 {
            frame.pass_rows = 0;
            frame.pass_bytes = 0;
        }
        frame.pass_rows += 1;
        frame.pass_bytes += entry;
        let load = self.lookup(COLLECT);
        self.guarded(self.fields)?;
        self.predict(&[
            (Metric::DatabaseQueries, load),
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
    }

    /// docs/spec/fields/log.yaml, Snapshot; docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) fn credit(&mut self, table: &str, id: &str) -> bool {
        let Some(replay) = self.mode.replay_mut() else {
            return false;
        };
        let row = (table.to_owned(), id.to_owned());
        let at = match replay.settled.insert(row.clone(), Settled::Written) {
            Some(Settled::Held(at)) => at,
            Some(Settled::Written) => return false,
            None => {
                replay.credits.push(Credit { row, hold: None });
                return true;
            }
        };
        let Some(hold) = replay.holds.get_mut(at) else {
            return false;
        };
        let Some(settles) = hold.settles else {
            return false;
        };
        let read = hold.row();
        hold.settles = None;
        for (metric, unread) in Self::row_read(read) {
            let predicted = &mut self.predicted[metric.at()];
            *predicted = predicted.saturating_sub(unread);
        }
        replay.credits.push(Credit {
            row,
            hold: Some((at, settles)),
        });
        true
    }

    /// docs/spec/fields/log.yaml, Snapshot
    pub(crate) fn debit(&mut self) {
        let credit = self
            .mode
            .replay_mut()
            .and_then(|replay| replay.credits.pop());
        if let Some(credit) = credit {
            self.undo(credit);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    fn undo(&mut self, credit: Credit) {
        let Some(replay) = self.mode.replay_mut() else {
            return;
        };
        let Some((at, settles)) = credit.hold.filter(|&(at, _)| at < replay.holds.len()) else {
            replay.settled.remove(&credit.row);
            return;
        };
        replay.settled.insert(credit.row, Settled::Held(at));
        let Some(hold) = replay.holds.get_mut(at) else {
            return;
        };
        hold.settles = Some(settles);
        let read = hold.row();
        for (metric, again) in Self::row_read(read) {
            let predicted = &mut self.predicted[metric.at()];
            *predicted = predicted.saturating_add(again);
        }
    }

    /// docs/spec/fields/log.yaml, Snapshot
    const fn row_read(bytes: usize) -> [(Metric, u64); 2] {
        [
            (Metric::DocumentsRead, (bytes > 0) as u64),
            (Metric::BytesRead, bytes as u64),
        ]
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) fn held(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        slot(&mut Self::frame(replay)?.held, table)?.insert(id.to_owned());
        Ok(())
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
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let frame = Self::frame(replay)?;
        let named =
            checkpointed && matches!(value::RowId::decode(id), Some(value::RowId::Minted { .. }));
        let known =
            |frame: &Frame, id: &str| frame.named.contains(id) || frame.unnamed.contains(id);
        let mut asked: FxHashMap<&str, bool> = FxHashMap::default();
        if kept && !named && !known(frame, id) {
            asked.insert(id, moved);
        }
        for reference in references {
            if !known(frame, &reference.id) {
                asked.insert(&reference.id, reference.moved);
            }
        }
        if named && !frame.named.contains(id) {
            frame.named.insert(id.to_owned());
        }
        for (&asked, &moved) in &asked {
            let held = if moved {
                &mut frame.named
            } else if checkpointed {
                continue;
            } else {
                &mut frame.unnamed
            };
            if !held.contains(asked) {
                held.insert(asked.to_owned());
            }
        }
        let rows = asked.len();
        if rows == 0 {
            return Ok(());
        }
        let mut ranges = 0;
        for asked in asked.into_keys() {
            if !replay.looked.contains(asked) {
                replay.looked.insert(asked.to_owned());
                ranges += 1;
            }
        }
        let load = self.lookup(LINEAGES);
        self.guarded(self.fields)?;
        self.predict(&[
            (
                Metric::DatabaseQueries,
                load + ranges * Limits::ADDRESS_INDEX_RANGES,
            ),
            (Metric::DocumentsRead, rows),
            (Metric::BytesRead, rows * Limits::LINEAGE_BYTES_READ),
        ])
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded; docs/spec/runtime/meta.yaml, Nested; docs/spec/mutations/nested.yaml, Seated
    /// docs/spec/runtime/limits/transactions.yaml, Carried
    pub(crate) fn sent(&self, name: &str, arguments: usize) -> Result<(), StorageError> {
        if self.limited
            && !name.starts_with(COMPONENT)
            && arguments > Limits::FUNCTION_ARGUMENT_BYTES
        {
            return Err(too_large(name, arguments));
        }
        Ok(())
    }

    pub(crate) fn called(
        &mut self,
        name: &str,
        mutation: bool,
        context: usize,
        turned: bool,
        budget: Option<&[(Metric, u64)]>,
    ) -> Result<Option<[u64; COUNT]>, StorageError> {
        if matches!(self.mode, Mode::Plain) {
            return Ok(budget.map(|budget| self.within(budget)));
        }
        let component = name.starts_with(COMPONENT);
        let replaying = self.mode.replay().is_some();
        self.guarded(context)?;
        let load = Self::load(&mut self.loaded, name).saturating_sub(usize::from(turned));
        self.predict(&[(Metric::DatabaseQueries, load + context)])?;
        if replaying && mutation && component {
            self.predict(&[
                (Metric::DocumentsRead, 1),
                (Metric::BytesRead, Limits::COMPONENT_ROW_BYTES),
                (Metric::DocumentsWritten, 1),
                (Metric::BytesWritten, Limits::COMPONENT_ROW_BYTES),
            ])?;
        }
        if !component && let Some(replay) = self.mode.replay_mut() {
            Self::frame(replay)?;
            replay.frames.push(Frame::default());
        }
        Ok(budget.map(|budget| self.within(budget)))
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn attempted(&mut self) {
        if let Some(frame) = self
            .mode
            .replay_mut()
            .and_then(|replay| replay.frames.last_mut())
        {
            frame.unnamed.clear();
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn unstarted(&mut self, name: &str) {
        if name.starts_with(COMPONENT) {
            return;
        }
        if let Some(replay) = self.mode.replay_mut()
            && replay.frames.len() > 1
        {
            replay.frames.pop();
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn answered(&mut self, name: &str) -> Result<(), StorageError> {
        if name.starts_with(COMPONENT) {
            return Ok(());
        }
        self.seat()
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn adopted(&mut self, name: &str) -> Result<(), StorageError> {
        if name.starts_with(COMPONENT) {
            return Ok(());
        }
        if let Some(replay) = self.mode.replay_mut()
            && let Some(answered) = replay.answering.take()
        {
            let caller = Self::frame(replay)?;
            for (table, ids) in answered.wrote {
                let held = slot(&mut caller.held, &table)?;
                for id in &ids {
                    held.remove(id);
                }
                slot(&mut caller.wrote, &table)?.extend(ids);
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Nested, Foreseen
    pub(crate) fn returned(&mut self, name: &str) {
        if name.starts_with(COMPONENT) {
            return;
        }
        if let Some(replay) = self.mode.replay_mut() {
            replay.answering = if replay.frames.len() > 1 {
                replay.frames.pop()
            } else {
                None
            };
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    pub(crate) fn carries(&self, name: &str, bytes: usize) -> Option<String> {
        (self.mode.replay().is_some() && bytes > Limits::FUNCTION_ARGUMENT_BYTES)
            .then(|| arguments_text(name, bytes))
    }

    /// docs/spec/runtime/dispatch.yaml, Harness, Foreseen
    #[cfg(feature = "counters")]
    pub(crate) fn predicted() -> Result<crate::Predicted, StorageError> {
        let mut replay = Self::new(true);
        replay.replays(
            &Value::Null,
            Held {
                epoch: true,
                answered: true,
            },
            [0; 5],
        )?;
        let mut page = Self::new(true);
        page.pages();
        let spent = |meter: &Self, metric: Metric| meter.predicted[metric.at()];
        let reserved = |metric: Metric| page.predicted[metric.at()];
        Ok(crate::Predicted {
            replay: [
                spent(&replay, Metric::DatabaseQueries),
                spent(&replay, Metric::DocumentsRead),
                spent(&replay, Metric::BytesRead),
                spent(&replay, Metric::DocumentsWritten),
            ],
            page: [
                reserved(Metric::DatabaseQueries),
                reserved(Metric::DocumentsRead),
                reserved(Metric::BytesRead),
            ],
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Harness, Foreseen
    #[cfg(feature = "counters")]
    pub(crate) fn nesting(calls: usize, size: usize, context: usize) -> Result<u64, StorageError> {
        const WRITE: &str = "ceilings:write";
        let mut replay = Self::new(true);
        replay.replays(
            &Value::Null,
            Held {
                epoch: true,
                answered: true,
            },
            [context, 0, 0, 0, 0],
        )?;
        let merged = [RunMerged {
            field: Arc::from("body"),
            containers: 0,
            held: true,
            keyed: false,
        }];
        for at in 0..calls {
            let id = format!("nests:{at}");
            replay.called(WRITE, true, context, false, None)?;
            replay.point("nests", &id)?;
            replay.rewritten("nests", &id, size, &merged, false, true)?;
            replay.returned(WRITE);
            replay.answered(WRITE)?;
        }
        let ranges = Metric::DatabaseQueries.at();
        Ok(replay.used[ranges] + replay.predicted[ranges])
    }

    /// docs/spec/runtime/dispatch.yaml, Harness, Foreseen
    #[cfg(feature = "counters")]
    pub(crate) fn rewound(seated: bool) -> Result<[usize; 2], StorageError> {
        const WRITE: &str = "ceilings:write";
        const ID: &str = "nests:0";
        let mut replay = Self::new(true);
        replay.replays(
            &Value::Null,
            Held {
                epoch: true,
                answered: true,
            },
            [0; 5],
        )?;
        let merged = [RunMerged {
            field: Arc::from("body"),
            containers: 0,
            held: true,
            keyed: false,
        }];
        let mark = replay.mark();
        replay.called(WRITE, true, 0, false, None)?;
        replay.inserted("nests", ID, 64, false)?;
        if seated {
            replay.merged("nests", ID, Limits::BYTES_WRITTEN, &merged, false)?;
        }
        replay.returned(WRITE);
        if replay.answered(WRITE).is_ok() == seated {
            return Err(StorageError::Invariant(
                "the harness's call refused at another step".to_owned(),
            ));
        }
        replay.rewind(mark);
        let replay = replay.mode.replay().ok_or_else(missing)?;
        Ok([replay.born.len(), replay.prefixes.len()])
    }

    /// docs/spec/runtime/dispatch.yaml, Harness, Foreseen; docs/spec/fields/lineage.yaml, Filed
    #[cfg(feature = "counters")]
    pub(crate) fn thrown() -> Result<[u64; 2], StorageError> {
        const WRITE: &str = "ceilings:write";
        let mut replay = Self::new(true);
        replay.replays(
            &Value::Null,
            Held {
                epoch: true,
                answered: true,
            },
            [0; 5],
        )?;
        let id = |counter: u64| {
            let mut bits = [0; 16];
            bits[8..].copy_from_slice(&counter.to_be_bytes());
            Minted {
                table: "nests",
                bits,
            }
            .text()
        };
        for counter in 0..Limits::MINT_BLOCK as u64 {
            replay.inserted("nests", &id(counter), 64, false)?;
        }
        let written = [Metric::DocumentsWritten, Metric::BytesWritten];
        let before = written.map(|metric| replay.predicted[metric.at()]);
        let mark = replay.mark();
        replay.called(WRITE, true, 0, false, None)?;
        replay.inserted("nests", &id(Limits::MINT_BLOCK as u64), 64, false)?;
        replay.returned(WRITE);
        replay.rewind(mark);
        let mut stranded = [0; 2];
        for ((left, metric), was) in stranded.iter_mut().zip(written).zip(before) {
            *left = replay.predicted[metric.at()].abs_diff(was);
        }
        Ok(stranded)
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
    pub(crate) const fn replaying(&self) -> bool {
        self.mode.replay().is_some()
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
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
            unseated: self
                .mode
                .replay()
                .is_none_or(|replay| replay.seats.is_empty()),
            holds: self
                .mode
                .replay()
                .map_or_default(|replay| replay.holds.len()),
            credits: self
                .mode
                .replay()
                .map_or_default(|replay| replay.credits.len()),
            born: self
                .mode
                .replay()
                .map_or_default(|replay| replay.born.len()),
            sittings: self
                .mode
                .replay()
                .map_or_default(|replay| replay.sittings.len()),
            placed: self.mode.replay().map_or_default(|replay| replay.placed),
            blocks: self
                .mode
                .replay()
                .map_or_default(|replay| replay.blocks.len()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Foreseen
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
        if let Some(replay) = self.mode.replay_mut() {
            if let Some(thrown) = replay.answering.take() {
                for (table, ids) in thrown.wrote {
                    for id in ids {
                        let row = (table.clone(), id);
                        let Some(&order) = replay.born.get(&row).filter(|&&at| at >= mark.born)
                        else {
                            continue;
                        };
                        replay.born.remove(&row);
                        let reached = prefix(&row.1);
                        if replay.prefixes.get(&reached) == Some(&order) {
                            replay.prefixes.remove(&reached);
                        }
                    }
                }
            }
            // docs/spec/fields/lineage.yaml, Filed
            let kept = mark.blocks.min(replay.blocks.len());
            for opened in replay.blocks.drain(kept..).rev() {
                match opened.prior {
                    Some(tail) => replay.tails.insert(opened.key, tail),
                    None => replay.tails.remove(&opened.key),
                };
                for (metric, cost) in opened.cost {
                    let predicted = &mut self.predicted[metric.at()];
                    *predicted = predicted.saturating_sub(cost as u64);
                }
            }
            replay.sittings.truncate(mark.sittings);
            replay.placed = mark.placed;
            if mark.unseated {
                replay.seats.clear();
            }
            if let Some(caller) = replay.frames.last_mut() {
                caller.held.clear();
            }
            let kept = mark.holds.min(replay.holds.len());
            for hold in replay.holds.drain(kept..) {
                // docs/spec/runtime/dispatch.yaml, Foreseen
                let row = hold.row();
                for (metric, cost) in hold.cost() {
                    let kept = match metric {
                        Metric::DocumentsRead => usize::from(row > 0),
                        Metric::BytesRead => row,
                        _ => 0,
                    };
                    let predicted = &mut self.predicted[metric.at()];
                    *predicted = predicted.saturating_sub(cost.saturating_sub(kept) as u64);
                }
                if hold.settles.is_some() {
                    replay
                        .settled
                        .remove(&(hold.table.clone(), hold.id.clone()));
                }
                if let Some(seen) = replay
                    .fields
                    .get_mut(&hold.table)
                    .and_then(|rows| rows.get_mut(&hold.id))
                {
                    seen.fields.remove(&hold.field);
                    seen.held = seen.held.saturating_sub(1);
                    if seen.fields.is_empty() {
                        replay.rows -= 1;
                    }
                }
            }
        }
        // docs/spec/runtime/dispatch.yaml, Foreseen
        let undone = self.mode.replay_mut().map_or_else(Vec::new, |replay| {
            let kept = mark.credits.min(replay.credits.len());
            replay.credits.drain(kept..).rev().collect()
        });
        for credit in undone {
            self.undo(credit);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Nested
    fn charge(&mut self, cost: &[(Metric, i64)]) -> Result<(), StorageError> {
        for &(metric, added) in cost {
            let used = &mut self.used[metric.at()];
            *used = used.saturating_add_signed(added);
        }
        for &(metric, _) in cost {
            let handed = self.handed[metric.at()];
            if self.used[metric.at()] > handed {
                return Err(refuse(metric, handed));
            }
            self.check(metric)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn spare(&self, metric: Metric) -> u64 {
        self.limits[metric.at()]
            .saturating_sub(self.used[metric.at()].saturating_add(self.predicted[metric.at()]))
    }

    fn check(&self, metric: Metric) -> Result<(), StorageError> {
        let limit = self.limits[metric.at()];
        if self.used[metric.at()].saturating_add(self.predicted[metric.at()]) > limit {
            return Err(refuse(metric, limit));
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Nested
    fn left(&self, metric: Metric) -> u64 {
        self.spare(metric)
            .min(self.handed[metric.at()].saturating_sub(self.used[metric.at()]))
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn reserve(&self, cost: &[(Metric, u64)]) -> Result<(), StorageError> {
        for metric in METRICS {
            let added = cost
                .iter()
                .find(|(held, _)| *held == metric)
                .map_or_default(|(_, added)| *added);
            if added > self.left(metric) {
                let handed = self.handed[metric.at()];
                return Err(refuse(
                    metric,
                    if self.used[metric.at()].saturating_add(added) > handed {
                        handed
                    } else {
                        self.limits[metric.at()]
                    },
                ));
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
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

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn residual(&self) -> (usize, usize) {
        let left = |metric: Metric| usize::try_from(self.left(metric)).unwrap_or(usize::MAX);
        (left(Metric::DocumentsRead), left(Metric::BytesRead))
    }

    /// docs/spec/runtime/meta.yaml, Nested
    pub(crate) fn within(&mut self, budget: &[(Metric, u64)]) -> [u64; COUNT] {
        let held = self.handed;
        for &(metric, amount) in budget {
            let narrowed = self.used[metric.at()].saturating_add(amount);
            self.handed[metric.at()] = narrowed.min(held[metric.at()]);
        }
        held
    }

    pub(crate) fn restore(&mut self, handed: [u64; COUNT]) {
        self.handed = handed;
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn read(&mut self, table: &str, size: usize) -> Result<(), StorageError> {
        if table.starts_with('_') {
            return Ok(());
        }
        self.rows(table, 1, size)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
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

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    pub(crate) fn paged(
        &mut self,
        table: &str,
        rows: usize,
        size: usize,
    ) -> Result<(), StorageError> {
        if !matches!(self.mode, Mode::Page) {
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

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/limits/transactions.yaml, Query
    pub(crate) fn paged_residual(&self) -> (usize, usize) {
        if !matches!(self.mode, Mode::Page) {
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

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn point(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let new = self.scans(table, id)?;
        self.charge(&[(Metric::DatabaseQueries, i64::from(new))])
    }

    /// docs/spec/runtime/meta.yaml, Nested
    pub(crate) fn arguments(&mut self, job: &str) -> Result<(), StorageError> {
        self.point(ARGS, job)
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn scans(&mut self, table: &str, id: &str) -> Result<bool, StorageError> {
        let ids = slot(&mut self.points, table)?;
        let new = !ids.contains(id);
        if new {
            ids.insert(id.to_owned());
        }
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
        if !stale && self.mode.replay().is_some() {
            self.seat()?;
            self.mixed()?;
        }
        self.loads(caller, name)
    }

    /// docs/spec/runtime/meta.yaml, Load
    pub(crate) fn apart(&mut self, name: &str, load: usize) -> Result<(), StorageError> {
        self.scans(MODULES, module(name))?;
        self.charge(&[(
            Metric::DatabaseQueries,
            i64::try_from(load).unwrap_or(i64::MAX),
        )])
    }

    /// docs/spec/runtime/meta.yaml, Nested
    fn loads(&mut self, caller: &str, name: &str) -> Result<bool, StorageError> {
        self.scans(MODULES, module(caller))?;
        let new = self.scans(MODULES, module(name))?;
        self.charge(&[(Metric::DatabaseQueries, i64::from(new))])?;
        Ok(new)
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn walked(&mut self) -> (Walked, Walked) {
        (
            std::mem::take(&mut self.walked),
            std::mem::take(&mut self.proved),
        )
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
        let merged = joined(slot(slot(&mut self.spans, table)?, index)?, interval);
        self.charge(&[(Metric::DatabaseQueries, 1 - merged)])
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn walk(
        &mut self,
        table: &str,
        (index, filter): (&str, &str),
        interval: &Interval,
        proved: Option<(&Interval, Proves)>,
    ) -> Result<(), StorageError> {
        let walk = if filter.is_empty() {
            Cow::Borrowed(index)
        } else {
            Cow::Owned(format!("{index}\0{filter}"))
        };
        joined(slot(slot(&mut self.walked.0, table)?, &walk)?, interval);
        if let Some((proved, proves)) = proved
            && (proves == Proves::Whole
                || proves == Proves::Unmet && matches!(self.met, Met::Free(_)))
        {
            joined(slot(slot(&mut self.proved.0, table)?, &walk)?, proved);
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn write(&mut self, size: usize) -> Result<(), StorageError> {
        self.charge(&[
            (Metric::DocumentsWritten, 1),
            (
                Metric::BytesWritten,
                i64::try_from(size).unwrap_or(i64::MAX),
            ),
        ])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    pub(crate) fn schedule(
        &mut self,
        caller: &str,
        name: &str,
        id: &str,
        args: &Value,
    ) -> Result<(), StorageError> {
        self.mixed()?;
        let size = args.size() + 2;
        // docs/spec/runtime/meta.yaml, Nested
        let read = self.scans(SCHEDULED, module(name))?;
        let new = self.loads(caller, name)?;
        self.predict(&[(Metric::DatabaseQueries, usize::from(read && !new))])?;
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
        self.scans(JOBS, id)?;
        self.scans(ARGS, id)?;
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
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
        if self.mode.replay().is_none() {
            return Ok(());
        }
        self.mixed()?;
        self.predict(&[
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, Limits::UPLOAD_BYTES_READ),
            (Metric::DatabaseQueries, 1),
        ])
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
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

    /// docs/spec/runtime/dispatch.yaml, Metered; docs/spec/runtime/meta.yaml, Uncharged, Load
    pub(crate) fn stale(&self) -> Self {
        let mut meter = Self::new(self.limited);
        meter.limits = self.limits;
        meter.handed = self.handed;
        meter.handed[Metric::DatabaseQueries.at()] = u64::MAX;
        for metric in [
            Metric::FunctionsScheduled,
            Metric::ScheduledFunctionArgsBytes,
            Metric::FilesRead,
            Metric::FileReadBytes,
        ] {
            meter.used[metric.at()] = self.used[metric.at()];
        }
        meter
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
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
                    self.limits[held.at()].min(self.handed[held.at()]),
                    self.left(held),
                ),
            );
        }
        Value::Object(out)
    }
}
