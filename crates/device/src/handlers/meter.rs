//! What one transaction has read, written and scheduled, counted as convex-backend counts it and
//! refused where it refuses (`docs/laws/function-metadata.md`). A row is charged as an index yields
//! it, before any filter; a `get`, and each row a search returns, reads one point of its table's id
//! index; an index read files the keys it walked, and the index ranges counted are the disjoint
//! spans those leave per index; a write counts once whatever it rewrites, at its new document's
//! size; a scheduled function at its arguments' size. A local function's transaction never
//! reaches Convex, so its meter counts and refuses nothing past what its own nested calls'
//! `transactionLimits` ask (`docs/laws/identity.md`, Bounds).

use std::cmp::Ordering;

use rustc_hash::{FxHashMap, FxHashSet};
use storage::Refusal;
use storage::{ColValue, StorageError};
use value::{Limits, Value};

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
}

pub(crate) const METRICS: [Metric; 7] = [
    Metric::DocumentsRead,
    Metric::BytesRead,
    Metric::DatabaseQueries,
    Metric::DocumentsWritten,
    Metric::BytesWritten,
    Metric::FunctionsScheduled,
    Metric::ScheduledFunctionArgsBytes,
];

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
    StorageError::Inadmissible(Refusal::LimitExceeded, metric.text(limit))
}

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
            let ordered = a.encode_key().cmp(&b.encode_key());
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

#[derive(Clone)]
struct Span {
    lower: End,
    upper: End,
}

/// What a transaction may still read and write, in bytes.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub(crate) read: usize,
    pub(crate) written: usize,
}

/// The metrics a nested mutation's rollback restores: its writes and schedules.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    written: [u64; 4],
}

pub(crate) struct Meter {
    used: [u64; 7],
    limits: [u64; 7],
    limited: bool,
    points: FxHashMap<String, FxHashSet<String>>,
    spans: FxHashMap<(String, String), Vec<Span>>,
}

impl Meter {
    /// A meter held to Convex's limits when `limited`, else to none.
    pub(crate) fn new(limited: bool) -> Self {
        let mut limits = [u64::MAX; 7];
        if limited {
            for metric in METRICS {
                limits[metric.at()] = metric.limit();
            }
        }
        Self {
            used: [0; 7],
            limits,
            limited,
            points: FxHashMap::default(),
            spans: FxHashMap::default(),
        }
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
            ],
        }
    }

    pub(crate) fn rewind(&mut self, mark: Mark) {
        for (metric, used) in [
            Metric::DocumentsWritten,
            Metric::BytesWritten,
            Metric::FunctionsScheduled,
            Metric::ScheduledFunctionArgsBytes,
        ]
        .into_iter()
        .zip(mark.written)
        {
            self.used[metric.at()] = used;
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
        let limit = self.limits[metric.at()];
        if self.used[metric.at()] > limit {
            return Err(refuse(metric, limit));
        }
        Ok(())
    }

    /// Refuses, spending nothing, when `cost` would carry a metric past its limit.
    pub(crate) fn reserve(&self, cost: &[(Metric, u64)]) -> Result<(), StorageError> {
        for metric in METRICS {
            let added = cost
                .iter()
                .find(|(held, _)| *held == metric)
                .map_or(0, |(_, added)| *added);
            if self.used[metric.at()].saturating_add(added) > self.limits[metric.at()] {
                return Err(refuse(metric, self.limits[metric.at()]));
            }
        }
        Ok(())
    }

    /// What the transaction may still read and write, in bytes.
    pub(crate) fn room(&self) -> Room {
        let left = |metric: Metric| {
            usize::try_from(self.limits[metric.at()].saturating_sub(self.used[metric.at()]))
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
        let left = |metric: Metric| {
            usize::try_from(self.limits[metric.at()].saturating_sub(self.used[metric.at()]))
                .unwrap_or(usize::MAX)
        };
        (left(Metric::DocumentsRead), left(Metric::BytesRead))
    }

    /// Runs a nested call under `budget`: each metric it names may grow by at most that much past
    /// what the transaction has spent, never past the limit in force. Answers the limits to
    /// restore with [`Self::restore`].
    pub(crate) fn within(&mut self, budget: &[(Metric, u64)]) -> [u64; 7] {
        let held = self.limits;
        for &(metric, amount) in budget {
            let narrowed = self.used[metric.at()].saturating_add(amount);
            self.limits[metric.at()] = narrowed.min(self.limits[metric.at()]);
        }
        held
    }

    pub(crate) fn restore(&mut self, limits: [u64; 7]) {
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

    /// A point read of `id` in `table`: one read of its id index, charged once.
    pub(crate) fn point(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let ids = self.points.entry(table.to_owned()).or_default();
        if !ids.insert(id.to_owned()) {
            return Ok(());
        }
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
        let spans = self
            .spans
            .entry((table.to_owned(), index.to_owned()))
            .or_default();
        let mut span = Span {
            lower: interval.lower.clone().unwrap_or(End::FIRST),
            upper: interval.upper.clone().unwrap_or(End::LAST),
        };
        let low = spans.partition_point(|at| at.upper.order(&span.lower) == Ordering::Less);
        let mut end = low;
        while let Some(at) = spans.get(end) {
            if at.lower.order(&span.upper) == Ordering::Greater {
                break;
            }
            if at.lower.order(&span.lower) == Ordering::Less {
                span.lower = at.lower.clone();
            }
            if at.upper.order(&span.upper) == Ordering::Greater {
                span.upper = at.upper.clone();
            }
            end += 1;
        }
        let merged = i64::try_from(end - low).unwrap_or(i64::MAX);
        spans.splice(low..end, [span]);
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
        let metric = |used: u64, limit: u64| {
            let mut pair = value::Object::new();
            pair.insert("used", Value::Float64(used as f64));
            pair.insert(
                "remaining",
                Value::Float64(if limit == u64::MAX {
                    f64::INFINITY
                } else {
                    limit.saturating_sub(used) as f64
                }),
            );
            Value::Object(pair)
        };
        for held in METRICS {
            out.insert(
                held.name(),
                metric(self.used[held.at()], self.limits[held.at()]),
            );
        }
        for (name, limit) in [
            ("filesWritten", Limits::FILES_WRITTEN),
            ("fileWriteBytes", Limits::FILE_WRITE_BYTES),
            ("filesRead", Limits::FILES_READ),
            ("fileReadBytes", Limits::FILE_READ_BYTES),
        ] {
            let limit = if self.limited() {
                limit as u64
            } else {
                u64::MAX
            };
            out.insert(name, metric(0, limit));
        }
        Value::Object(out)
    }
}
