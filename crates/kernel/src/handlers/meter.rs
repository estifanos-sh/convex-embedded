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
use storage::push::{Call, Checkpoint, File};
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

/// The component's function the deployment looks a row's lineage up with.
const LINEAGES: &str = "_component/embedded/fields:lineages";
/// The component's function the deployment finds the hosted id of a minted one with.
const NAMED: &str = "_component/embedded/fields:named";
/// The component's function a run starts its collection pass with.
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
#[optimize(size)]
#[inline(never)]
fn refuse(metric: Metric, limit: u64) -> StorageError {
    StorageError::Exceeded(metric.text(limit))
}

/// convex-backend `udf/src/helpers.rs`: a call of `name` whose arguments measure `bytes`.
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
        "Arguments for {name} are too large (actual: {}, limit: {})",
        super::sized(bytes),
        super::sized(Limits::FUNCTION_ARGUMENT_BYTES)
    )
}

const fn field(name: &str, value: usize) -> usize {
    name.len() + 1 + value
}

const fn string(len: usize) -> usize {
    2 + len
}

/// `component/viewed.ts`, `frameValidator`: the calls of `frame` below the one that carries it.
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

/// `component/viewed.ts`, `checkpointValidator`, as a call `depth` calls deep carries it.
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

/// `server/batch.ts`, `filedValidator`, as a call `depth` calls deep carries it, its
/// `component/uploads.ts` `carriedValidator` with its storage id counted as empty.
pub(crate) fn filed(file: &File, depth: usize) -> usize {
    2 + field("ordinal", 9)
        + framed(&file.frame, depth)
        + field(
            "file",
            2 + field("storageId", string(0)) + field("sha256", string(44)) + field("size", 9),
        )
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

/// The metrics a nested mutation's rollback restores: its writes, schedules and files stored,
/// whether no seat was pending, as none is once an application call's own seat ran, and how many
/// held fields the replay was predicted to log and hold.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    written: [u64; 6],
    unseated: bool,
    holds: usize,
}

/// A held field the replay is predicted to log and hold: its row, and whether it was the record's
/// first, which carried the call's own reads and writes and its one wake of the rows it logs, its
/// row's first, which carried the ranges its fields share, and how it stands: a field of a row the
/// record's run inserted is bare, the push spending only its check's read of the row the insert
/// wrote, a document and no range, for the insert's own id range holds it
/// (docs/spec/fields/log.yaml, Born); and whether it is a map (`RunMerged`).
struct Hold {
    table: String,
    id: String,
    field: Arc<str>,
    once: bool,
    woke: bool,
    born: bool,
    keyed: usize,
    /// The bytes of its row's document, which the hold reads again on the row's first field and
    /// patches once a field, Convex measuring a patch's read of its row whole (`Bodied.bytes`): the
    /// read again always, for the device cannot know whether the deployment's run leaves a seat
    /// over the row, which the hold reads only by its patches (`Folds.reads`). What the hold writes
    /// is held back by no one: a hold that would leave its call too little written logs its fields
    /// for the settle instead (docs/spec/fields/log.yaml, Holding).
    row: usize,
}

/// docs/spec/runtime/limits/transactions.yaml, Replay: the range a held field's hold reads alone,
/// its log past its control's cursor. `Meter.LOGGED` (`component/meter.ts`) is the same.
const LOGGED: usize = 1;

/// docs/spec/runtime/limits/transactions.yaml, Replay: what a started field's hold reads past an
/// unstarted one's (docs/spec/fields/log.yaml, Started): its control, by its field and again by its
/// `_id` as the hold patches it (convex-backend `patch_inner` reads through `get_inner`), and a
/// map's entries once more (`Meter.RESUMED`, `component/meter.ts`). The deployment may have collected a start since any
/// answer the device holds (docs/spec/fields/log.yaml, Collected), so the device holds back both
/// stands' most: these ranges, and the start's documents. An unstarted row's check reads its
/// controls again in the transaction (`Meter.UNSTARTED`), which a field of the row, holding
/// `RESUMED_FIELD` as large, already holds back; the hold's read of the row
/// (`Limits::HELD_ROW_INDEX_RANGES`) is the run's own patch of it, which this meter charged as it
/// wrote the row (`Meter.written`), Convex counting a document once a transaction.
const RESUMED_FIELD: usize = 2;
const RESUMED_KEYED: usize = 1;

/// docs/spec/runtime/limits/transactions.yaml, Replay: what a hold folding its row's own records
/// reads once a row past its fields', the row's control, whether the row's settle narrows or
/// failed, held on the row's first field (`Meter.NARROWED`, `component/meter.ts`).
const NARROWED: usize = 1;

/// docs/spec/fields/log.yaml, Holding: what the trial of a held row's hold reads past the context
/// of the component's `chunks` module its call spends, a call of `chunks/hold` that throws what it
/// found: the field's heads by field and by id, its rows past the cursor and the row's control
/// (`bench/oracle` `roomless`, 2026-12-07, 3 and 4 reads at one held text); a trial of more rows
/// reads more of them, which each row's [`Hold`] term, past the replay's by 2.7 a row at 87, holds.
const TRIAL: usize = 4;

/// docs/spec/runtime/limits/transactions.yaml, Replay: what a call's hold and log of its held fields
/// read of the writer once, past what their rows and fields read: its markers and admission row,
/// the state's stamp, the receipt its verdicts are kept on and the capability secret the hold opens
/// (`Call.#WRITER`, `server/call.ts`).
const WRITER: usize = 5;

/// docs/spec/runtime/limits/transactions.yaml, Viewed: what a held field's check reads in the
/// transaction past the contexts of the settle module's `checking` and the `chunks` module's view
/// it calls, as the deployment holds it back (`Folds.CHECKED`, which `Folds.#field` adds,
/// `server/folds.ts`): of a started field its stale snapshot left behind, its row, control,
/// adoptions, the writer's dictionary entry and unfolded rows, and a map's entries.
const CHECKED: usize = 6;

/// docs/spec/runtime/limits/transactions.yaml, Replay: what an unstarted field's hold reads past its
/// log as it starts the field (docs/spec/fields/log.yaml, Started): its maps, the writer's
/// dictionary entry and the writer's own rows, a range each (`Meter.STARTS`,
/// `component/meter.ts`), held for every field, for the device cannot see it started.
const STARTS: usize = 3;

/// docs/spec/runtime/limits/transactions.yaml, Replay: what the record's log spends fencing a row
/// its run wrote plainly (docs/spec/fields/log.yaml, Fence): the fence's insert, a component row,
/// which reads nothing, and its entry in the pass that deletes the fences it supersedes, no larger
/// than one. `Meter.FENCE` (`component/meter.ts`) is the same.
const FENCE: [(Metric, usize); 2] = [
    (Metric::DocumentsWritten, 1),
    (Metric::BytesWritten, 2 * Limits::COMPONENT_ROW_BYTES),
];

/// docs/spec/fields/log.yaml, Collected: what a record's log spends for each pass its fences enter
/// past their entries, the pass's marker and its schedule. `Meter.FENCES` (`component/meter.ts`)
/// is the same.
const FENCES: [(Metric, usize); 4] = [
    (Metric::DocumentsWritten, 1),
    (Metric::BytesWritten, Limits::COMPONENT_ROW_BYTES),
    (Metric::FunctionsScheduled, 1),
    (
        Metric::ScheduledFunctionArgsBytes,
        Limits::STEP_ARGUMENT_BYTES,
    ),
];

/// docs/spec/fields/log.yaml, Collected: the fences' entries one pass holds, `arrayItems`, the bound
/// `Collect.fenced` (`component/sequenced/collect.ts`) splits on, which a document less a component
/// row always holds: an entry `{ table, rowId }` is 18 bytes past its table name and id.
const FENCED: usize = Limits::ARRAY_ITEMS;
const _: () = assert!(
    FENCED * (18 + Limits::IDENTIFIER_LENGTH + Limits::LONGEST_ID)
        <= Limits::DOCUMENT_BYTES - Limits::COMPONENT_ROW_BYTES
);

impl Hold {
    /// docs/spec/runtime/limits/transactions.yaml, Replay: what the call's log and hold of the field
    /// spend (`Meter.chunks`), the once term as the calls that spend it (`Call.#held`): the hold and
    /// the log, each a call of the `chunks` module costing `chunks`, its context as the build
    /// counted it (Guarded), and what they read of the writer, [`WRITER`]. The check and the trial
    /// the record's judging holds ([`Meter::judge`]).
    fn cost(&self, chunks: usize) -> [(Metric, usize); 7] {
        let (once, woke) = (usize::from(self.once), usize::from(self.woke));
        let read = usize::from(!self.born);
        let bare = woke * usize::from(self.born);
        [
            (
                Metric::DocumentsRead,
                once * Limits::HELD_DOCUMENTS_READ
                    + read * Limits::HELD_FIELD_DOCUMENTS_READ
                    + bare,
            ),
            (
                Metric::BytesRead,
                once * Limits::HELD_BYTES_READ
                    + read * (Limits::HELD_FIELD_BYTES_READ + (woke + 1) * self.row),
            ),
            (
                Metric::DatabaseQueries,
                once * (2 * chunks + WRITER)
                    + read
                        * (LOGGED
                            + RESUMED_FIELD
                            + STARTS
                            + woke * NARROWED
                            + self.keyed * RESUMED_KEYED),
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

/// Rows by table and id, each with the bytes of its document and whether a patch of only its
/// collaborative fields wrote it, which the seat executes.
type Seats = FxHashMap<String, FxHashMap<String, (usize, bool)>>;

type Rows = FxHashMap<String, FxHashSet<String>>;

/// What one run of the record's, the record's own or a nested call's, holds: the rows it read or
/// wrote, which it reads no more, those it wrote, which its caller reads again once it answers,
/// the ids whose lineage its run's lookups hold: each a lookup found another than its own, and each
/// row a checkpoint named by the id a replica minted; and the ids a lookup found no other lineage
/// for since the run's last mutation call, which the deployment holds until that call clears them.
#[derive(Default)]
struct Frame {
    held: Rows,
    wrote: Rows,
    named: FxHashSet<String>,
    unnamed: FxHashSet<String>,
    /// The rows and entry bytes of the collection pass document the run's last dropped row went
    /// into, which holds `arrayItems` rows or a document's bytes at most.
    pass_rows: usize,
    pass_bytes: usize,
}

/// The `mints` pages a binding's ids reach, by table and prefix.
type Pages = FxHashMap<String, FxHashMap<u64, FxHashSet<u64>>>;

/// What reaching pages adds to the binding's lookup: its index ranges, documents and bytes.
type Added = [usize; 3];

/// What reaches the binding's pages for an id or a value's ids, adding what each new one reads.
type Reach<'a> = dyn FnMut(&mut Pages, &mut Added) -> Result<(), StorageError> + 'a;

/// The collaborative fields a row's writes set, and how many of them are held as chunks, its
/// settle's wake once one is.
#[derive(Default)]
struct Written {
    fields: FxHashSet<Arc<str>>,
    held: usize,
}

/// The collaborative fields of rows, by table and row.
type Seen = FxHashMap<String, FxHashMap<String, Written>>;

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
#[optimize(size)]
#[inline(never)]
fn missing() -> StorageError {
    StorageError::Invariant("a meter entry made a moment ago is gone".to_owned())
}

/// The deployment's replay of a record (`server/replays.ts` `replay`) beyond what its handler's
/// reads and writes count, as `LIMITS` bounds each part (`contract/limits.ts`): what the push holds
/// back, once; each insert's lineage row, its reading again where a nested call made it, the
/// `mints` pages its ids reach and the `minters` row of each id prefix they name;
/// each stored row a write reads again, unless the run's frame holds it; each
/// collaborative field written in its field log, its view, its fold and the sequencer's wake at the
/// first, and each held as chunks, the call's check, log and hold of it and the call's one wake; each row
/// with collaborative fields deleted, and each of its fields detached; each row of a table with
/// collaborative fields written plainly and not inserted, its fence; each lineage lookup a
/// revision's create, retain or list makes of its row and the ids its value holds; the binding's
/// lookup of the ids the arguments hold and of the rows whose fields the record writes; and each
/// nested call, its function's load once and the patch that seats each row the run wrote a
/// collaborative field of since the last, as an application function's call
/// starts and a nested mutation returns (docs/spec/mutations/nested.yaml, Seated), but where a
/// patch of the row's collaborative fields alone already charged the write a seat defers. None of
/// it is rolled back with a nested call's writes, but the rows a caller holds, which a nested call
/// that threw drops, the seats it left pending, which its writes were, and the held fields it
/// wrote, which the push logs and holds only of the rows its record lands.
#[derive(Default)]
struct Replay {
    /// The `mints` pages the record's inserts reached, by table, each its prefix and page.
    pages: FxHashMap<String, FxHashSet<(u64, u64)>>,
    /// The id prefixes the record's inserts named, each its `minters` row.
    prefixes: FxHashSet<u64>,
    /// The rows the record's run inserted, by table and id, whose held fields the push reads
    /// nothing of (docs/spec/fields/log.yaml, Born).
    born: FxHashSet<(String, String)>,
    /// The rows of tables with collaborative fields the record's run wrote plainly and did not
    /// insert, whose fences its log inserts (docs/spec/fields/log.yaml, Fence).
    fenced: FxHashSet<(String, String)>,
    fields: Seen,
    /// The rows `fields` holds a collaborative field of.
    rows: usize,
    /// The pages the binding's lookup reaches.
    bound: Pages,
    /// The ids a lineage lookup read the range of.
    looked: FxHashSet<String>,
    /// How many fields `fields` holds that the record writes in their field log.
    placed: usize,
    /// The fields it holds as chunks, in the order the run wrote them.
    holds: Vec<Hold>,
    /// How many of `holds` are of a row the record's run did not insert, whose hold the call tries.
    tried: usize,
    /// docs/spec/fields/log.yaml, Holding: the index ranges the replay spends running the record
    /// again, its own call's context and each call's its run made, which Convex adds by count
    /// at each call while every read its handler made again merges with the first run's.
    rerun: usize,
    /// The index ranges the check, the trial and the run again are predicted at
    /// ([`Meter::judge`]).
    judged: usize,
    /// Whether the record renders, so its log makes the module's second call
    /// (docs/spec/fields/log.yaml, Deferred).
    rendering: bool,
    /// The rows the run wrote a collaborative field of since its last seat.
    seats: Seats,
    /// The record's run, then each nested application call it is in, innermost last.
    frames: Vec<Frame>,
    /// The nested call that returned last, until its answer reaches its caller.
    answering: Option<Frame>,
}

/// An id a revision's value holds, and whether its lineage is another id than its own.
pub(crate) struct Reference {
    pub(crate) id: String,
    pub(crate) moved: bool,
}

/// What the device holds that decides the writes a push makes once: whether its pushes name an
/// epoch, so the deployment's state was stamped before them, and whether the deployment answered a
/// record of its replica, so the replica's ancestry stands filed.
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

pub(crate) struct Meter {
    used: [u64; COUNT],
    limits: [u64; COUNT],
    limited: bool,
    points: FxHashMap<String, FxHashSet<String>>,
    spans: FxHashMap<String, FxHashMap<String, BTreeMap<End, End>>>,
    mode: Mode,
    /// What the replay is predicted to spend beyond `used`, held to Convex's own limits whatever
    /// a nested call narrowed `limits` to.
    predicted: [u64; COUNT],
    /// The index ranges of `predicted` the replay's nested calls spend as they start, inside the
    /// limits each was handed, which Convex sets before the call's context runs
    /// (docs/spec/runtime/limits/transactions.yaml, Guarded): held to `limits` beside `used`.
    started: u64,
    /// The documents and bytes a page's paginated read yielded, which count toward Convex's limits
    /// alone.
    paged: [u64; 2],
    /// The functions whose modules the transaction loaded.
    loaded: FxHashSet<String>,
    /// The context the component's `fields` module adds at each call, as the build counted it,
    /// none where it counted none.
    fields: usize,
    /// The contexts the component's `chunks` module and the push's settle module add at each
    /// call, as the build counted them, none where it counted none.
    chunks: usize,
    settle: usize,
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
            mode: Mode::Plain,
            predicted: [0; COUNT],
            started: 0,
            paged: [0; 2],
            loaded: FxHashSet::default(),
            fields: 0,
            chunks: 0,
            settle: 0,
        }
    }

    /// Holds a replicated query's run to what the deployment's run of its page may read, Convex's
    /// limits less what that run spends past its handler (`server/query.ts`, `PAGE_LIMITS`), so a
    /// query the deployment refuses `limitExceeded` is refused here too
    /// (docs/spec/runtime/limits/transactions.yaml, Query). Its paginated read is the exception:
    /// the deployment reads its rows as pieces of the page, each a run of its own
    /// ([`Self::paged`]).
    pub(crate) fn pages(&mut self) {
        for (metric, overhead) in [
            (Metric::DocumentsRead, Limits::PAGE_DOCUMENTS_READ),
            (Metric::BytesRead, Limits::PAGE_BYTES_READ),
            (Metric::DatabaseQueries, Limits::PAGE_INDEX_RANGES),
        ] {
            let held = &mut self.limits[metric.at()];
            *held = (*held).min(metric.limit().saturating_sub(overhead as u64));
        }
        self.mode = Mode::Page;
    }

    /// Holds the run to its record's replay from here on, starting with what the push spends and
    /// holds back for the record past its handler, each term the deployment's own
    /// (docs/spec/runtime/limits/transactions.yaml, Replay): the `push` endpoint module's context,
    /// which Convex adds to the transaction as the push starts, before any record, held for every
    /// record as its call's first meets it; the call's admit, its first component
    /// call, before any handler, which loads the component and reads the stamp's row and the
    /// replica's admission, and stamps the state only while the device's pushes name no epoch; the
    /// load of the record's own call and the `context` its module's reused context adds
    /// (docs/spec/runtime/limits/transactions.yaml, Guarded); the replay's settle, or the refusal's,
    /// a call of the module the admit loaded on the admission row the call holds
    /// (docs/spec/mutations/replay.yaml, Held), which spends that module's context again as it
    /// starts and reads no more than the push holds back for it; and what settling the record
    /// refused reads; the record's log, in its replay's transaction past its handler, as the first
    /// record of its call logs it (`Meter.log`): a call of the component's `fields` module that
    /// loads it or pays the admit, whose terms it holds always, for the device cannot see whether
    /// the call admitted before it, and the settle, the module's second call held from the moment
    /// the record renders ([`Self::render`]); a later record or a run's that finds less room is
    /// cut to a call of its own, so its verdict is the one it meets as a call's first; while no
    /// record of the replica was answered, its root's last ancestry row, which its bind and each
    /// of the two settles read, and its ancestry's write; the stamp's writes; then the binding of
    /// `args`. No call's load is held to the end: each call checks it as it starts
    /// ([`Self::called`]).
    pub(crate) fn replays(
        &mut self,
        args: &Value,
        held: Held,
        [context, fields, push, chunks, settle]: [usize; 5],
    ) -> Result<(), StorageError> {
        self.mode = Mode::Replay(Replay {
            rerun: context,
            ..Replay::default()
        });
        self.fields = fields;
        self.chunks = chunks;
        self.settle = settle;
        let stamped = usize::from(!held.epoch);
        let ancestry = usize::from(!held.answered);
        let filed = 3 * ancestry;
        let admit = Limits::START_INDEX_RANGES + stamped * Limits::STAMP_INDEX_RANGES;
        let log = admit.max(Self::reserved(fields)) + Limits::SETTLE_INDEX_RANGES;
        for (metric, reserved) in [
            (
                Metric::DocumentsRead,
                2 * Limits::REPLAY_DOCUMENTS_READ + (filed + 2) * Limits::SETTLE_DOCUMENTS_READ,
            ),
            (
                Metric::BytesRead,
                2 * Limits::REPLAY_BYTES_READ + (filed + 2) * Limits::SETTLE_BYTES_READ,
            ),
            (
                Metric::DatabaseQueries,
                push + admit
                    + Limits::LOAD_INDEX_RANGES
                    + context
                    + Limits::SETTLE_INDEX_RANGES
                    + filed * Limits::SETTLE_INDEX_RANGES
                    + log,
            ),
            (
                Metric::DocumentsWritten,
                2 * stamped * Limits::STAMP_DOCUMENTS_WRITTEN
                    + Limits::REPLAY_DOCUMENTS_WRITTEN
                    + ancestry,
            ),
            (
                Metric::BytesWritten,
                2 * stamped * Limits::STAMP_BYTES_WRITTEN + Limits::REPLAY_BYTES_WRITTEN,
            ),
            (Metric::FunctionsScheduled, 1),
            (
                Metric::ScheduledFunctionArgsBytes,
                Limits::STEP_ARGUMENT_BYTES,
            ),
        ] {
            self.predicted[metric.at()] = reserved as u64;
        }
        self.bound(&mut |pages, added| Self::mints(args, pages, added))
    }

    /// docs/spec/fields/log.yaml, Deferred: the record renders from here on, so its log's call of
    /// the component's `fields` module is followed by `fields.rendered`, a second call that spends
    /// the module's context again, held once a record (`Run.owe`, `server/run.ts`). The deployment
    /// renders a record that writes at head, names a revision or whose transaction holds a row its
    /// collaborative fields name, which the device cannot tell from a merge on rows its
    /// transaction never held, so it holds the call once the run writes any collaborative field,
    /// creates or retains a revision, or calls an application function on the transaction's
    /// snapshot, and never where the record does none of these.
    fn render(&mut self) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        if replay.rendering {
            return Ok(());
        }
        replay.rendering = true;
        self.predict(&[(Metric::DatabaseQueries, Self::reserved(self.fields))])
    }

    /// A nested call of the application's function the run joins to its transaction, on its
    /// snapshot, before anything refuses it, as the deployment's run joins it
    /// (docs/spec/fields/log.yaml, Deferred).
    pub(crate) fn joined(&mut self) -> Result<(), StorageError> {
        self.render()
    }

    /// The lookup a push's binding makes, by the component's `fields/named`, of each id a replica
    /// minted that the record's arguments hold or whose row's collaborative fields it writes, as
    /// `reach` adds them: its load once, and each `mints` page the ids reach, in one index range
    /// for each run of consecutive pages of a prefix (docs/spec/fields/lineage.yaml, Shared).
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

    fn mints(value: &Value, pages: &mut Pages, added: &mut Added) -> Result<(), StorageError> {
        match value {
            Value::String(text) => Self::minted(text, pages, added)?,
            Value::Array(items) => {
                for item in items {
                    Self::mints(item, pages, added)?;
                }
            }
            Value::Object(fields) => {
                for (key, item) in fields.iter() {
                    Self::minted(key, pages, added)?;
                    Self::mints(item, pages, added)?;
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

    /// The page of minted id `text` the binding's lookup reaches, and what reaching it adds: the
    /// page, and an index range only where no page beside it was reached, as the lookup reads
    /// each run of consecutive pages in one range (a page joining two runs starts none, a range
    /// over).
    fn minted(text: &str, pages: &mut Pages, added: &mut Added) -> Result<(), StorageError> {
        let Some(value::RowId::Minted { table, .. }) = value::RowId::decode(text) else {
            return Ok(());
        };
        let Some(minted) = Minted::decode(text) else {
            return Ok(());
        };
        let &[prefix, counter] = minted.bits.as_chunks::<8>().0 else {
            return Ok(());
        };
        let [prefix, counter] = [prefix, counter].map(u64::from_be_bytes);
        let page = counter / Limits::MINT_PAGE as u64;
        let reached = slot(pages, table)?.entry(prefix).or_default();
        if reached.insert(page) {
            let joined = page
                .checked_sub(1)
                .is_some_and(|before| reached.contains(&before))
                || page
                    .checked_add(1)
                    .is_some_and(|after| reached.contains(&after));
            added[0] += usize::from(!joined);
            added[1] += 1;
            added[2] += Limits::MINT_BYTES + 2 * table.len();
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/transactions.yaml, Guarded: refuses a call unless the transaction
    /// holds the `context` its module's reused context adds free, as the build counted it, or a
    /// call's load where it counted none, beside what the replay is predicted to spend.
    fn guarded(&self, context: usize) -> Result<(), StorageError> {
        self.reserve(&[(Metric::DatabaseQueries, Self::reserved(context) as u64)])
    }

    /// The index ranges a call's start holds back: its module's `context` as the build counted
    /// it, or a call's load where it counted none.
    fn reserved(context: usize) -> usize {
        if context == 0 {
            Limits::CALL_INDEX_RANGES
        } else {
            context
        }
    }

    /// docs/spec/runtime/meta.yaml, Nested: refuses a call handed `budget` too few index ranges
    /// for its start, before its load, as the deployment refuses it before Convex runs the call.
    fn fits(&self, budget: &[(Metric, u64)], context: usize) -> Result<(), StorageError> {
        let metric = Metric::DatabaseQueries;
        match budget.iter().find(|(held, _)| *held == metric) {
            Some(&(_, amount)) if Self::reserved(context) as u64 > amount => {
                Err(refuse(metric, self.inside(metric).saturating_add(amount)))
            }
            _ => Ok(()),
        }
    }

    /// Spends `ranges` of a nested call's start: a replay predicts them, inside the limits in
    /// force; a page's run spends them.
    fn start(&mut self, replaying: bool, ranges: usize) -> Result<(), StorageError> {
        if replaying {
            self.started = self.started.saturating_add(ranges as u64);
            self.predict(&[(Metric::DatabaseQueries, ranges)])
        } else {
            self.charge(&[(
                Metric::DatabaseQueries,
                i64::try_from(ranges).unwrap_or(i64::MAX),
            )])
        }
    }

    /// The index ranges the deployment's calls of the component's `fields` function `name` add:
    /// the first time, the module's context as the build counted it, or its load where it counted
    /// none; none after (docs/spec/runtime/limits/transactions.yaml, Guarded).
    fn lookup(&mut self, name: &str) -> usize {
        match Self::load(&mut self.loaded, name) {
            0 => 0,
            load if self.fields == 0 => load,
            _ => self.fields,
        }
    }

    /// The index ranges loading `name`'s modules reads: its load the first time, none after.
    fn load(loaded: &mut FxHashSet<String>, name: &str) -> usize {
        if loaded.contains(name) {
            return 0;
        }
        loaded.insert(name.to_owned());
        Limits::LOAD_INDEX_RANGES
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

    /// An insert of `id`, a row `size` bytes long, into `table`: the prefix's `minters` row, the
    /// `mints` page of its counter when no earlier insert reached it, with an index range only
    /// where no page beside it was reached, for the replay reads each run of consecutive pages in
    /// one range (a page joining two runs starts none, a range over), and its `insertions` row
    /// where a collaborative value may name it, `named` (docs/spec/fields/lineage.yaml, Filed).
    /// The record's settle answers a row its own run inserted from the value it wrote, reading
    /// none, and reads again only one a nested call inserted (docs/spec/sync/push.yaml, Answered);
    /// a later write of the row reads it as any row the run does not hold.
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
        replay.born.insert((table.to_owned(), id.to_owned()));
        let (prefix, counter) = match Minted::decode(id)
            .as_ref()
            .map(|minted| minted.bits.as_chunks::<8>().0)
        {
            Some(&[prefix, counter]) => (u64::from_be_bytes(prefix), u64::from_be_bytes(counter)),
            _ => (0, 0),
        };
        let page = counter / Limits::MINT_PAGE as u64;
        let pages = slot(&mut replay.pages, table)?;
        let reached = pages.insert((prefix, page));
        let joined = reached
            && (page
                .checked_sub(1)
                .is_some_and(|before| pages.contains(&(prefix, before)))
                || page
                    .checked_add(1)
                    .is_some_and(|after| pages.contains(&(prefix, after))));
        // The device cannot see whether a record before this one filed the prefix's `minters`
        // row, so each record holds its write back.
        let minter = usize::from(replay.prefixes.insert(prefix));
        self.predict(&[
            (Metric::DocumentsRead, nested + minter),
            (
                Metric::BytesRead,
                nested * size + minter * Limits::COMPONENT_ROW_BYTES,
            ),
            (Metric::DatabaseQueries, nested + minter),
            (
                Metric::DocumentsWritten,
                usize::from(named) * Limits::INSERT_DOCUMENTS_WRITTEN + minter,
            ),
            (
                Metric::BytesWritten,
                usize::from(named) * (Limits::INSERT_BYTES_WRITTEN + 4 * table.len())
                    + minter * Limits::COMPONENT_ROW_BYTES,
            ),
        ])?;
        self.judge()?;
        if !reached {
            return Ok(());
        }
        let bytes = Limits::MINT_BYTES + 2 * table.len();
        self.predict(&[
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, bytes),
            (Metric::DatabaseQueries, usize::from(!joined)),
            (Metric::DocumentsWritten, 1),
            (Metric::BytesWritten, bytes),
        ])
    }

    /// A patch or replace of a row `read` bytes long, which the replay reads again unless its run
    /// holds the row, leaving it `size` bytes and setting the collaborative fields of `merged`;
    /// `deferred` when it set collaborative fields alone, which the row's seat writes, and else,
    /// where its table has collaborative fields (`fenced`), a plain write the record's log fences.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one fact of the write the replay meters"
    )]
    pub(crate) fn rewritten(
        &mut self,
        table: &str,
        id: &str,
        read: usize,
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
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let frame = Self::frame(replay)?;
        slot(&mut frame.wrote, table)?.insert(id.to_owned());
        if slot(&mut frame.held, table)?.insert(id.to_owned()) {
            self.predict(&[(Metric::DocumentsRead, 1), (Metric::BytesRead, read)])?;
        }
        self.merged(table, id, size, merged, deferred)
    }

    /// docs/spec/fields/log.yaml, Fence: a plain write of row `id` of `table`, a table with
    /// collaborative fields, which the record's log fences once, unless its run inserted the row,
    /// with a pass's marker and schedule for its first fence and each `FENCED` after.
    fn fence(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let row = (table.to_owned(), id.to_owned());
        if replay.born.contains(&row) || !replay.fenced.insert(row) {
            return Ok(());
        }
        if replay.fenced.len() % FENCED == 1 {
            self.predict(&FENCES)?;
        }
        self.predict(&FENCE)
    }

    /// The innermost run's frame, the record's own before any call.
    fn frame(replay: &mut Replay) -> Result<&mut Frame, StorageError> {
        if replay.frames.is_empty() {
            replay.frames.push(Frame::default());
        }
        replay.frames.last_mut().ok_or_else(missing)
    }

    /// The collaborative fields of `merged` set in a row `size` bytes long: the binding's lookup of
    /// the row, and the row's next seat; for a field written in its field log, its record and queue
    /// rows, its `B` and its view once a record, what the push holds back to fold it, each by the
    /// lists and trees its kind declares, and what settling the record refused reads of the row (a
    /// stale read once a record, as `Meter.gone` holds it back, which reads no row in its
    /// transaction); for one held as chunks, the call's check, log and hold of it, what they spend
    /// once at the record's first, the call's one wake among them (`Meter.chunks`).
    pub(crate) fn merged(
        &mut self,
        table: &str,
        id: &str,
        size: usize,
        merged: &[RunMerged],
        deferred: bool,
    ) -> Result<(), StorageError> {
        if !merged.is_empty() {
            self.render()?;
            self.bound(&mut |pages, added| Self::minted(id, pages, added))?;
        }
        for RunMerged {
            field,
            containers,
            held,
            keyed,
        } in merged
        {
            let Some(replay) = self.mode.replay_mut() else {
                return Ok(());
            };
            let seat = slot(slot(&mut replay.seats, table)?, id)?;
            *seat = (seat.0.max(size), seat.1 || deferred);
            let seen = slot(slot(&mut replay.fields, table)?, id)?;
            if seen.fields.is_empty() {
                replay.rows += 1;
            }
            if !seen.fields.insert(Arc::clone(field)) {
                continue;
            }
            if *held {
                seen.held += 1;
                let hold = Hold {
                    table: table.to_owned(),
                    id: id.to_owned(),
                    field: Arc::clone(field),
                    once: replay.holds.is_empty(),
                    woke: seen.held == 1,
                    born: replay.born.contains(&(table.to_owned(), id.to_owned())),
                    keyed: usize::from(*keyed),
                    row: size,
                };
                let cost = hold.cost(Self::reserved(self.chunks));
                replay.tried += usize::from(!hold.born);
                replay.holds.push(hold);
                self.predict(&cost)?;
                continue;
            }
            replay.placed += 1;
            let fields = replay.placed;
            let born = Limits::BORN_INDEX_RANGES + containers * Limits::BORN_CONTAINER_INDEX_RANGES;
            // The record's first field reads besides the secret its settle checks a capability
            // against, one component row.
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
        self.judge()
    }

    /// docs/spec/fields/log.yaml, Holding: the check, the trial and the run again the call makes
    /// of the record, as its first. A record writing a held field of a row its run did not insert
    /// is checked in the transaction where the push's stale snapshot leaves the field behind, a
    /// call of the settle module's `checking` and of the `chunks` module's view, reading
    /// [`CHECKED`] (docs/spec/runtime/limits/transactions.yaml, Viewed), which the device cannot
    /// see, so it holds it always; and it is tried, a call of the `chunks` module reading
    /// [`TRIAL`]; each call its module's context as the build counted it
    /// (docs/spec/runtime/limits/transactions.yaml, Guarded). One naming no other row's
    /// collaborative field and inserting no row is judged only once its run, rendering, throws to
    /// ask for the trial, so the replay runs it again, spending `rerun` once more. The device
    /// renders a record from its first collaborative write ([`Self::render`]), so it holds them
    /// whenever they could be spent.
    fn judge(&mut self) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let tried = replay.tried > 0;
        let again = tried && replay.rows == 1 && replay.born.is_empty();
        let chunks = Self::reserved(self.chunks);
        let checked = Self::reserved(self.settle) + chunks + CHECKED;
        let judged =
            usize::from(tried) * (checked + chunks + TRIAL) + usize::from(again) * replay.rerun;
        let charged = std::mem::replace(&mut replay.judged, judged);
        if judged >= charged {
            return self.predict(&[(Metric::DatabaseQueries, judged - charged)]);
        }
        let predicted = &mut self.predicted[Metric::DatabaseQueries.at()];
        *predicted = predicted.saturating_sub((charged - judged) as u64);
        Ok(())
    }

    /// One patch of a row `size` bytes long: its read, and its write of the whole document.
    fn patch(&mut self, size: usize) -> Result<(), StorageError> {
        self.predict(&[
            (Metric::DatabaseQueries, 1),
            (Metric::DocumentsRead, 1),
            (Metric::BytesRead, size),
            (Metric::DocumentsWritten, 1),
            (Metric::BytesWritten, size),
        ])
    }

    /// docs/spec/mutations/nested.yaml, Seated: one patch of each row the run wrote a collaborative
    /// field of since its last seat, but where a patch of its collaborative fields alone already
    /// charged the write the seat executes.
    fn seat(&mut self) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        let seats = std::mem::take(&mut replay.seats);
        for rows in seats.into_values() {
            for (size, deferred) in rows.into_values() {
                if !deferred {
                    self.patch(size)?;
                }
            }
        }
        Ok(())
    }

    /// A delete of row `id` of `table`, with `fields` collaborative fields: its fence, its
    /// entry in the one collection pass its run starts (docs/spec/fields/log.yaml, Collected), the
    /// pass's marker and schedule at the run's first such delete, and the call that starts it
    /// loaded once.
    pub(crate) fn deleted(
        &mut self,
        table: &str,
        id: &str,
        fields: usize,
    ) -> Result<(), StorageError> {
        if fields == 0 {
            return Ok(());
        }
        self.fence(table, id)?;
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

    /// A row `id` of `table` the run read, which its run's frame holds from then on.
    pub(crate) fn held(&mut self, table: &str, id: &str) -> Result<(), StorageError> {
        let Some(replay) = self.mode.replay_mut() else {
            return Ok(());
        };
        slot(&mut Self::frame(replay)?.held, table)?.insert(id.to_owned());
        Ok(())
    }

    /// The lineage lookup that names row `id` as every replica does, `moved` when its lineage is
    /// another id: a call of the component's `fields/lineages`, its load once, reading each of
    /// `references` too, but each id the run's frame holds the lineage of, and the row when a
    /// `checkpointed` revision named it by the id a replica minted or no collaborative value may
    /// name a row of its table (`kept` false), whose row keeps no lineage
    /// (docs/spec/fields/lineage.yaml, Filed); each id its range the first time the record looks
    /// it up, which a later lookup's read merges with.
    pub(crate) fn addressed(
        &mut self,
        id: &str,
        kept: bool,
        moved: bool,
        checkpointed: bool,
        references: &[Reference],
    ) -> Result<(), StorageError> {
        if checkpointed {
            self.render()?;
        }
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

    /// A nested call of `name` in a guarded run, a replay's or a page's: refused unless its module's
    /// `context` is free, at every call, for each spends its module's context again as it starts
    /// (docs/spec/runtime/limits/transactions.yaml, Guarded), and, handed `budget`, unless the
    /// budget holds it; then the modules it loads, once a function, since a call's reads of them
    /// merge with the last's, spent before the call's `budget` narrows the limits in force, for
    /// Convex validates a call in its caller's transaction before it sets the call's limits, and
    /// its module's `context` at every call, which Convex adds by count inside them
    /// (docs/spec/runtime/meta.yaml, Nested), both of which a page's run spends and a replay
    /// predicts; for a replay, besides, for a mutation of the component's, the revision it names;
    /// for an application function's, the seat of what the run wrote since its last
    /// (docs/spec/mutations/nested.yaml, Seated), and a frame of its own once nothing refused it.
    /// Answers the limits to restore with [`Self::restore`] where `budget` narrowed them.
    pub(crate) fn called(
        &mut self,
        name: &str,
        mutation: bool,
        arguments: usize,
        context: usize,
        budget: Option<&[(Metric, u64)]>,
    ) -> Result<Option<[u64; COUNT]>, StorageError> {
        if matches!(self.mode, Mode::Plain) {
            return Ok(budget.map(|budget| self.within(budget)));
        }
        let component = name.starts_with(COMPONENT);
        let replaying = self.mode.replay().is_some();
        if replaying && mutation && !component && arguments > Limits::FUNCTION_ARGUMENT_BYTES {
            return Err(too_large(name, arguments));
        }
        if replaying && !component {
            self.seat()?;
        }
        self.guarded(context)?;
        if let Some(budget) = budget {
            self.fits(budget, context)?;
        }
        let load = Self::load(&mut self.loaded, name);
        self.start(replaying, load)?;
        let held = budget.map(|budget| self.within(budget));
        let started = self.start(replaying, context).and_then(|()| {
            if let Some(replay) = self.mode.replay_mut() {
                replay.rerun += context;
            }
            self.judge()?;
            if replaying && mutation && component {
                self.predict(&[
                    (Metric::DocumentsRead, 1),
                    (Metric::BytesRead, Limits::COMPONENT_ROW_BYTES),
                    (Metric::DocumentsWritten, 1),
                    (Metric::BytesWritten, Limits::COMPONENT_ROW_BYTES),
                ])
            } else {
                Ok(())
            }
        });
        if let Err(error) = started {
            if let Some(held) = held {
                self.restore(held);
            }
            return Err(error);
        }
        if !component && let Some(replay) = self.mode.replay_mut() {
            if let Err(error) = Self::frame(replay) {
                if let Some(held) = held {
                    self.restore(held);
                }
                return Err(error);
            }
            replay.frames.push(Frame::default());
        }
        Ok(held)
    }

    /// A nested mutation attempted, whatever then refuses it: the caller's lookups that found no
    /// other lineage go, as the deployment clears them once every attempt returns or throws.
    pub(crate) fn attempted(&mut self) {
        if let Some(frame) = self
            .mode
            .replay_mut()
            .and_then(|replay| replay.frames.last_mut())
        {
            frame.unnamed.clear();
        }
    }

    /// A nested call of `name` refused after its start: an application function's frame, which
    /// it had pushed, goes with it.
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

    /// A nested mutation's return, which seats what it and its own calls wrote.
    pub(crate) fn answered(&mut self, name: &str) -> Result<(), StorageError> {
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
        self.seat()
    }

    /// A nested call of `name` returned or threw: an application function's frame answers its
    /// caller.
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

    /// docs/spec/runtime/limits/transactions.yaml, Carried: the refusal of a nested call of `name`
    /// that returned carrying `bytes`, for a run held to its record's replay.
    pub(crate) fn carries(&self, name: &str, bytes: usize) -> Option<String> {
        (self.mode.replay().is_some() && bytes > Limits::FUNCTION_ARGUMENT_BYTES)
            .then(|| arguments_text(name, bytes))
    }

    /// What a fresh replay is predicted to spend and what a page's run reserves, for the scale
    /// gates, besides what its module's reused context adds, which the application's build counts.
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
        let reserved = |metric: Metric| metric.limit().saturating_sub(page.limits[metric.at()]);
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

    /// What a fresh replay is predicted to spend once its record wrote one collaborative field of
    /// each of `rows` rows it did not insert, each `size` bytes long, held as chunks when `held`
    /// and in its field log otherwise, for the scale gates.
    #[cfg(feature = "counters")]
    pub(crate) fn fielded(rows: usize, size: usize, held: bool) -> Result<[u64; 4], StorageError> {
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
            held,
            keyed: false,
        }];
        for at in 0..rows {
            replay.merged("notes", &format!("notes:{at}"), size, &merged, false)?;
        }
        let spent = |metric: Metric| replay.predicted[metric.at()];
        Ok([
            spent(Metric::DatabaseQueries),
            spent(Metric::DocumentsRead),
            spent(Metric::BytesRead),
            spent(Metric::DocumentsWritten),
        ])
    }

    /// What a fresh replay is predicted to spend once its record inserted `rows` rows of a table
    /// no collaborative value names, each `size` bytes long, under one minted prefix, for the
    /// scale gates.
    #[cfg(feature = "counters")]
    pub(crate) fn inserting(rows: usize, size: usize) -> Result<[u64; 4], StorageError> {
        const TABLE: &str = "ceilings";
        let mut replay = Self::new(true);
        replay.replays(
            &Value::Null,
            Held {
                epoch: true,
                answered: true,
            },
            [0; 5],
        )?;
        for at in 0..rows {
            let mut bits = [7u8; 16];
            bits[8..].copy_from_slice(&(at as u64).to_be_bytes());
            let minted = Minted { table: TABLE, bits };
            let check = minted.check_digits();
            let id = format!(
                "{TABLE}|{}{}",
                value::Hex::encode(&bits),
                std::str::from_utf8(&check).map_or("", |check| check)
            );
            replay.inserted(TABLE, &id, size, false)?;
        }
        let spent = |metric: Metric| replay.predicted[metric.at()];
        Ok([
            spent(Metric::DatabaseQueries),
            spent(Metric::DocumentsRead),
            spent(Metric::BytesRead),
            spent(Metric::DocumentsWritten),
        ])
    }

    /// What a fresh replay's binding is predicted to read, its lookup's load among it, once its
    /// record's arguments named `ids` ids minted under one prefix, the `at`th with counter
    /// `at * step`, as `[index ranges, documents read, bytes read]`, for the scale gates.
    #[cfg(feature = "counters")]
    pub(crate) fn binding(ids: usize, step: u64) -> Result<[u64; 3], StorageError> {
        const TABLE: &str = "ceilings";
        let held = || Held {
            epoch: true,
            answered: true,
        };
        let spent = |args: &Value| -> Result<[u64; 3], StorageError> {
            let mut replay = Self::new(true);
            replay.replays(args, held(), [0; 5])?;
            Ok([
                Metric::DatabaseQueries,
                Metric::DocumentsRead,
                Metric::BytesRead,
            ]
            .map(|metric| replay.predicted[metric.at()]))
        };
        let named = (0..ids as u64)
            .map(|at| {
                let mut bits = [7u8; 16];
                bits[8..].copy_from_slice(&(at * step).to_be_bytes());
                let minted = Minted { table: TABLE, bits };
                let check = minted.check_digits();
                Value::String(format!(
                    "{TABLE}|{}{}",
                    value::Hex::encode(&bits),
                    std::str::from_utf8(&check).map_or("", |check| check)
                ))
            })
            .collect();
        let [base, bound] = [spent(&Value::Null)?, spent(&Value::Array(named))?];
        Ok([0, 1, 2].map(|at| bound[at].saturating_sub(base[at])))
    }

    /// What a fresh replay is predicted to spend, its index ranges with those its run read, once
    /// its record made `calls` nested calls of one application mutation, each patching the held
    /// text of a row of its own `size` bytes long, as `ceilings:saves` does, each module's reused
    /// context adding `context`, for the scale gates.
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
            replay.called(WRITE, true, size, context, None)?;
            replay.point("nests", &id)?;
            replay.rewritten("nests", &id, size, size, &merged, false, true)?;
            replay.returned(WRITE);
            replay.answered(WRITE)?;
        }
        let ranges = Metric::DatabaseQueries.at();
        Ok(replay.used[ranges] + replay.predicted[ranges])
    }

    /// Whether the run is held to its record's replay besides.
    pub(crate) const fn replaying(&self) -> bool {
        self.mode.replay().is_some()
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
            unseated: self
                .mode
                .replay()
                .is_none_or(|replay| replay.seats.is_empty()),
            holds: self
                .mode
                .replay()
                .map_or_default(|replay| replay.holds.len()),
        }
    }

    /// Takes back what a nested call that threw left past `mark`, then the trial and the run again
    /// as what stands after it decides them ([`Self::judge`]), whose rise a refusal meets here.
    pub(crate) fn rewind(&mut self, mark: Mark) -> Result<(), StorageError> {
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
            replay.answering = None;
            if mark.unseated {
                replay.seats.clear();
            }
            if let Some(caller) = replay.frames.last_mut() {
                caller.held.clear();
            }
            let kept = mark.holds.min(replay.holds.len());
            for hold in replay.holds.drain(kept..) {
                replay.tried -= usize::from(!hold.born);
                for (metric, cost) in hold.cost(Self::reserved(self.chunks)) {
                    let predicted = &mut self.predicted[metric.at()];
                    *predicted = predicted.saturating_sub(cost as u64);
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
        self.judge()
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

    /// What `metric` spent inside the limits in force: the run's own use, and for index ranges the
    /// starts of the replay's nested calls.
    fn inside(&self, metric: Metric) -> u64 {
        let used = self.used[metric.at()];
        if metric == Metric::DatabaseQueries {
            used.saturating_add(self.started)
        } else {
            used
        }
    }

    fn check(&self, metric: Metric) -> Result<(), StorageError> {
        let (limit, used) = (self.limits[metric.at()], self.used[metric.at()]);
        if self.inside(metric) > limit {
            return Err(refuse(metric, limit));
        }
        if self.mode.replay().is_some()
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
        let left = self.limits[metric.at()].saturating_sub(self.inside(metric));
        if self.mode.replay().is_none() {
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
                .map_or_default(|(_, added)| *added);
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

    /// Runs a nested call under `budget`, before the call starts: each metric it names may grow by
    /// at most that much past what the transaction has spent, the call's start among it, never
    /// past the limit in force. Answers the limits to restore with [`Self::restore`].
    pub(crate) fn within(&mut self, budget: &[(Metric, u64)]) -> [u64; COUNT] {
        let held = self.limits;
        for &(metric, amount) in budget {
            let narrowed = self.inside(metric).saturating_add(amount);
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

    /// The documents and bytes a paginated read may still yield: within Convex's limits beside
    /// what the run read for a page's, within the limits in force for any other run.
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
        if self.mode.replay().is_none() {
            return Ok(());
        }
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
