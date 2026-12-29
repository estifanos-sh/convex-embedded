//! `bench-store twin kept`: what one commit of a local table's row and one open write to and read
//! from the outbox's files, and what those files hold, as N rows stand, in a process that lives and
//! in processes that end every so many commits (docs/spec/principles.yaml, Cost). `twin kept
//! <rows> <commits a process> <seed>` runs one case.

use std::collections::BTreeMap;
use std::ops::{Bound, ControlFlow};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lsm::counted::{Class, Counted, Counts, Tally};
use lsm::{Next, Order, Wake};
use sequence::room::{Author, FrameId, Header, Scope};
use storage::outbox::AROUND;
use storage::room::{Effect, Keep, Motion, Named, Pushed, Room, Taken};
use storage::{
    EmbeddedStore, RunEffects, RunFinish, RunStart, RunWrite, StoreSchema, TableDef, TablePlacement,
};
use value::{Object, Value};

use super::history::Random;
use super::{Out, held};

const TABLE: &str = "kept";
pub(super) const FIELD: usize = 225;
/// The times each row is written.
const WRITES: u32 = 4;
const SEEDS: [u32; 3] = [1, 2, 3];
/// A frame of no records: what seals a frame, and its mark.
const EMPTY: u64 = AROUND as u64 + 8;
const SMALL: u32 = 10_000;
const LARGE: u32 = 100_000;
/// A row count and the commits a process lives.
type Case = (u32, Option<usize>);

/// The row counts, each with the commits a process lives: `None` lives through them all, and is
/// what the others of its size are judged against. They run cheapest first, so each case is judged
/// against runs already printed.
const CASES: [Case; 7] = [
    (SMALL, None),
    (LARGE, None),
    (SMALL, Some(100)),
    (SMALL, Some(10)),
    (LARGE, Some(100)),
    (SMALL, Some(1)),
    (LARGE, Some(10)),
];

/// The bytes the outbox's files of calls and its kept files moved.
#[derive(Clone, Copy, Default)]
struct Moved {
    calls: u64,
    kept: u64,
}

impl Moved {
    const fn both(self) -> u64 {
        self.calls + self.kept
    }
}

/// What one commit or one open moved.
#[derive(Clone, Copy, Default)]
struct Step {
    written: Moved,
    read: Moved,
    /// Files of calls it emptied: a compaction begins by emptying the other one.
    emptied: u64,
}

/// The commit or open that moved the most, the `commit`th of the script and the `lived`th of its
/// process.
#[derive(Clone, Copy, Default)]
struct Most {
    step: Step,
    commit: usize,
    lived: usize,
    /// Of a commit's written bytes, those its own `finish` wrote; the rest is maintenance.
    inside: u64,
}

impl Most {
    fn keep(&mut self, other: Self, of: fn(&Step) -> u64) {
        if of(&other.step) > of(&self.step) {
            *self = other;
        }
    }
}

/// The opens that ran a compaction, or those that ran none: their count and the most one did.
#[derive(Clone, Copy, Default)]
struct Opens {
    count: u64,
    written: u64,
    read: u64,
    /// Of the most written, the bytes the files of calls had taken since their last sync.
    uncovered: u64,
    /// Written past those bytes and the frame of the commit before the open
    /// (docs/spec/storage/outbox.md, Rewritten).
    past: u64,
}

impl Opens {
    fn count(&mut self, step: Step, (uncovered, frame): (u64, u64)) {
        let written = step.written.both();
        self.count += 1;
        if written > self.written {
            (self.written, self.uncovered) = (written, uncovered);
        }
        self.read = self.read.max(step.read.both());
        self.past = self.past.max(written.saturating_sub(uncovered + frame));
    }
}

#[derive(Clone, Copy, Default)]
struct Ran {
    /// Without a compaction, then with one.
    opens: [Opens; 2],
    /// Written by each of two opens with no write between them, after the script.
    idle: [u64; 2],
    commit: Most,
    open_written: Most,
    open_read: Most,
    held: u64,
    written: u64,
    committed: u64,
}

impl Ran {
    fn commit_written(&self) -> u64 {
        self.commit.step.written.both()
    }

    fn open_written(&self) -> u64 {
        self.open_written.step.written.both()
    }

    fn open_read(&self) -> u64 {
        self.open_read.step.read.both()
    }

    const fn held(&self) -> u64 {
        self.held
    }
}

/// The bytes the files of calls had taken at their last sync, and their syncs then.
static COVERED: AtomicU64 = AtomicU64::new(0);
static SYNCS: AtomicU64 = AtomicU64::new(0);

/// A sync is counted before its phase is entered, so one of a file of calls covers every byte its
/// files had taken by now.
fn entered(label: &'static str) {
    if label == "file sync" {
        let [calls, _] = tallies();
        if calls.syncs > SYNCS.swap(calls.syncs, Ordering::Relaxed) {
            COVERED.store(calls.bytes, Ordering::Relaxed);
        }
    }
}

const fn exited() {}

fn tallies() -> [Tally; 2] {
    let all = storage::FILES.read();
    [Class::Outbox, Class::Kept].map(|class| all[class as usize])
}

fn since(before: [Tally; 2]) -> Step {
    let [calls, kept] = tallies();
    let [calls, kept] = [calls.since(before[0]), kept.since(before[1])];
    Step {
        written: Moved {
            calls: calls.bytes,
            kept: kept.bytes,
        },
        read: Moved {
            calls: calls.fetched,
            kept: kept.fetched,
        },
        emptied: calls.truncates,
    }
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Device,
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

/// The store's `opens`th open, as a launch takes it: the engine and outbox opened, the schema
/// prepared, and what the kernel's reconcile lands for a partition with no call.
pub(super) fn opened(db: &str, opens: u32) -> Out<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12 + f64::from(opens)).unwrap_or(value::Time::ZERO);
    let mut entropy = [0; 32];
    entropy[..4].copy_from_slice(&opens.to_le_bytes());
    let store =
        EmbeddedStore::open(db, "", "identity", entropy, bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    store.lifecycle().outbox().restore_all().map_err(held)?;
    Ok(store)
}

/// One device mutation writing `row`, answering the bytes of the row it wrote.
pub(super) fn write(store: &EmbeddedStore, row: u32, insert: bool, field: Vec<u8>) -> Out<u64> {
    let mut fields = Object::new();
    fields.insert("body", Value::Bytes(field));
    let value = Value::Object(fields).encode();
    let (table, id) = (
        TABLE.to_owned(),
        crate::fixture::minted(TABLE, row as usize),
    );
    let write = if insert {
        RunWrite::Insert {
            table,
            id,
            root: true,
        }
    } else {
        RunWrite::Replace {
            table,
            id,
            root: true,
        }
    };
    let run = store.writes().run();
    run.start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })
    .map_err(held)?;
    run.write(&write, None, &value, &mut |_| Ok(()))
        .map_err(held)?;
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })
    .map_err(held)?;
    Ok(value.len() as u64)
}

/// The steps a commit handed out, taken behind it as `Device::maintain` takes them. No idle step
/// runs: the script's commits stand back to back.
fn maintain(store: &EmbeddedStore) -> Out<()> {
    let maintenance = store.lifecycle().maintenance();
    loop {
        let due = maintenance.due();
        if due == 0 {
            return Ok(());
        }
        maintenance.step(due).map_err(held)?;
    }
}

/// The fence the store asks of its host, synced at once (docs/spec/storage/durability.md, Asked).
fn fence(store: &EmbeddedStore) -> Out<()> {
    if let Some(fence) = store.fence_hand() {
        fence.sync();
        store.fence_take().map_err(held)?;
    }
    Ok(())
}

/// What an open that its process follows with no write writes.
fn idle(db: &str, opens: u32) -> Out<u64> {
    let before = tallies();
    drop(opened(db, opens)?);
    Ok(since(before).written.both())
}

/// Every row in a drawn order, then every row three times again, drawn.
fn script(random: &mut Random, rows: u32) -> Vec<u32> {
    let mut first: Vec<u32> = (0..rows).collect();
    let mut again: Vec<u32> = (1..WRITES).flat_map(|_| 0..rows).collect();
    for drawn in [&mut first, &mut again] {
        for at in (1..drawn.len()).rev() {
            drawn.swap(at, random.word() as usize % (at + 1));
        }
    }
    first.append(&mut again);
    first
}

fn run_case(seed: u32, rows: u32, lives: Option<usize>) -> Out<Ran> {
    let dir: PathBuf = std::env::temp_dir().join("device-harness");
    let name = format!(
        "twin-kept-{}-{seed}-{rows}-{}",
        std::process::id(),
        lives.unwrap_or(0)
    );
    let db = crate::fixture::fresh(&dir, &name);
    let paths = storage::outbox::names(&db);
    let files = || {
        paths
            .iter()
            .map(|path| std::fs::metadata(path).map_or(0, |file| file.len()))
            .sum::<u64>()
    };
    let mut random = Random::new(seed);
    let script = script(&mut random, rows);
    let session = lives.unwrap_or(script.len());
    let mut opens = 0;
    let mut store = opened(&db, opens)?;
    let mut ran = Ran::default();
    let start = tallies();
    let mut frame = 0;
    for (commit, &row) in (1..).zip(&script) {
        let nth = (commit - 1) % session + 1;
        if nth == 1 && commit > 1 {
            let before = tallies();
            drop(store);
            if since(before).written.both() > 0 {
                return Err("a drop with no close wrote to the outbox".to_owned());
            }
            opens += 1;
            let uncovered = before[0].bytes - COVERED.load(Ordering::Relaxed);
            store = opened(&db, opens)?;
            let open = Most {
                step: since(before),
                commit: commit - 1,
                lived: session,
                inside: 0,
            };
            let compacted = usize::from(open.step.emptied > 0);
            ran.opens[compacted].count(open.step, (uncovered, frame));
            ran.open_written.keep(open, |step| step.written.both());
            ran.open_read.keep(open, |step| step.read.both());
            ran.held = ran.held.max(files());
        }
        let mut field = vec![0; FIELD];
        for chunk in field.chunks_mut(4) {
            chunk.copy_from_slice(&random.word().to_be_bytes()[..chunk.len()]);
        }
        let before = tallies();
        ran.committed += write(&store, row, commit <= rows as usize, field)?;
        let inside = since(before).written.both();
        frame = since(before).written.calls;
        maintain(&store)?;
        ran.held = ran.held.max(files());
        fence(&store)?;
        ran.commit.keep(
            Most {
                step: since(before),
                commit,
                lived: nth,
                inside,
            },
            |step| step.written.both(),
        );
    }
    ran.written = since(start).written.both();
    drop(store);
    if lives.is_some() {
        ran.idle = [idle(&db, opens + 1)?, idle(&db, opens + 2)?];
    }
    std::fs::remove_dir_all(dir.join(&name)).map_err(|error| error.to_string())?;
    Ok(ran)
}

#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
fn over(count: u64, under: u64) -> f64 {
    count as f64 / under as f64
}

fn named(rows: u32, lives: Option<usize>) -> String {
    lives.map_or_else(
        || format!("n {rows}, a process that lives"),
        |commits| format!("n {rows}, sessions of {commits}"),
    )
}

fn seeded(seed: u32, rows: u32, lives: Option<usize>) -> Out<Ran> {
    let ran = run_case(seed, rows, lives)?;
    let Ran {
        commit,
        open_written,
        open_read,
        ..
    } = ran;
    println!(
        "kept: {}, seed {seed}: most {} bytes written in one commit (calls {}, kept {}; {} inside finish; calls files emptied {}; commit {}, {} of its process)",
        named(rows, lives),
        ran.commit_written(),
        commit.step.written.calls,
        commit.step.written.kept,
        commit.inside,
        commit.step.emptied,
        commit.commit,
        commit.lived,
    );
    if lives.is_some() {
        for (what, most, moved) in [
            ("written", open_written, open_written.step.written),
            ("read", open_read, open_read.step.read),
        ] {
            println!(
                "kept: {}, seed {seed}: most {} bytes {what} in one open (calls {}, kept {}; calls files emptied {}; after commit {})",
                named(rows, lives),
                moved.both(),
                moved.calls,
                moved.kept,
                most.step.emptied,
                most.commit,
            );
        }
    }
    if lives.is_some() {
        for (what, opens) in ["no", "a"].iter().zip(ran.opens) {
            println!(
                "kept: {}, seed {seed}: {} opens ran {what} compaction: most written {} ({} taken by the files of calls since their last sync), most read {}, most written past those bytes and a frame {}",
                named(rows, lives),
                opens.count,
                opens.written,
                opens.uncovered,
                opens.read,
                opens.past,
            );
        }
        let [first, second] = ran.idle;
        println!(
            "kept: {}, seed {seed}: two opens with no write between them after the script: the first wrote {first}, the second {second}",
            named(rows, lives),
        );
    }
    println!(
        "kept: {}, seed {seed}: files hold at most {}, {:.2} written for each of {} item bytes committed",
        named(rows, lives),
        ran.held,
        over(ran.written, ran.committed),
        ran.committed,
    );
    Ok(ran)
}

/// Prints the median and the worst seed of each count.
fn summed(rows: u32, lives: Option<usize>, ran: &[Ran]) {
    for (what, of) in [
        (
            "most written in one commit",
            Ran::commit_written as fn(&Ran) -> u64,
        ),
        ("most written in one open", Ran::open_written),
        ("most read in one open", Ran::open_read),
        ("most held by the files", Ran::held),
    ] {
        let mut counts: Vec<u64> = ran.iter().map(of).collect();
        counts.sort_unstable();
        println!(
            "kept: {}: {what}: median {}, worst {}",
            named(rows, lives),
            counts.get(counts.len() / 2).copied().unwrap_or_default(),
            counts.last().copied().unwrap_or_default(),
        );
    }
}

/// Whether on every seed `of` the case is at most twice `under` its baseline of the same seed.
fn judged(
    line: &str,
    (case, of): (&[Ran], fn(&Ran) -> u64),
    (base, under): (&[Ran], fn(&Ran) -> u64),
) -> bool {
    let worst = case
        .iter()
        .zip(base)
        .map(|(case, base)| over(of(case), under(base)))
        .fold(0.0, f64::max);
    let green = worst <= 2.0;
    println!(
        "kept: {} {line}: {worst:.2} times on the worst seed",
        if green { "green" } else { "RED" }
    );
    green
}

/// Every line that the case `(rows, lives)` completes, against the cases already run.
fn lines(rows: u32, lives: Option<usize>, done: &[(Case, Vec<Ran>)]) -> bool {
    let found = |rows, lives| {
        done.iter()
            .find(|(case, _)| *case == (rows, lives))
            .map(|(_, ran)| ran.as_slice())
    };
    let Some(case) = found(rows, lives) else {
        return true;
    };
    let name = named(rows, lives);
    let past = case.iter().map(|ran| ran.opens[0].past).max();
    let mut green = past.unwrap_or_default() == 0;
    if lives.is_some() {
        println!(
            "kept: {} R2 {name}, an open with no compaction writes at most the bytes its file took after the last sync a frame recorded, and one frame: {} bytes past it on the worst seed",
            if green { "green" } else { "RED" },
            past.unwrap_or_default(),
        );
        let second = case.iter().map(|ran| ran.idle[1]).max().unwrap_or_default();
        let unwritten = second <= 2 * EMPTY;
        println!(
            "kept: {} R2 {name}, the second of two opens with no write between them writes two frames of no records: {second} bytes on the worst seed",
            if unwritten { "green" } else { "RED" },
        );
        green &= unwritten;
    }
    let Some(living) = found(rows, None) else {
        return green;
    };
    let small = found(SMALL, lives).filter(|_| rows == LARGE);
    if lives.is_none() {
        if let Some(small) = small {
            green &= judged(
                &format!("R1 {name}, one commit's write over n {SMALL}"),
                (case, Ran::commit_written),
                (small, Ran::commit_written),
            );
        }
        return green;
    }
    green &= judged(
        &format!("R2 {name}, one commit's write over the run that lives"),
        (case, Ran::commit_written),
        (living, Ran::commit_written),
    );
    green &= judged(
        &format!("R3 {name}, the files held over the run that lives"),
        (case, Ran::held),
        (living, Ran::held),
    );
    if let Some(small) = small {
        green &= judged(
            &format!("R4 {name}, one open's read over n {SMALL}"),
            (case, Ran::open_read),
            (small, Ran::open_read),
        );
    }
    green
}

/// The bytes of each key of the `pass` row.
const WIDE: usize = 200;

static PASSED_IO: Counts = Counts::new();

fn keyed(prefix: u8, at: u32) -> Vec<u8> {
    let mut key = vec![0; WIDE];
    key[0] = prefix;
    key[1..5].copy_from_slice(&at.to_be_bytes());
    key
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
fn stated(error: lsm::Error) -> String {
    error.to_string()
}

/// `keys` keys under `[1]` and as many under `[2]`, each written twice in a drawn order, folded and
/// merged to rest, and closed.
fn filled(io: Arc<dyn lsm::Io>, keys: u32, random: &mut Random) -> Out<()> {
    let engine = Rc::new(lsm::Engine::open(io, "pass").map_err(stated)?);
    let mut writes: Vec<(u8, u32)> = [1, 2]
        .into_iter()
        .flat_map(|prefix| (0..keys).chain(0..keys).map(move |at| (prefix, at)))
        .collect();
    for at in (1..writes.len()).rev() {
        writes.swap(at, random.word() as usize % (at + 1));
    }
    let mut versions = [vec![0_u8; keys as usize], vec![0_u8; keys as usize]];
    for chunk in writes.chunks(500) {
        let mut txn = engine.transaction();
        for &(prefix, at) in chunk {
            let version = &mut versions[usize::from(prefix - 1)][at as usize];
            *version += 1;
            txn.write(
                keyed(prefix, at),
                [&at.to_be_bytes()[..], &[*version]].concat(),
            );
        }
        txn.commit(false).map_err(stated)?;
    }
    let maintenance = engine.maintenance();
    while let Next::Step { budget } = maintenance.wake(Wake::Idle).map_err(stated)? {
        maintenance.step(budget).map_err(stated)?;
    }
    engine.close().map_err(stated)
}

/// A store of the `pass` row with one byte of one data block of its largest segment flipped.
struct Flipped {
    io: Arc<dyn lsm::Io>,
    /// The keys of the flipped block: from its first key to the next block's.
    lost: [Vec<u8>; 2],
    segments: usize,
    files: u64,
}

fn flipped(keys: u32) -> Out<Flipped> {
    let io: Arc<dyn lsm::Io> = Arc::new(Counted::new(Arc::new(lsm::MemoryIo::new()), &PASSED_IO));
    let mut random = Random::new(1);
    filled(Arc::clone(&io), keys, &mut random)?;
    let engine = lsm::Engine::open(Arc::clone(&io), "pass").map_err(stated)?;
    let blocks = engine.blocks().map_err(stated)?;
    let mut of: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (at, block) in blocks.iter().enumerate() {
        of.entry(&block.0).or_default().push(at);
    }
    let segments = of.len();
    let largest = of
        .values()
        .max_by_key(|held| held.len())
        .ok_or("no segment holds a block")?;
    let inside: Vec<usize> = largest
        .windows(2)
        .filter(|pair| blocks[pair[0]].3[0] == 1 && blocks[pair[1]].3[0] == 1)
        .map(|pair| pair[0])
        .collect();
    let chosen = inside[random.word() as usize % inside.len()];
    let (ref name, at, size, ref first) = blocks[chosen];
    let lost = [first.clone(), blocks[chosen + 1].3.clone()];
    let names = io.names().map_err(stated)?;
    let mut files = 0;
    for name in names.iter().filter(|name| name.contains(".segment.")) {
        files += io.open(name).map_err(stated)?.size().map_err(stated)?;
    }
    drop(engine);
    let file = io.open(name).map_err(stated)?;
    let target = at + 8 + u64::from(random.word() % (size - 24));
    let mut byte = [0];
    file.read(target, &mut byte).map_err(stated)?;
    file.write(target, &[byte[0] ^ 1]).map_err(stated)?;
    Ok(Flipped {
        io,
        lost,
        segments,
        files,
    })
}

fn fetched() -> u64 {
    PASSED_IO.read()[Class::Segment as usize].fetched
}

/// What an ordinary `visit` of `[2]` reads and admits.
fn ordinary(flipped: &Flipped, keys: u32) -> Out<()> {
    let engine = Rc::new(lsm::Engine::open(Arc::clone(&flipped.io), "pass").map_err(stated)?);
    let (read, misses) = (fetched(), engine.counters().misses);
    let mut visited = 0;
    engine
        .snapshot()
        .map_err(stated)?
        .visit(
            Bound::Included(&[2]),
            Bound::Excluded(&[3]),
            Order::Asc,
            usize::MAX,
            &mut |_, _| {
                visited += 1;
                ControlFlow::Continue(())
            },
        )
        .map_err(stated)?;
    let cached = engine.resident().map_err(stated)?[1];
    println!(
        "pass: {} n {keys}, an ordinary visit of [2] beside the flipped block: {visited} keys, {} bytes read, {} blocks and units missed, {cached} bytes cached",
        if visited == keys { "green" } else { "RED" },
        fetched() - read,
        engine.counters().misses - misses,
    );
    Ok(())
}

/// What `visit` over one prefix passed, showed and read: whether it showed every key of the prefix
/// but those of `lost`, each with its last value, and how many ranges it passed.
fn scanned(kept: &lsm::Kept, prefix: u8, keys: u32, lost: &[Vec<u8>; 2]) -> Out<bool> {
    let mut seen = vec![false; keys as usize];
    let mut wrong = 0_u32;
    let (read, cached) = (fetched(), kept.cached());
    let (heap, passed) = bench_trace::HEAP.measure(|| {
        kept.visit(
            Bound::Included(&[prefix]),
            Bound::Excluded(&[prefix + 1]),
            &mut |key, value| {
                let at = u32::from_be_bytes([key[1], key[2], key[3], key[4]]);
                let inside = *key >= *lost[0] && *key < *lost[1];
                let newest = value == [&at.to_be_bytes()[..], &[2]].concat();
                wrong +=
                    u32::from(inside || !newest || std::mem::replace(&mut seen[at as usize], true));
                ControlFlow::Continue(())
            },
        )
    });
    let passed = passed.map_err(stated)?;
    let missing = (0..keys)
        .filter(|&at| {
            let key = keyed(prefix, at);
            !seen[at as usize] && (key < lost[0] || key >= lost[1])
        })
        .count();
    let shown = seen.iter().filter(|&&seen| seen).count();
    let ranges = u64::from(prefix == lost[0][0]);
    let green = wrong == 0 && missing == 0 && passed.ranges == ranges && kept.cached() == cached;
    println!(
        "pass: {} n {keys}, the kept visit of [{prefix}] showed {shown} keys, {wrong} wrong, {missing} missing outside the flipped block, {} ranges passed; {} bytes read; the cache holds {} bytes more; heap peak {} above rest",
        if green { "green" } else { "RED" },
        passed.ranges,
        fetched() - read,
        kept.cached() - cached,
        heap.peak,
    );
    Ok(green)
}

fn passed(keys: u32) -> Out<bool> {
    let flipped = flipped(keys)?;
    let kept = lsm::Kept::spooled(Arc::clone(&flipped.io), "pass").map_err(stated)?;
    println!(
        "pass: n {keys}, {} segments hold {} bytes; the store replayed whole: {}",
        flipped.segments,
        flipped.files,
        kept.replayed() == lsm::Replayed::Whole,
    );
    let mut green = scanned(&kept, 1, keys, &flipped.lost)?;
    green &= scanned(&kept, 2, keys, &flipped.lost)?;
    drop(kept);
    ordinary(&flipped, keys)?;
    Ok(green)
}

/// Answers whether every line held. `args` names one case, or none for every case.
pub(super) fn run(args: &[String]) -> bool {
    if args.first().map(String::as_str) == Some("cleared") {
        return cleared().unwrap_or_else(|error| {
            println!("cleared: RED failed: {error}");
            false
        });
    }
    if args.first().map(String::as_str) == Some("pass") {
        return [SMALL, LARGE]
            .map(|keys| {
                passed(keys).unwrap_or_else(|error| {
                    println!("pass: RED n {keys}: {error}");
                    false
                })
            })
            .into_iter()
            .all(|green| green);
    }
    lsm::counted::PHASES.get_or_init(|| (entered, exited));
    let named_case: Vec<u32> = args.iter().filter_map(|arg| arg.parse().ok()).collect();
    let (cases, seeds) = match named_case[..] {
        [rows, lives, seed] => (vec![(rows, Some(lives as usize))], vec![seed]),
        _ => (CASES.to_vec(), SEEDS.to_vec()),
    };
    let mut done = Vec::new();
    let mut green = true;
    for (rows, lives) in cases {
        let ran = seeds
            .iter()
            .map(|&seed| seeded(seed, rows, lives))
            .collect::<Out<Vec<_>>>();
        let ran = match ran {
            Ok(ran) => ran,
            Err(error) => {
                println!("kept: RED {}: {error}", named(rows, lives));
                return false;
            }
        };
        summed(rows, lives, &ran);
        done.push(((rows, lives), ran));
        green &= lines(rows, lives, &done);
    }
    green
}

fn both_tables() -> StoreSchema {
    let table = |name: &str, placement| {
        Arc::new(TableDef {
            name: name.to_owned(),
            placement,
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })
    };
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            table(TABLE, TablePlacement::Device),
            table("rows", TablePlacement::Replicated),
            bench_trace::fixture::device::revisions(),
        ],
    }
}

/// When the job of the `cleared` row is due.
const DUE: i64 = 2_000_000_000_000;

/// The device's author in every room of the `cleared` row.
const ME: Author = Author {
    account: 1,
    device: 1,
};

/// One replicated insert queued as `mutation`, scheduling a local job where `job`.
fn pushed(store: &EmbeddedStore, mutation: &str, job: bool) -> Out<()> {
    let run = store.writes().run();
    run.start(storage::RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(storage::RunPush {
            mutation_id: mutation.to_owned(),
            function: "rows:write".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })
    .map_err(held)?;
    let write = RunWrite::Insert {
        table: "rows".to_owned(),
        id: crate::fixture::minted("rows", usize::from(job)),
        root: true,
    };
    let value = Value::Object(Object::new()).encode();
    run.write(&write, None, &value, &mut |_| Ok(()))
        .map_err(held)?;
    let mut effects = RunEffects::default();
    if job {
        effects.schedules.push(storage::ScheduledJob {
            job_id: "job-1".to_owned(),
            kind: storage::ScheduledFunctionKind::Mutation,
            name: "local/rows:later".to_owned(),
            args: Value::Object(Object::new()),
            due_time: DUE,
            state: storage::ScheduledState::Pending,
            created_time: 1_700_000_000_000,
            updated_time: 1_700_000_000_000,
            error: None,
            call: None,
        });
    }
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects,
        changes: false,
    })
    .map_err(held)?;
    Ok(())
}

/// The reconcile the kernel runs after a clear (docs/spec/storage/outbox.md, Reconcile).
fn reconciled(store: &EmbeddedStore) -> Out<()> {
    let outbox = store.lifecycle().outbox();
    let requeued = outbox.carry(&[], &[]).map_err(held)?;
    for call in requeued.replays {
        outbox
            .replay(storage::Replayed {
                id: call.id,
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                quotes: storage::Quotes::Coded,
            })
            .map_err(held)?;
    }
    outbox.restore_all().map_err(held)?;
    Ok(())
}

fn seated(store: &EmbeddedStore) -> u64 {
    store
        .rooms()
        .seat(Room::new(ME, Scope::Audience("row".to_owned())))
}

/// The frame `ME` composes next in the room seated as `handle`, writing `amount` to one cell, its
/// record kept (docs/spec/sync/peers.yaml, Headed, Forked).
fn composed(
    store: &EmbeddedStore,
    (handle, name): (u64, &str),
    amount: u8,
) -> Out<(Header, [u8; 64])> {
    let named = [Named {
        table: "rows".to_owned(),
        row: crate::fixture::minted("rows", 0),
        field: "count".to_owned(),
        own: false,
        effect: Effect::Sum(i64::from(amount)),
        motion: Motion::Stay,
        value: None,
    }];
    store
        .rooms()
        .event(|event| {
            event.order((handle, name), |order| {
                let facts = &order.facts;
                let (writes, motions) = facts.keyed(&named)?;
                let frame = order.room.compose(
                    (writes, motions, vec![None]),
                    ([amount; 32], true),
                    ([0; 17], [0; 32], 0),
                    Vec::new(),
                    (
                        &mut |header| {
                            let mut bytes = value::Writer::new();
                            header.encode(&mut bytes);
                            (storage::room::digest(name, &bytes.finish()), [0; 64])
                        },
                        &mut &*facts,
                    ),
                );
                let kept = order.kept(
                    FrameId::new(frame.header.author, frame.header.turn),
                    Vec::new(),
                );
                order.facts.keep(
                    &Keep {
                        frames: vec![kept],
                        facts: Vec::new(),
                    },
                    ME,
                );
                Some((frame.header, frame.signature))
            })
        })
        .map_err(held)?
        .ok_or_else(|| "the frame's writes have no key".to_owned())
}

/// Seats `name` again from what the store keeps of it, as its next event does
/// (docs/spec/storage/durability.md, Savepoint), and writes there: whether the frame follows the
/// chain of `before`, and whether a member holding `before` convicts its author.
fn written_again(store: &EmbeddedStore, name: &str, before: &[(Header, [u8; 64])]) -> Out<bool> {
    let handle = seated(store);
    store
        .rooms()
        .event(|event| {
            let stored = event.stored(name)?;
            event.order((handle, name), |order| {
                order.restore(&stored, &mut |_| Ok(())).map(drop)
            })?
        })
        .map_err(held)?;
    let (header, signature) = composed(store, (handle, name), 9)?;
    let mut member = Room::new(
        Author {
            account: 2,
            device: 1,
        },
        Scope::Audience("row".to_owned()),
    );
    for (header, signature) in before {
        member.take_header(header, *signature, false);
    }
    let convicted = member.take_header(&header, signature, false) == Taken::Convicted;
    let follows = before
        .last()
        .is_some_and(|(last, _)| header.turn == last.turn + 1 && header.chain == last.chained());
    let green = follows && !convicted;
    println!(
        "cleared: {} {name} seated again writes turn {} after turns to {}: the chain {}, a member holding the earlier frames {}",
        if green { "green" } else { "RED" },
        header.turn,
        before.last().map_or(0, |(last, _)| last.turn),
        if follows {
            "follows"
        } else {
            "does not follow"
        },
        if convicted {
            "convicts the device as forked"
        } else {
            "takes it"
        },
    );
    Ok(green)
}

/// What the store holds of what a clear keeps: the local row, the `rejected` revisions, whether the
/// job has finished, the job a lease at its due time would run, each room's own frame records, and
/// the queued pushes' room frames.
#[derive(PartialEq, Eq)]
struct Standing {
    local: bool,
    rejected: usize,
    finished: Option<bool>,
    records: [usize; 3],
    pushes: usize,
}

const ROOMS: [&str; 3] = ["r-open", "r-left", "r-push"];

fn standing(store: &EmbeddedStore) -> Out<Standing> {
    let run = store.writes().run();
    run.start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })
    .map_err(held)?;
    let local = run
        .read(TABLE, &crate::fixture::minted(TABLE, 0))
        .map_err(held)?
        .is_some();
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })
    .map_err(held)?;
    let finished = store
        .schedules()
        .read("job-1")
        .map_err(held)?
        .map(|job| job.state.finished());
    let (records, pushes) = store
        .rooms()
        .event(|event| {
            let mut records = [0; 3];
            for (records, name) in records.iter_mut().zip(ROOMS) {
                *records = event.stored(name)?.frames.len();
            }
            Ok((records, event.pushes("r-push")?.len()))
        })
        .map_err(held)?;
    Ok(Standing {
        local,
        rejected: store
            .lifecycle()
            .outbox()
            .refused_all()
            .map_err(held)?
            .len(),
        finished,
        records,
        pushes,
    })
}

fn said(green: bool, what: &str) -> bool {
    println!("cleared: {} {what}", if green { "green" } else { "RED" });
    green
}

/// `twin kept cleared`: what one account's `clear()` and the reconcile after it keep
/// (docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/storage/outbox.md, Kept).
fn cleared() -> Out<bool> {
    let dir = std::env::temp_dir().join("device-harness");
    let db = crate::fixture::fresh(&dir, &format!("twin-cleared-{}", std::process::id()));
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open(&db, "", "x", [7; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&both_tables()).map_err(held)?;
    store.identity().write("x", None, None).map_err(held)?;
    reconciled(&store)?;
    write(&store, 0, true, vec![0; FIELD])?;
    pushed(&store, "m-queued", false)?;
    pushed(&store, "m-job", true)?;
    store
        .schedules()
        .cancel("job-1", 1_700_000_000_000, true)
        .map_err(held)?;
    // r-open stays seated, r-left and r-push are left; r-push's frame rides a queued push.
    let mut chains = Vec::new();
    for (name, turns) in ROOMS.into_iter().zip([2, 2, 1]) {
        let handle = seated(&store);
        let chain = (1..=turns)
            .map(|amount| composed(&store, (handle, name), amount))
            .collect::<Out<Vec<_>>>()?;
        if name != "r-open" {
            store.rooms().close(handle);
        }
        chains.push((name, chain));
    }
    let frames = chains
        .iter()
        .filter(|(name, _)| *name == "r-push")
        .flat_map(|(name, chain)| {
            chain.iter().map(|(header, signature)| {
                let mut bytes = value::Writer::new();
                header.encode(&mut bytes);
                Pushed {
                    room: (*name).to_owned(),
                    header: bytes.finish(),
                    signature: *signature,
                    claims: Vec::new(),
                }
            })
        })
        .collect();
    store
        .rooms()
        .event(|event| event.framed("m-queued", frames))
        .map_err(held)?;
    let mut args = Object::new();
    args.insert("n", Value::Float64(1.0));
    store
        .lifecycle()
        .outbox()
        .refused(
            &storage::Maker::Held("x".to_owned()),
            ("m-refused", "rows:add", &Value::Object(args)),
            ("EMBEDDED_REFUSED", &Value::Object(Object::new())),
        )
        .map_err(held)?;
    let before = standing(&store)?;
    store
        .identity()
        .clear(&[("r-open".to_owned(), ME)])
        .map_err(held)?;
    reconciled(&store)?;
    let after = standing(&store)?;
    let mut green = said(
        before.local && after.local,
        &format!("the local row stands: {}", after.local),
    );
    green &= said(
        after.rejected == 1,
        &format!(
            "rejected revisions of x: {}, before the clear {}",
            after.rejected, before.rejected
        ),
    );
    green &= said(
        after.finished == Some(true),
        &format!(
            "the job cancelled while its call is queued has finished: {:?}",
            after.finished
        ),
    );
    let (leased, _) = store.schedules().lease(DUE + 1, true).map_err(held)?;
    green &= said(
        leased.is_none(),
        &format!(
            "a lease at its due time runs {}",
            leased.map_or_else(|| "nothing".to_owned(), |job| job.job_id)
        ),
    );
    for (at, name) in ROOMS.into_iter().enumerate() {
        green &= said(
            after.records[at] == before.records[at],
            &format!(
                "own frame records of {name}: {}, before the clear {}",
                after.records[at], before.records[at]
            ),
        );
    }
    green &= said(
        after.pushes == 1,
        &format!("queued pushes with room frames of r-push: {}", after.pushes),
    );
    for (name, chain) in &chains {
        green &= written_again(&store, name, chain)?;
    }
    store.identity().write("y", None, None).map_err(held)?;
    reconciled(&store)?;
    let seen = store
        .lifecycle()
        .outbox()
        .refused_all()
        .map_err(held)?
        .len();
    green &= said(seen == 0, &format!("rejected revisions y reads: {seen}"));
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&db).ok();
    Ok(green)
}
