//! `bench-store twin growth [kind] [axis]`: the growth sweep's device side, the quadratic gate
//! (AGENTS.md, Principle 7), over the histories `packages/embedded/bench/oracle/growth.ts` builds,
//! word for word, with the twin's `reopen` in each probe round and its room rank after each of the
//! held device's writes, which the deployment's stand-in never gives. Each size axis grows from `s` to
//! `10s` alone: the items of the field, the operations already applied (history), the records one
//! push carries, the records a device holds unsent (pending), and the writers the field's
//! dictionary names. Every probed operation's product work (the held field's write, mint, call,
//! answer and landing, the store's commit and open; never the harness's model, tokens or the
//! deployment's stand-in) is attributed to its kind: allocations and bytes allocated (the counting
//! allocator), the engine's lookups and steps, the store's file writes, bytes written and reads,
//! the ops a call sends and the answer bytes it lands. Each count is judged against every
//! independent input the operation touches ([`inputs`]), apart: its records, and for one landing an
//! answer of the field whole ([`LANDS`]) what its answer carries in bytes, and for a reopen
//! ([`REOPEN`]) the row value's bytes. A kind whose median count per unit of each input grows more
//! than twofold for a tenfold axis, and by at least [`SLACK`] counts, is red, unless [`Baseline`]
//! lists it.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::Value as Json;
use storage::EmbeddedStore;

mod controls;
mod rows;

use super::history::{History, Random, Step, Writers};
use super::values::KEYS;
use super::{Kind, Model, System};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Items,
    History,
    Records,
    Queued,
    Writers,
    /// Rows a store holds, not a held field's: the store's own commit and born-row paths.
    Rows,
}

impl Axis {
    const fn name(self) -> &'static str {
        match self {
            Self::Items => "items",
            Self::History => "history",
            Self::Records => "records",
            Self::Queued => "queued",
            Self::Writers => "writers",
            Self::Rows => "rows",
        }
    }
}

/// Each axis's `s` (`growth.ts`, `AXES`): the items past a chunk's bound, a text's at
/// [`CHARACTERS`].
const AXES: [(Axis, usize); 6] = [
    (Axis::Items, 400),
    (Axis::History, 100),
    (Axis::Records, 100),
    (Axis::Queued, 100),
    (Axis::Writers, 100),
    (Axis::Rows, 100),
];
const CHARACTERS: usize = 5000;
/// A map's `s` on the items axis, in keys (`growth.ts`, `KEYED`).
const KEYED: usize = 100;
/// A text's characters while another axis grows (`growth.ts`, `PAST`): past a chunk's bound
/// (`storage::held::BOUND`, 4,096 bytes) at three bytes each, so a count per unit is the count's own
/// growth and a step across the bound is not read as growth.
const PAST: usize = 1500;
/// What a field of `kind` holds while another axis grows (`growth.ts`, `held`).
const fn held(kind: Kind) -> usize {
    match kind {
        Kind::Text | Kind::Rich => PAST,
        Kind::Map => KEYED,
        _ => 400,
    }
}
pub(super) const KINDS: [Kind; 7] = [
    Kind::Text,
    Kind::List,
    Kind::Tree,
    Kind::Map,
    Kind::Object,
    Kind::Rich,
    Kind::Paper,
];
const ROUNDS: usize = 6;
const SEED: u32 = 1;
const SLACK: f64 = 2.0;
/// The operations that land an answer of the field whole: a sync, and a push or a refused
/// write's push, whose answer from the twin's deployment carries every chunk of the field
/// (`twin/deployment.rs`, `chunks`). A landing is judged by what its answer carries in bytes
/// and documents, each counter against its records and its answer bytes apart, red only where
/// it outgrows both, and the answer bytes themselves against inputs that are not the wire: the
/// bytes hold the runs and the characters it lands together, so a count that grows with the
/// writers or the items is judged against both (docs/spec/principles.yaml, Cost). Here the
/// answer bytes are the chunks the answer carries, judged against its records, the row's value
/// and the elements it carries ([`inputs`]).
const LANDS: [&str; 4] = [PUSH, REFUSE, "sync", "sync:held"];
/// The place of `answer bytes` among [`COUNTERS`], an input of a landing ([`LANDS`]).
const ANSWERED: usize = 8;
/// A held device's push and the landing of its answer.
const PUSH: &str = "push";
/// A held device's push answered refused and the landing of that answer, its chars walked judged
/// by [`SPLITS`] as a push's.
const REFUSE: &str = "refuse";
/// A held device's close before its reopen, its counts judged by `twin tails` per byte of what it
/// closes: the entry bytes held unfolded and the bytes the merges under way owe
/// (docs/spec/storage/close.md, Steps), as the engine states them before the close. The growth
/// sweep judges every counter so too, for what a close closes grows with the axis.
const CLOSE: &str = "close:held";
/// [`CLOSE`] where the close's fold opened its builder cold, with no scratch a build since the
/// store's open kept (docs/spec/storage/lsm.yaml, Built): judged apart, so whether a merge ran
/// between the open and the close never moves a sample from one cost to the other between sizes.
const CLOSE_COLD: &str = "close:cold";
/// [`CLOSE`] and [`CLOSE_COLD`].
const CLOSES: [&str; 2] = [CLOSE, CLOSE_COLD];
/// The held device's open after its close, which runs a due compaction of the outbox whole, its
/// writes within the bytes the open read (docs/spec/storage/outbox.md, Compact). It places the
/// field whole again with no answer, every counter judged against the row's value bytes, its records
/// the pending records and the kept landing spans it places again, for a held field keeps each
/// landing since its first own record pending (docs/spec/mutations/revisions.yaml, Shown).
const REOPEN: &str = "reopen:held";
/// The held device's write, one unit.
const WRITTEN: &str = "write:held";
/// A maintenance step a device's commits handed out, run as its own unit after the operation
/// whose commits owed it, as the kernel runs it (`crates/kernel/src/instance.rs`, `maintain`).
/// Judged by its bound in `twin tails`, never by the growth sweep: its size is its budget's, not
/// the axis's.
pub(super) const MAINTAIN: &str = "step";
/// A maintenance step an idle wake handed out (`Step::Idle`), judged as [`MAINTAIN`] is.
pub(super) const IDLE: &str = "step:idle";

/// The bytes an operation's file reads fetched, which bound a reopen's writes ([`REOPEN`]); the
/// growth sweep leaves it out.
const FETCHED: &str = "file fetched";

/// The bytes an operation wrote to its files, which `twin tails` holds to their bound.
const FILE_BYTES: &str = "file bytes";

/// An operation's wall time in nanoseconds on this machine: reported, never judged
/// (`spike-method`: counted work is the truth).
const WALL: &str = "wall ns";
/// The chars a held text's split walks to find its cut, which a reopen counts a unit.
const WALKED: &str = "chars walked";
/// A reopen's chars walked a unit, a pending record or kept landing span it places again, a
/// push's or a refusal's, each record it carries placed as its answer lands, and a held write's
/// ([`WRITTEN`]), are judged by their bound, not their growth: a unit placed cuts at most the two
/// pieces at its ends, and each cut walks from the nearer end of a piece that holds at most a
/// chunk's chars (docs/spec/fields/log.yaml, Paged), half of them. A write's count is a few
/// characters whatever the axis, so a growth judged from a count of 0 is no signal.
#[expect(
    clippy::cast_precision_loss,
    reason = "a chunk's chars, far below 2^52"
)]
const SPLITS: f64 = 2.0 * (storage::held::BOUND.chars / 2) as f64;

const COUNTERS: [&str; 17] = [
    "allocations",
    "allocated",
    "engine ops",
    "engine steps",
    "file writes",
    "file bytes",
    "file reads",
    "ops sent",
    "answer bytes",
    FETCHED,
    WALL,
    WALKED,
    "keys compared",
    "rows compared",
    SEGMENT,
    SPANNED,
    REFETCHED,
];
/// The reads of segment files, the rest of an operation's reads being "file reads": judged against
/// [`SPANNED`], the units its keys reach (docs/spec/principles.yaml, Cost).
const SEGMENT: &str = "segment reads";
/// The segment units an operation's lookups and scans reach, cached or read
/// (`lsm::counted::SPANS`; docs/spec/storage/lsm.yaml, Counted), each counted once an operation: the bound of its
/// [`SEGMENT`] reads, reported, never judged by its growth.
const SPANNED: &str = "blocks spanned";
/// The blocks a maintenance step's held reads fetched from their file again
/// (`lsm::counted::SPANS`; docs/spec/storage/segments.md, Admission): any is red.
const REFETCHED: &str = "blocks refetched";

type Spent = [u64; COUNTERS.len()];

thread_local! {
    static SPENT: Cell<Spent> = const { Cell::new([0; COUNTERS.len()]) };
    /// A close's counts and the bytes it closes, judged apart from the open after it.
    static CLOSED: Cell<Option<(Spent, u64, &'static str)>> = const { Cell::new(None) };
    /// The elements the answers an operation landed carried: a text's segments, a list's items,
    /// the ids, slots and values beside them, and a fold's edits (`twin/deployment.rs`, `chunks`).
    static CARRIED: Cell<u64> = const { Cell::new(0) };
    /// The maintenance steps run since the step's meter last looked, each with its frames.
    static STEPPED: Cell<Vec<(&'static str, Spent)>> = const { Cell::new(Vec::new()) };
}

fn spend(counts: &[(usize, u64)]) {
    SPENT.with(|spent| {
        let mut held = spent.get();
        for (at, count) in counts {
            if let Some(slot) = held.get_mut(*at) {
                *slot += count;
            }
        }
        spent.set(held);
    });
}

/// `elements` more an answer of the twin's deployment carries.
pub(super) fn carry(elements: usize) {
    CARRIED.with(|carried| carried.set(carried.get() + elements as u64));
}

/// The ops a call sent and the answer bytes it landed.
pub(super) fn wire(ops: u64, answer: u64) {
    spend(&[(7, ops), (ANSWERED, answer)]);
}

/// The chars stepped over to find a byte offset in a held text's piece
/// (`storage::held::WALKED`), and the keys a held view's searches compared
/// (`storage::held::LOOKED`).
fn walked() -> [u64; 2] {
    [&storage::held::WALKED, &storage::held::LOOKED]
        .map(|counter| counter.load(std::sync::atomic::Ordering::Relaxed))
}

/// What the product's work began at, to be added to the spent counts once it ends.
pub(super) struct Probe {
    heap: heap::Usage,
    engine: [u64; 2],
    files: [u64; 5],
    walked: [u64; 2],
    spanned: u64,
    refetched: u64,
    began: Instant,
}

impl Probe {
    fn engine(store: Option<&EmbeddedStore>) -> [u64; 2] {
        store.map_or([0, 0], |store| {
            let counters = store.maintenance().counters();
            [counters.operations, counters.steps]
        })
    }

    fn files() -> [u64; 5] {
        let tallies = storage::FILES.read();
        let segment = tallies
            .get(lsm::counted::Class::Segment as usize)
            .map_or(0, |tally| tally.reads);
        let [writes, bytes, reads, fetched] =
            tallies
                .iter()
                .fold([0, 0, 0, 0], |[writes, bytes, reads, fetched], tally| {
                    [
                        writes + tally.writes,
                        bytes + tally.bytes,
                        reads + tally.reads,
                        fetched + tally.fetched,
                    ]
                });
        [writes, bytes, reads - segment, fetched, segment]
    }

    fn spanned() -> u64 {
        lsm::counted::SPANS.reached()
    }

    pub(super) fn now(store: Option<&EmbeddedStore>) -> Self {
        Self {
            heap: bench_trace::HEAP.thread(),
            engine: Self::engine(store),
            files: Self::files(),
            walked: walked(),
            spanned: Self::spanned(),
            refetched: lsm::counted::SPANS.refetched(),
            began: Instant::now(),
        }
    }

    fn since(&self, store: Option<&EmbeddedStore>) -> [(usize, u64); 14] {
        let wall = u64::try_from(self.began.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let heap = bench_trace::HEAP.thread();
        let engine = Self::engine(store);
        let files = Self::files();
        [
            (0, heap.blocks.saturating_sub(self.heap.blocks)),
            (1, heap.allocated.saturating_sub(self.heap.allocated)),
            (2, engine[0].saturating_sub(self.engine[0])),
            (3, engine[1].saturating_sub(self.engine[1])),
            (4, files[0].saturating_sub(self.files[0])),
            (5, files[1].saturating_sub(self.files[1])),
            (6, files[2].saturating_sub(self.files[2])),
            (9, files[3].saturating_sub(self.files[3])),
            (10, wall),
            (11, walked()[0].saturating_sub(self.walked[0])),
            (12, walked()[1].saturating_sub(self.walked[1])),
            (14, files[4].saturating_sub(self.files[4])),
            (15, Self::spanned().saturating_sub(self.spanned)),
            (
                16,
                lsm::counted::SPANS
                    .refetched()
                    .saturating_sub(self.refetched),
            ),
        ]
    }

    /// The work since [`Self::now`], `store` the same store or none.
    pub(super) fn add(self, store: Option<&EmbeddedStore>) {
        spend(&self.since(store));
    }

    /// [`Self::now`] for a maintenance step, an operation of its own: the units the operation
    /// before it reached count again.
    pub(super) fn apart(store: Option<&EmbeddedStore>) -> Self {
        lsm::counted::SPANS.begin();
        Self::now(store)
    }

    /// A maintenance step's work since [`Self::now`], `store` the same store, set aside for the
    /// step's meter to judge as `op` ([`MAINTAIN`] or [`IDLE`]). A wake that handed out no step
    /// did no file or engine work and is none.
    pub(super) fn stepped(self, store: Option<&EmbeddedStore>, op: &'static str) {
        let mut spent = [0; COUNTERS.len()];
        for (at, count) in self.since(store) {
            spent[at] = count;
        }
        lsm::counted::SPANS.end();
        if spent[2..7].iter().all(|count| *count == 0) && spent[9] == 0 && spent[14] == 0 {
            return;
        }
        STEPPED.with(|stepped| {
            let mut held = stepped.take();
            held.push((op, spent));
            stepped.set(held);
        });
    }

    /// A close's work since [`Self::now`], set aside with `closes`, the bytes it closes, for the
    /// step's meter to judge as [`CLOSE`], or as [`CLOSE_COLD`] where a builder opened cold during
    /// it, `cold` being [`Self::cold`] before it.
    pub(super) fn closed(self, closes: u64, cold: u64) {
        let mut spent = [0; COUNTERS.len()];
        for (at, count) in self.since(None) {
            spent[at] = count;
        }
        let op = if Self::cold() > cold {
            CLOSE_COLD
        } else {
            CLOSE
        };
        CLOSED.set(Some((spent, closes, op)));
    }

    /// The builders opened cold so far (`lsm::counted::COLD`).
    pub(super) fn cold() -> u64 {
        lsm::counted::COLD.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// One probed operation's counts, the row value's bytes after it, the records it carried and the
/// elements the answers it landed carried.
#[derive(Clone, Copy)]
struct Sample {
    counts: Spent,
    bytes: u64,
    records: u64,
    elements: u64,
}

/// A history's probed steps, by the operation kind each is judged as, and their samples.
pub(super) struct Meter {
    labels: Vec<Option<&'static str>>,
    samples: BTreeMap<&'static str, Vec<Sample>>,
}

impl Meter {
    pub(super) fn begin() -> Spent {
        lsm::counted::SPANS.begin();
        CARRIED.set(0);
        SPENT.with(Cell::get)
    }

    pub(super) fn end(&mut self, step: usize, before: Spent, bytes: u64, records: u64) {
        lsm::counted::SPANS.end();
        let closed = CLOSED.take();
        for (op, counts) in STEPPED.take() {
            self.samples.entry(op).or_default().push(Sample {
                counts,
                bytes: 0,
                records: 1,
                elements: 0,
            });
        }
        let Some(Some(label)) = self.labels.get(step) else {
            return;
        };
        let now = SPENT.with(Cell::get);
        let mut counts = [0; COUNTERS.len()];
        for ((count, now), before) in counts.iter_mut().zip(now).zip(before) {
            *count = now.saturating_sub(before);
        }
        if let Some((closed, closes, op)) = closed {
            for (count, closed) in counts.iter_mut().zip(closed) {
                *count = count.saturating_sub(closed);
            }
            self.samples.entry(op).or_default().push(Sample {
                counts: closed,
                bytes: closes,
                records: 1,
                elements: 0,
            });
        }
        self.samples.entry(label).or_default().push(Sample {
            counts,
            bytes,
            records,
            elements: CARRIED.get(),
        });
    }
}

/// `growth.ts`, `neutral`: a write's pick that keeps the field's size.
fn neutral(kind: Kind, at: usize) -> f64 {
    match kind {
        Kind::Text => {
            if at.is_multiple_of(2) {
                0.0
            } else {
                0.7
            }
        }
        Kind::List | Kind::Tree | Kind::Outline => 0.9,
        Kind::Rich => 0.8,
        Kind::Map => 0.5,
        Kind::Object => 1.9 / 6.0,
        Kind::Paper => 0.475,
    }
}

/// `growth.ts`, `Growth.history`'s steps as they are taken.
struct Built {
    kind: Kind,
    random: Random,
    writes: usize,
    steps: Vec<Step>,
    labels: Vec<Option<&'static str>>,
}

impl Built {
    fn take(&mut self, step: Step, label: Option<&'static str>) {
        self.steps.push(step);
        self.labels.push(label);
    }

    /// On the records axis, a close and reopen of the writer before its push, unprobed: the close
    /// folds what its log holds into a segment (docs/spec/storage/close.md, Steps), so the push's
    /// keys lie past the fold bound at both sizes (docs/engineering/shape.yaml, Gates), not in the
    /// memtable at the smaller only.
    fn fold(&mut self, axis: Axis) {
        if axis == Axis::Records {
            self.take(Step::Reopen { d: 0 }, None);
        }
    }

    fn pick(&mut self) -> f64 {
        let pick = neutral(self.kind, self.writes);
        self.writes += 1;
        pick
    }

    fn write(&mut self, d: usize, label: Option<&'static str>) {
        let pick = self.pick();
        let at = self.random.next();
        self.take(
            Step::Write {
                d,
                pick,
                at,
                run: 0.5,
            },
            label,
        );
    }
}

/// `growth.ts`, `Growth.history`: the same steps, with an idle turn of each device, a `reopen` of
/// the held device ending each probe round, and the room rank `held_room_ranked` gives each of its
/// writes (docs/spec/sync/peers.yaml, Folded).
fn history(
    kind: Kind,
    axis: Axis,
    n: usize,
    rounds: usize,
) -> (History, Vec<Option<&'static str>>) {
    let at = |of: Axis, base: usize| if of == axis { n } else { base };
    let (items, cycles, records, pending, writers) = (
        at(Axis::Items, held(kind)),
        at(Axis::History, 0),
        at(Axis::Records, 1),
        at(Axis::Queued, 0),
        at(Axis::Writers, 2),
    );
    let mut built = Built {
        kind,
        random: Random::new(SEED),
        writes: 0,
        steps: Vec::new(),
        labels: Vec::new(),
    };
    let mut refused = Random::new(SEED + 1);
    let mut queued = Random::new(SEED + 2);
    let devices = writers.max(2);
    for d in 2..devices {
        built.write(d, None);
        built.take(Step::Push { d, stale: 0 }, None);
    }
    if devices > 2 {
        built.take(Step::Settle, None);
    }
    if axis == Axis::Writers {
        for d in 2..devices {
            built.write(d, None);
        }
    }
    for _ in 0..cycles {
        built.write(0, None);
        built.take(Step::Push { d: 0, stale: 0 }, None);
        built.take(Step::Settle, None);
    }
    if cycles > 0 {
        built.take(Step::Sync { d: 0 }, None);
    }
    for _ in 0..pending {
        let pick = built.pick();
        let at = queued.next();
        built.take(
            Step::Write {
                d: 1,
                pick,
                at,
                run: 0.5,
            },
            None,
        );
        built.take(Step::Ranked { d: 1 }, None);
    }
    for _ in 0..rounds {
        for _ in 1..records {
            built.write(0, None);
        }
        built.write(0, Some("write"));
        built.fold(axis);
        built.take(Step::Push { d: 0, stale: 0 }, Some("push"));
        let pick = built.pick();
        let at = built.random.next();
        built.take(Step::Hosted { pick, at, stale: 0 }, Some("hosted"));
        built.take(Step::Settle, Some("settle"));
        built.take(Step::Sync { d: 0 }, Some("sync"));
        if axis == Axis::Writers {
            built.take(Step::Switched { d: devices - 1 }, Some("switched"));
        }
        let pick = built.pick();
        let at = refused.next();
        built.fold(axis);
        built.take(Step::Refuse { d: 0, pick, at }, Some(REFUSE));
        built.take(Step::Idle { d: 0 }, None);
        built.write(1, Some(WRITTEN));
        built.take(Step::Ranked { d: 1 }, Some("rank:held"));
        built.take(Step::Idle { d: 1 }, None);
        built.take(Step::Sync { d: 1 }, Some("sync:held"));
        built.take(Step::Reopen { d: 1 }, Some("reopen:held"));
    }
    let history = History {
        kind,
        size: items,
        devices,
        steps: built.steps,
        unstarted: false,
        named: false,
        born: false,
        writers: Writers::Each,
        keys: if matches!(kind, Kind::Map) {
            items
        } else {
            KEYS.len()
        },
    };
    (history, built.labels)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    match values.len() {
        0 => 0.0,
        len if len % 2 == 1 => values.get(mid).copied().unwrap_or(0.0),
        _ => f64::midpoint(
            values.get(mid - 1).copied().unwrap_or(0.0),
            values.get(mid).copied().unwrap_or(0.0),
        ),
    }
}

/// `growth.ts`, `Judged`: one counter of one operation kind at `s` and `10s`.
struct Judged {
    small: f64,
    big: f64,
    units: [f64; 2],
    growth: f64,
    /// For a pair judged by its bound ([`SPLITS`]) instead of its growth: the most any sample
    /// counted a unit, and the bound.
    bound: Option<(f64, f64)>,
}

impl Judged {
    fn new(small: &[(f64, f64)], big: &[(f64, f64)]) -> Self {
        let counts = |at: &[(f64, f64)]| median(at.iter().map(|(count, _)| *count).collect());
        let units = |at: &[(f64, f64)]| median(at.iter().map(|(_, units)| *units).collect());
        let unit =
            |at: &[(f64, f64)]| median(at.iter().map(|(count, units)| count / units).collect());
        let (a, b) = (unit(small), unit(big));
        Self {
            small: counts(small),
            big: counts(big),
            units: [units(small), units(big)],
            growth: if a == 0.0 {
                if b == 0.0 { 1.0 } else { f64::INFINITY }
            } else {
                b / a
            },
            bound: None,
        }
    }

    /// Judged by `bound` a placed unit, each sample's `(count, units placed)`, instead of by its
    /// growth.
    fn within(mut self, samples: &[(f64, f64)], bound: f64) -> Self {
        let most = samples
            .iter()
            .map(|(count, placed)| count / placed)
            .fold(0.0, f64::max);
        self.bound = Some((most, bound));
        self
    }

    fn red(&self) -> bool {
        if let Some((most, bound)) = self.bound {
            return most > bound;
        }
        self.growth > 2.0 && self.big - self.small * (self.units[1] / self.units[0]) >= SLACK
    }
}

/// One input an operation's counter is judged against: a sample's units of it.
type Input = fn(&Sample) -> f64;

/// The independent inputs the counter at `index` of `op` is judged against, each apart: a pair is
/// red only where its count outgrows every one, so it is held to the fastest of what it touches and
/// a product of inputs never stands for one. A landing ([`LANDS`]) touches its records and the bytes
/// its answer carries; those bytes themselves are judged against the inputs that are not the wire,
/// its records, the row's value and the elements the answer carries. A reopen or a close touches its
/// records and the row's value or the bytes it closes.
fn inputs(op: &str, index: usize) -> &'static [Input] {
    if LANDS.contains(&op) && index == ANSWERED {
        &[records, valued, carried]
    } else if LANDS.contains(&op) {
        &[records, answered]
    } else if op == REOPEN || CLOSES.contains(&op) {
        &[records, valued]
    } else {
        &[records]
    }
}

#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn records(sample: &Sample) -> f64 {
    sample.records.max(1) as f64
}

#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn answered(sample: &Sample) -> f64 {
    sample.counts[ANSWERED].max(1) as f64
}

#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn valued(sample: &Sample) -> f64 {
    sample.bytes.max(1) as f64
}

#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn carried(sample: &Sample) -> f64 {
    sample.elements.max(1) as f64
}

#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn judge(
    small: &BTreeMap<&'static str, Vec<Sample>>,
    big: &BTreeMap<&'static str, Vec<Sample>>,
    found: &mut dyn FnMut(&str, &str, &Judged),
) -> usize {
    let mut pairs = 0;
    for (op, at) in small
        .iter()
        .filter(|(op, _)| **op != MAINTAIN && **op != IDLE)
    {
        let grown = big.get(op).map_or(&[][..], Vec::as_slice);
        for (index, counter) in COUNTERS
            .iter()
            .enumerate()
            .filter(|(_, counter)| ![FETCHED, WALL, SPANNED].contains(*counter))
        {
            let pick = |samples: &[Sample], input: Input| -> Vec<(f64, f64)> {
                samples
                    .iter()
                    .map(|sample| {
                        (
                            sample.counts.get(index).copied().unwrap_or(0) as f64,
                            input(sample),
                        )
                    })
                    .collect()
            };
            let judged = inputs(op, index)
                .iter()
                .map(|input| Judged::new(&pick(at, *input), &pick(grown, *input)))
                .min_by(|a, b| a.growth.total_cmp(&b.growth))
                .unwrap_or_else(|| Judged::new(&pick(at, records), &pick(grown, records)));
            let judged = if (*op == REOPEN || *op == WRITTEN || *op == PUSH || *op == REFUSE)
                && *counter == WALKED
            {
                let placed: Vec<(f64, f64)> = at
                    .iter()
                    .chain(grown)
                    .map(|sample| {
                        (
                            sample.counts.get(index).copied().unwrap_or(0) as f64,
                            sample.records.max(1) as f64,
                        )
                    })
                    .collect();
                judged.within(&placed, SPLITS)
            } else if *counter == SEGMENT && !judged.red() {
                judged.within(&reached(at.iter().chain(grown)), 1.0)
            } else {
                judged
            };
            if judged.small == 0.0 && judged.big == 0.0 && !judged.red() {
                continue;
            }
            pairs += 1;
            found(op, counter, &judged);
        }
    }
    pairs
}

fn run(
    model: &mut Model,
    kind: Kind,
    axis: Axis,
    n: usize,
    rounds: usize,
) -> Result<BTreeMap<&'static str, Vec<Sample>>, String> {
    let began = Instant::now();
    let (history, labels) = history(kind, axis, n, rounds);
    let mut system = System::new(&history, kind.schema(), model, false);
    system.growth = Some(Meter {
        labels,
        samples: BTreeMap::new(),
    });
    let ran = system.run();
    // Each size printed as it ends, so a slow sweep shows where it is; wall time is reported,
    // never judged.
    let (kind, axis, wall) = (kind.name(), axis.name(), began.elapsed().as_secs_f64());
    println!("growth: ran device {kind} {axis} at {n} in {wall:.1} s");
    if let Some(failure) = ran.failure {
        return Err(format!(
            "{} at step {}: {}",
            failure.check, failure.step, failure.message
        ));
    }
    Ok(system
        .growth
        .map_or_else(BTreeMap::new, |meter| meter.samples))
}

/// `growth.ts`, `Listed`: a red the integrator listed in
/// `packages/embedded/bench/oracle/reds.json`.
struct Listed {
    kind: String,
    axis: String,
    op: String,
    counter: String,
    bound: Bound,
    owner: String,
}

/// What a listed red stands within: its growth, or, for a red from none, the count a op at the
/// larger size (`most`), since a growth from none is no number, or, for a red judged by its bound,
/// the most it may stand past it (`within`): a growth sweep's segment reads a unit reached, a
/// tail's rounds reading more segment units than they reach.
#[derive(Clone, Copy)]
enum Bound {
    Growth(f64),
    Most(f64),
    Within(f64),
}

/// The listed reds: growth rows, and the twin's failure classes (rows naming a `class`).
pub(super) const REDS: &str = include_str!("../../../../packages/embedded/bench/oracle/reds.json");

/// `growth.ts`, `Baseline`: the known reds; a listed red no worse than listed is reported, and an
/// unlisted red, a listed one grown worse and a listed row no longer red fail the sweep.
struct Baseline {
    listed: Vec<Listed>,
    seen: Vec<bool>,
}

impl Baseline {
    fn decode(input: &str) -> Option<Self> {
        let rows = serde_json::from_str::<Json>(input).ok()?;
        let text = |row: &Json, key: &str| row.get(key)?.as_str().map(str::to_owned);
        let listed: Vec<Listed> = rows
            .as_array()?
            .iter()
            .filter(|row| {
                row.get("side").and_then(Json::as_str) == Some("device")
                    && row.get("class").is_none()
            })
            .map(|row| {
                Some(Listed {
                    kind: text(row, "kind")?,
                    axis: text(row, "axis")?,
                    op: text(row, "op")?,
                    counter: text(row, "counter")?,
                    bound: match (row.get("most"), row.get("within")) {
                        (Some(most), _) => Bound::Most(most.as_f64()?),
                        (None, Some(within)) => Bound::Within(within.as_f64()?),
                        (None, None) => Bound::Growth(row.get("growth")?.as_f64()?),
                    },
                    owner: text(row, "owner")?,
                })
            })
            .collect::<Option<_>>()?;
        Some(Self {
            seen: vec![false; listed.len()],
            listed,
        })
    }

    /// The row a red of `kind`, `axis`, `op` and `counter` at `growth` stands within, or none
    /// where it fails: unlisted, or worse than listed.
    fn within(&mut self, red: [&str; 4], judged: &Judged) -> Option<&Listed> {
        let at = self.listed.iter().position(|row| {
            [
                row.kind.as_str(),
                row.axis.as_str(),
                row.op.as_str(),
                row.counter.as_str(),
            ] == red
        })?;
        if let Some(seen) = self.seen.get_mut(at) {
            *seen = true;
        }
        self.listed.get(at).filter(|row| match row.bound {
            Bound::Growth(growth) => (judged.growth * 10.0).round() / 10.0 <= growth,
            Bound::Most(most) => judged.growth.is_infinite() && judged.big <= most,
            Bound::Within(within) => judged.bound.is_some_and(|(most, _)| most <= within),
        })
    }

    /// Prints each row of a (kind, axis) `swept` that found no red, but where `failed` names it,
    /// and answers how many.
    fn stale(&self, swept: &[(String, String)], failed: &[(String, String)]) -> usize {
        let mut stale = 0;
        for (row, seen) in self.listed.iter().zip(&self.seen) {
            let at = (row.kind.clone(), row.axis.clone());
            if *seen || !swept.contains(&at) || failed.contains(&at) {
                continue;
            }
            stale += 1;
            println!(
                "growth: RED {} is no longer red: delete its row in bench/oracle/reds.json",
                Self::line(row)
            );
        }
        stale
    }

    fn line(row: &Listed) -> String {
        format!(
            "device {} {} {} {} (owner {}, listed at {})",
            row.kind,
            row.axis,
            row.op,
            row.counter,
            row.owner,
            match row.bound {
                Bound::Growth(growth) => format!("{growth}x"),
                Bound::Most(most) => format!("at most {most} a op from none"),
                Bound::Within(within) => format!("at most {within} past its bound"),
            }
        )
    }
}

fn fixed(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        format!("{n:.1}")
    }
}

/// Prints the red `judged` of `kind`'s `op` and `counter` on `axis`, and answers whether
/// [`Baseline`] lists it.
fn report(
    baseline: &mut Baseline,
    kind: &str,
    axis: Axis,
    op: &str,
    counter: &str,
    judged: &Judged,
) -> bool {
    let within = baseline
        .within([kind, axis.name(), op, counter], judged)
        .map(Baseline::line);
    println!(
        "growth: {} device {} {} {op} {counter}: {} a op -> {} ({} a unit; units {} -> {}); seed {SEED}, replay: twin growth {} {}{}",
        if within.is_some() { "listed" } else { "RED" },
        kind,
        axis.name(),
        fixed(judged.small),
        fixed(judged.big),
        match judged.bound {
            Some((most, bound)) =>
                format!("at most {most:.2} a placed unit past its bound {bound}"),
            None if judged.growth.is_finite() => format!("{:.1}x", judged.growth),
            None => "from 0".to_owned(),
        },
        fixed(judged.units[0]),
        fixed(judged.units[1]),
        kind,
        axis.name(),
        within
            .as_ref()
            .map_or_else(String::new, |row| format!("; {row}"))
    );
    within.is_some()
}

/// The sweep over `kind` and `axis` (every one where none is named): every red printed, one line
/// an axis; whether none was.
pub(super) fn sweep(model: &mut Model, kind: Option<&str>, axis: Option<&str>) -> bool {
    let Some(mut baseline) = Baseline::decode(REDS) else {
        println!("growth: RED device: bench/oracle/reds.json does not decode");
        return false;
    };
    let (mut reds, mut known) = (usize::from(!controls::held()), 0);
    let mut swept: Vec<(String, String)> = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    for (axis, s) in AXES
        .into_iter()
        .filter(|(each, _)| axis.is_none_or(|name| name == each.name()))
    {
        let mut pairs = 0;
        let mut worst: Option<(String, f64)> = None;
        let mut kinds = 0;
        let subjects: Vec<(&str, Option<Kind>)> = if axis == Axis::Rows {
            vec![(rows::STORE, None)]
        } else {
            KINDS
                .into_iter()
                .map(|each| (each.name(), Some(each)))
                .collect()
        };
        for (name, held) in subjects
            .into_iter()
            .filter(|(each, _)| kind.is_none_or(|wanted| wanted == *each))
        {
            kinds += 1;
            swept.push((name.to_owned(), axis.name().to_owned()));
            let sized = match (axis, held) {
                (Axis::Items, Some(Kind::Text | Kind::Rich)) => CHARACTERS,
                (Axis::Items, Some(Kind::Map)) => KEYED,
                _ => s,
            };
            let mut at = |size: usize| match held {
                Some(held) => run(model, held, axis, size, ROUNDS),
                None => rows::probe(size),
            };
            let (small, big) = (at(sized), at(10 * sized));
            let (small, big) = match (small, big) {
                (Ok(small), Ok(big)) => (small, big),
                (Err(failure), _) | (_, Err(failure)) => {
                    reds += 1;
                    failed.push((name.to_owned(), axis.name().to_owned()));
                    println!(
                        "growth: RED device {name} {}: the history failed its checks: {failure}",
                        axis.name()
                    );
                    continue;
                }
            };
            pairs += judge(&small, &big, &mut |op, counter, judged| {
                if judged.bound.is_none()
                    && worst.as_ref().is_none_or(|(_, most)| judged.growth > *most)
                {
                    worst = Some((format!("{name} {op} {counter}"), judged.growth));
                }
                if !judged.red() {
                    return;
                }
                if report(&mut baseline, name, axis, op, counter, judged) {
                    known += 1;
                } else {
                    reds += 1;
                }
            });
        }
        println!(
            "growth: device {} {s} -> {}{}: {kinds} kind(s), {pairs} (operation, counter) pairs judged; largest {}",
            axis.name(),
            10 * s,
            if axis == Axis::Items {
                format!(
                    " (a text's characters {CHARACTERS} -> {}, a map's keys {KEYED} -> {})",
                    10 * CHARACTERS,
                    10 * KEYED
                )
            } else {
                String::new()
            },
            worst.map_or_else(
                || "none".to_owned(),
                |(what, growth)| format!("{what} {growth:.2}x a unit")
            )
        );
    }
    reds += baseline.stale(&swept, &failed) + usize::from(full());
    println!(
        "growth: device {}, {known} listed",
        if reds == 0 {
            "no red".to_owned()
        } else {
            format!("{reds} red")
        }
    );
    reds == 0
}

/// The multiple of its p50 an operation's most expensive steady round may cost (`twin tails`).
const TAIL: f64 = 4.0;
/// The counters `twin tails` judges: counted work. Bytes are reported, never judged, since a
/// bounded reservation (a run's slab, the outbox's zeros) is bytes held, not work done.
const COUNTED: [&str; 6] = [
    "allocations",
    "engine ops",
    "engine steps",
    "file writes",
    "file reads",
    "ops sent",
];

/// Each sample's [`SEGMENT`] reads and the [`SPANNED`] units its keys reached.
#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn reached<'s>(samples: impl Iterator<Item = &'s Sample>) -> Vec<(f64, f64)> {
    let count = |sample: &Sample, name: &str| {
        COUNTERS
            .iter()
            .position(|counter| *counter == name)
            .and_then(|at| sample.counts.get(at).copied())
            .unwrap_or(0) as f64
    };
    samples
        .map(|sample| (count(sample, SEGMENT), count(sample, SPANNED)))
        .collect()
}

/// An operation's [`SEGMENT`] reads against the [`SPANNED`] units its keys reached
/// (`twin tails`): a round that read more segment units than its keys reach is red, whether or
/// not a fold before it left those keys in a segment. Answers whether one did.
fn spans(baseline: &mut Baseline, kind: &str, op: &str, at: &[Sample]) -> bool {
    let rounds = reached(at.iter().skip(1));
    if rounds.iter().all(|(reads, _)| *reads == 0.0) {
        return false;
    }
    let over = overspent(&rounds);
    let (reads, spanned) = rounds
        .iter()
        .copied()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or_default();
    #[expect(clippy::cast_precision_loss, reason = "rounds far below 2^52")]
    let judged = Judged {
        small: 0.0,
        big: 0.0,
        units: [1.0, 1.0],
        growth: 1.0,
        bound: Some((over as f64, 0.0)),
    };
    let within = (over > 0)
        .then(|| {
            baseline
                .within([kind, TAILS, op, SEGMENT], &judged)
                .map(Baseline::line)
        })
        .flatten();
    let red = over > 0 && within.is_none();
    println!(
        "tails: {}{kind} {op} {SEGMENT} within {SPANNED}: {over} over, most {} of {}{}",
        match (red, &within) {
            (true, _) => "RED ",
            (false, Some(_)) => "listed ",
            (false, None) => "",
        },
        fixed(reads),
        fixed(spanned),
        within.map_or_else(String::new, |row| format!("; {row}")),
    );
    red
}
/// Answers whether an operation reached more segment units than `lsm::counted::SPANS` holds,
/// which leaves its [`SPANNED`] count no measure, printing it if so.
fn full() -> bool {
    let full = lsm::counted::SPANS.full();
    if full {
        println!(
            "growth: RED device: an operation reached more segment units than lsm::counted::SPANS holds, so its span is no measure"
        );
    }
    full
}

/// Answers whether a round fetched a block its step's hold already read ([`REFETCHED`]),
/// printing the rounds that did.
fn refetched(kind: &str, op: &str, at: &[Sample]) -> bool {
    let Some(index) = COUNTERS.iter().position(|counter| *counter == REFETCHED) else {
        return false;
    };
    let counts = at
        .iter()
        .skip(1)
        .map(|sample| sample.counts.get(index).copied().unwrap_or(0));
    let (over, most) = counts.fold((0, 0), |(over, most), count| {
        (over + usize::from(count > 0), most.max(count))
    });
    if over > 0 {
        println!("tails: RED {kind} {op} {REFETCHED}: {over} rounds, most {most}");
    }
    over > 0
}

/// The axis a listed tail's row names in bench/oracle/reds.json.
const TAILS: &str = "tails";

/// The rounds whose [`SEGMENT`] reads exceed the [`SPANNED`] units their keys reached.
fn overspent(rounds: &[(f64, f64)]) -> usize {
    rounds
        .iter()
        .filter(|(reads, spanned)| reads > spanned)
        .count()
}

/// A step's or a reopen's written bytes against their bound (`twin tails`): a step's one
/// `lsm::STEP` write, a reopen's bytes the open read. Answers whether one wrote past it unlisted;
/// a listed row bounds the most bytes a round may write past it.
fn bounded(baseline: &mut Baseline, kind: &str, op: &str, at: &[Sample]) -> bool {
    let count = |sample: &Sample, name: &str| {
        COUNTERS
            .iter()
            .position(|counter| *counter == name)
            .and_then(|at| sample.counts.get(at).copied())
            .unwrap_or(0)
    };
    let bound = |sample: &Sample| match op {
        MAINTAIN | IDLE => Some(lsm::STEP as u64),
        REOPEN => Some(count(sample, FETCHED)),
        _ => None,
    };
    let rounds: Vec<(u64, u64)> = at
        .iter()
        .skip(1)
        .filter_map(|sample| Some((count(sample, FILE_BYTES), bound(sample)?)))
        .collect();
    let Some(most) = rounds.iter().copied().max_by_key(|(written, _)| *written) else {
        return false;
    };
    let over = rounds
        .iter()
        .filter(|(written, bound)| written > bound)
        .count();
    let past = rounds
        .iter()
        .map(|(written, bound)| written.saturating_sub(*bound))
        .max()
        .unwrap_or(0);
    #[expect(clippy::cast_precision_loss, reason = "bytes far below 2^52")]
    let judged = Judged {
        small: 0.0,
        big: 0.0,
        units: [1.0, 1.0],
        growth: 1.0,
        bound: Some((past as f64, 0.0)),
    };
    let within = (over > 0)
        .then(|| {
            baseline
                .within([kind, TAILS, op, FILE_BYTES], &judged)
                .map(Baseline::line)
        })
        .flatten();
    let red = over > 0 && within.is_none();
    println!(
        "tails: {}{kind} {op} written within its bound: {over} over, most written {} of {}{}",
        match (red, &within) {
            (true, _) => "RED ",
            (false, Some(_)) => "listed ",
            (false, None) => "",
        },
        most.0,
        most.1,
        within.map_or_else(String::new, |row| format!("; {row}")),
    );
    red
}

/// `twin tails [kind] [rounds]`: the tail gate's rule over the growth sweep's histories, `rounds`
/// probe rounds at the items axis's `s`, every round the same size (`neutral` writes), so an
/// operation's counts are judged as they are, not by units: the held device's unsent records grow
/// a round at a time and would read as a falling cost. Its first round, a first touch, is left out.
/// Every counter prints p50, p99, p999, max and mean an operation and the round that paid the max;
/// a counted one ([`COUNTED`]) whose max exceeds [`TAIL`] times its p50 by at least [`SLACK`]
/// counts is red, save its [`SEGMENT`] reads, red in a round that read more segment units than its
/// keys reach ([`SPANNED`]). A close ([`CLOSE`]) is judged per kilobyte of what it closes, its file bytes
/// too, since a close that finishes a merge under way writes that merge, not its own share. A
/// reopen's writes ([`REOPEN`]) are judged by the bytes the open read: one that wrote more is red.
/// A maintenance step ([`MAINTAIN`]) is judged by its bound, one `lsm::STEP` write of what it
/// builds (docs/spec/storage/maintenance.md, Bounded): most steps only buffer, and the one that
/// writes a block writes it whole, so its p50 says nothing of its bound. An idle wake's step
/// ([`IDLE`]) is judged so too. Wall time ([`WALL`]) is reported, never judged.
/// Answers whether none was.
#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
pub(super) fn tails(model: &mut Model, kind: Option<&str>, rounds: usize) -> bool {
    let Some(mut baseline) = Baseline::decode(REDS) else {
        println!("tails: RED device: bench/oracle/reds.json does not decode");
        return false;
    };
    let (mut swept, mut failed) = (Vec::new(), Vec::new());
    let mut reds = usize::from(!controls::held());
    for kind in KINDS
        .into_iter()
        .filter(|each| kind.is_none_or(|name| name == each.name()))
    {
        let sized = match kind {
            Kind::Text | Kind::Rich => CHARACTERS,
            Kind::Map => KEYED,
            _ => 400,
        };
        swept.push((kind.name().to_owned(), TAILS.to_owned()));
        let samples = match run(model, kind, Axis::Items, sized, rounds) {
            Ok(samples) => samples,
            Err(failure) => {
                reds += 1;
                failed.push((kind.name().to_owned(), TAILS.to_owned()));
                println!("tails: RED {} failed its checks: {failure}", kind.name());
                continue;
            }
        };
        for (op, at) in &samples {
            reds += usize::from(bounded(&mut baseline, kind.name(), op, at));
            reds += usize::from(spans(&mut baseline, kind.name(), op, at));
            reds += usize::from(refetched(kind.name(), op, at));
            for (index, counter) in COUNTERS.iter().enumerate() {
                let mut units: Vec<(f64, usize)> = at
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(round, sample)| {
                        let count = sample.counts.get(index).copied().unwrap_or(0) as f64;
                        if CLOSES.contains(op) {
                            (count * 1000.0 / sample.bytes.max(1) as f64, round)
                        } else {
                            (count, round)
                        }
                    })
                    .collect();
                if units.iter().all(|(unit, _)| *unit == 0.0) {
                    continue;
                }
                units.sort_by(|a, b| a.0.total_cmp(&b.0));
                let n = units.len();
                let q = |per_mille: usize| {
                    units
                        .get((n * per_mille / 1000).min(n - 1))
                        .map_or(0.0, |unit| unit.0)
                };
                let (max, round) = units.last().copied().unwrap_or((0.0, 0));
                let mean = units.iter().map(|unit| unit.0).sum::<f64>() / n as f64;
                let p50 = q(500);
                let judged = if *op == MAINTAIN || *op == IDLE {
                    false
                } else if *op == REOPEN {
                    COUNTED.contains(counter) && *counter != "file writes"
                } else {
                    COUNTED.contains(counter) || (CLOSES.contains(op) && *counter == "file bytes")
                };
                let red = judged && max > TAIL * p50 && max - p50 >= SLACK;
                reds += usize::from(red);
                println!(
                    "tails: {}{} {op} {counter}: p50 {} p99 {} p999 {} max {} (round {round}), mean {}, max/p50 {} over {n}",
                    if red { "RED " } else { "" },
                    kind.name(),
                    fixed(p50),
                    fixed(q(990)),
                    fixed(q(999)),
                    fixed(max),
                    fixed(mean),
                    if p50 == 0.0 {
                        "from 0".to_owned()
                    } else {
                        format!("{:.1}x", max / p50)
                    },
                );
            }
        }
    }
    println!(
        "tails: a maintenance step's hold kept at most {} bytes",
        lsm::counted::HELD.load(std::sync::atomic::Ordering::Relaxed)
    );
    reds += baseline.stale(&swept, &failed) + usize::from(full());
    println!(
        "tails: device {}, max within {TAIL}x of p50 on {}",
        if reds == 0 {
            "no red".to_owned()
        } else {
            format!("{reds} red")
        },
        COUNTED.join(", ")
    );
    reds == 0
}
