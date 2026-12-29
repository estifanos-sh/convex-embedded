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
    let rows = args.get(1).and_then(|rows| rows.parse().ok());
    match args.first().map(String::as_str) {
        Some("cleared") => {
            return [
                answered("cleared", cleared()),
                answered("cleared", cleared_files()),
            ]
            .into_iter()
            .all(|green| green);
        }
        Some("file") => return answered("file", file_case()),
        Some("cuts") => return answered("cuts", cuts_case()),
        Some("lost") => return answered("lost", lost_case()),
        Some("piece") => return answered("piece", piece_case()),
        Some("device") => return answered("device", device_case()),
        Some("bytes") => return answered("bytes", bytes_case(rows.unwrap_or(SMALL))),
        Some("renamed") => return answered("renamed", renamed_case()),
        Some("keyrings") => return answered("keyrings", keyrings_case()),
        _ => {}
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
fn pushed(store: &EmbeddedStore, mutation: &str, row: usize, job: bool, args: Object) -> Out<()> {
    let run = store.writes().run();
    run.start(storage::RunStart {
        device: false,
        args: Some(Value::Object(args)),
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
        id: crate::fixture::minted("rows", row),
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

/// The reconcile the kernel runs after a clear (docs/spec/storage/outbox.md, Reconcile), answering
/// the kept items its restore wrote and those it could not read.
fn reconciled(store: &EmbeddedStore) -> Out<(usize, usize)> {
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
    let restored = outbox.restore_all().map_err(held)?;
    Ok((restored.written, restored.damaged))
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
                    (
                        &mut |header: &Header| {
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
            event.order((handle, name), |order| order.restore(&stored).map(drop))?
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
struct Shown {
    local: bool,
    rejected: usize,
    finished: Option<bool>,
    records: [usize; 3],
    pushes: usize,
}

const ROOMS: [&str; 3] = ["r-open", "r-left", "r-push"];

fn standing(store: &EmbeddedStore) -> Out<Shown> {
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
    Ok(Shown {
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

/// A path and its identity, opened as each case of the emptying rows opens it.
struct Device {
    db: String,
    identity: &'static str,
}

impl Device {
    fn new(case: &str) -> Self {
        let dir = std::env::temp_dir().join("device-harness");
        let db = crate::fixture::fresh(&dir, &format!("twin-{case}-{}", std::process::id()));
        Self { db, identity: "x" }
    }

    fn launch(&self, emptied: bool) -> Result<EmbeddedStore, storage::StorageError> {
        // A process draws its store's id from its own seed.
        static LAUNCHED: AtomicU64 = AtomicU64::new(0);
        let mut seed = [7; 32];
        seed[..8].copy_from_slice(&LAUNCHED.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
        let open = if emptied {
            EmbeddedStore::open_emptied
        } else {
            EmbeddedStore::open
        };
        open(&self.db, "", self.identity, seed, bench_trace::KEY, now)
    }

    /// The store opened, its schema prepared and `identity` stood and reconciled.
    fn stood(&self, emptied: bool, identity: &str) -> Out<EmbeddedStore> {
        let store = self.launch(emptied).map_err(held)?;
        store.migration().prepare(&both_tables()).map_err(held)?;
        stand(&store, identity)?;
        Ok(store)
    }

    fn remove(&self) {
        std::fs::remove_dir_all(std::path::Path::new(&self.db)).ok();
    }
}

fn stand(store: &EmbeddedStore, identity: &str) -> Out<(usize, usize)> {
    store.identity().write(identity, None, None).map_err(held)?;
    reconciled(store)
}

/// The bytes a device run reads of the local row `id` under the stood identity.
fn device_row(store: &EmbeddedStore, id: &str) -> Out<Option<Vec<u8>>> {
    let run = store.writes().run();
    run.start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })
    .map_err(held)?;
    let held_row = run.read(TABLE, id).map_err(held)?;
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })
    .map_err(held)?;
    Ok(held_row.map(|held| held.row))
}

/// What a device run reads of the row `id` of `table` under the stood identity.
fn read(store: &EmbeddedStore, table: &str, id: &str) -> Out<bool> {
    let run = store.writes().run();
    run.start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })
    .map_err(held)?;
    let held_row = run.read(table, id).map_err(held)?.is_some();
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })
    .map_err(held)?;
    Ok(held_row)
}

fn local(store: &EmbeddedStore, row: u32) -> Out<bool> {
    read(store, TABLE, &crate::fixture::minted(TABLE, row as usize))
}

fn refusal(store: &EmbeddedStore, identity: &str) -> Out<()> {
    store
        .lifecycle()
        .outbox()
        .refused(
            &storage::Maker::Held(identity.to_owned()),
            (
                &format!("m-refused-{identity}"),
                "rows:add",
                &Value::Object(Object::new()),
            ),
            ("EMBEDDED_REFUSED", &Value::Object(Object::new())),
        )
        .map_err(held)?;
    Ok(())
}

/// The bytes of each chunk of a file of `size` bytes.
const PIECE: usize = 1024 * 1024;

fn drawn(size: usize, at: usize) -> Vec<u8> {
    let mut random = Random::new(u32::try_from(at).unwrap_or_default() + 7);
    let mut piece = vec![0; size];
    for chunk in piece.chunks_mut(4) {
        chunk.copy_from_slice(&random.word().to_be_bytes()[..chunk.len()]);
    }
    piece
}

/// Stores a file of `size` bytes: local, waiting for its upload, or unnamed.
fn filed(store: &EmbeddedStore, id: &str, size: usize, held_as: &str) -> Out<()> {
    let stage = store.lifecycle().stage().map_err(held)?;
    for at in 0..size.div_ceil(PIECE) {
        let piece = drawn(PIECE.min(size - at * PIECE), at);
        store
            .lifecycle()
            .append(stage.stage, &piece)
            .map_err(held)?;
    }
    let input = storage::FileStoreInput {
        storage_id: id.to_owned(),
        content_type: Some("text/plain".to_owned()),
        sha256: None,
        created_time: 1,
        updated_time: 1,
    };
    let files = store.files();
    match held_as {
        "local" => files.write_local(stage.stage, input),
        "waiting" => files.write(stage.stage, input),
        _ => files.keep(stage.stage, input),
    }
    .map_err(held)?;
    Ok(())
}

/// Whether the file `id` reads back as the `size` bytes stored.
fn whole(store: &EmbeddedStore, id: &str, size: usize) -> Out<bool> {
    let Some(file) = store.files().read(id).map_err(held)? else {
        return Ok(false);
    };
    bytes(store, &file.sha256, size)
}

/// Whether the content `sha256` reads back as `size` bytes drawn.
fn bytes(store: &EmbeddedStore, sha256: &str, size: usize) -> Out<bool> {
    let Some(body) = store.files().body(sha256).map_err(held)? else {
        return Ok(false);
    };
    let mut out = Vec::new();
    let mut at = 0;
    for index in 0.. {
        out.clear();
        if !store
            .files()
            .read_chunk(body.content, index, &mut out, &mut |_, _| {})
            .map_err(held)?
        {
            break;
        }
        if out != drawn(out.len(), index as usize) {
            return Ok(false);
        }
        at += out.len();
    }
    Ok(at == size)
}

fn line(row: &str, green: bool, what: &str) -> bool {
    println!("{row}: {} {what}", if green { "green" } else { "RED" });
    green
}

fn moved(before: &[Tally; 6]) -> String {
    let after = storage::FILES.read();
    Class::ALL
        .iter()
        .zip(["log", "manifest", "segment", "arena", "outbox", "keep"])
        .map(|(&class, label)| {
            let tally = after[class as usize].since(before[class as usize]);
            format!("{label} written {} read {}", tally.bytes, tally.fetched)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `twin kept file`: the files an emptying and a `clear()` leave (docs/spec/storage/outbox.md,
/// Kept, Keep), and what each holds while it moves them.
fn file_case() -> Out<bool> {
    let mut green = true;
    for size in [PIECE, 5 * PIECE / 2, 64 * PIECE] {
        let device = Device::new("file");
        let store = device.stood(false, "x")?;
        let ids: [String; 3] = std::array::from_fn(|at| crate::fixture::minted("_storage", at));
        let sizes = [size, 1000, 2000];
        for ((id, size), held_as) in ids.iter().zip(sizes).zip(["local", "waiting", "unnamed"]) {
            filed(&store, id, size, held_as)?;
        }
        store.close().map_err(held)?;
        drop(store);
        let before = storage::FILES.read();
        let (opened, store) = bench_trace::HEAP.measure(|| device.launch(true));
        let store = store.map_err(held)?;
        println!(
            "file: {size} bytes, the open that empties: {}",
            moved(&before)
        );
        store.migration().prepare(&both_tables()).map_err(held)?;
        let before = storage::FILES.read();
        let (restored, counted) = bench_trace::HEAP.measure(|| stand(&store, "x"));
        let (written, damaged) = counted?;
        println!("file: {size} bytes, the restore: {}", moved(&before));
        println!(
            "file: {size} bytes, heap peak above rest: the open that empties {}, the restore {}",
            opened.peak, restored.peak
        );
        let held_whole = ids
            .iter()
            .zip(sizes)
            .map(|(id, size)| whole(&store, id, size))
            .collect::<Out<Vec<_>>>()?;
        green &= line(
            "file",
            held_whole.iter().all(|&held| held),
            &format!(
                "after an emptying the local, waiting and unnamed files of {size} bytes read back: {held_whole:?}; restored {written}, unread {damaged}"
            ),
        );
        store.identity().clear(&[]).map_err(held)?;
        let (written, damaged) = reconciled(&store)?;
        let held_whole = ids
            .iter()
            .zip(sizes)
            .map(|(id, size)| {
                store
                    .files()
                    .read(id)
                    .map_err(held)
                    .map(|file| file.is_some() && whole(&store, id, size).unwrap_or(false))
            })
            .collect::<Out<Vec<_>>>()?;
        let read = held_whole.iter().filter(|&&held| held).count();
        green &= line(
            "file",
            read == sizes.len() && damaged == 0,
            &format!(
                "after clear(): {read} of the {} files of {size} bytes read back; restored {written}, unread {damaged}",
                sizes.len()
            ),
        );
        store.close().map_err(held)?;
        device.remove();
    }
    Ok(green)
}

/// The rows of `0..rows` the stood store holds.
fn present(store: &EmbeddedStore, rows: u32) -> Out<Vec<u32>> {
    let mut present = Vec::new();
    for row in 0..rows {
        if local(store, row)? {
            present.push(row);
        }
    }
    Ok(present)
}

fn copied(from: &std::path::Path, to: &std::path::Path) -> Out<()> {
    std::fs::remove_dir_all(to).ok();
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        std::fs::copy(entry.path(), to.join(entry.file_name()))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The writes, syncs, orders and truncates the store's files have taken.
fn operations() -> u64 {
    storage::FILES
        .read()
        .iter()
        .map(|tally| tally.writes + tally.syncs + tally.orders + tally.truncates)
        .sum()
}

const CUT_ROWS: u32 = 1_000;

/// `twin kept cuts`: a process that ends at any write, sync, order or truncate of an emptying loses
/// no local row and no `rejected` revision (docs/spec/storage/outbox.md, Keep).
fn cuts_case() -> Out<bool> {
    let device = Device::new("cuts");
    let store = device.stood(false, "x")?;
    for (identity, rows) in [("x", 0..CUT_ROWS / 2), ("y", CUT_ROWS / 2..CUT_ROWS)] {
        stand(&store, identity)?;
        for row in rows {
            write(&store, row, true, vec![1; FIELD])?;
        }
        refusal(&store, identity)?;
    }
    stand(&store, "x")?;
    store.close().map_err(held)?;
    drop(store);
    let dir = std::path::Path::new(&device.db)
        .parent()
        .ok_or("no directory")?
        .to_owned();
    let pristine = dir.with_extension("pristine");
    copied(&dir, &pristine)?;
    let mut green = true;
    for cause in ["reset", "relaid", "unlaid"] {
        let (mut cuts, mut failures) = (0_u64, Vec::new());
        for at in 0.. {
            copied(&pristine, &dir)?;
            if cause != "reset" {
                let store = device.launch(false).map_err(held)?;
                if cause == "relaid" {
                    store.relaid().map_err(held)?;
                } else {
                    store.unlaid().map_err(held)?;
                }
                store.close().map_err(held)?;
            }
            let before = operations();
            storage::FILES.fail_after(Some(at));
            let cut = device.launch(cause == "reset").map(drop);
            let done = operations() - before;
            storage::FILES.fail_after(None);
            cuts += 1;
            let lost = (|| -> Out<usize> {
                let store = device.stood(false, "x")?;
                let mut lost = 0;
                for (identity, rows) in [("x", 0..CUT_ROWS / 2), ("y", CUT_ROWS / 2..CUT_ROWS)] {
                    stand(&store, identity)?;
                    for row in rows {
                        lost += usize::from(!local(&store, row)?);
                    }
                    lost += usize::from(
                        store
                            .lifecycle()
                            .outbox()
                            .refused_all()
                            .map_err(held)?
                            .len()
                            != 1,
                    );
                }
                store.close().map_err(held)?;
                Ok(lost)
            })();
            match lost {
                Ok(0) => {}
                Ok(lost) => failures.push(format!("cut {at}: {lost} lost")),
                Err(error) => failures.push(format!("cut {at}: {error}")),
            }
            if cut.is_ok() && done < at {
                break;
            }
        }
        green &= line(
            "cuts",
            failures.is_empty(),
            &format!(
                "{cause}: {cuts} opens cut at each operation in turn, {} lost rows or failed to open{}",
                failures.len(),
                failures.iter().take(4).fold(String::new(), |mut all, one| {
                    all.push_str("; ");
                    all.push_str(one);
                    all
                })
            ),
        );
    }
    std::fs::remove_dir_all(&pristine).ok();
    device.remove();
    Ok(green)
}

const LOST_ROWS: u32 = 400;

/// `twin kept lost`: a batch no segment holds that does not read loses its rows and those of every
/// later batch, and no earlier one (docs/spec/storage/end.md, Torn).
fn lost_case() -> Out<bool> {
    let device = Device::new("lost");
    let store = device.stood(false, "x")?;
    for row in 0..LOST_ROWS {
        write(&store, row, true, vec![1; FIELD])?;
    }
    store.identity().fence().map_err(held)?;
    drop(store);
    let paths = storage::outbox::names(&device.db);
    let mut calls = paths
        .iter()
        .take(2)
        .filter_map(|path| Some((std::fs::read(path).ok()?, path)))
        .collect::<Vec<_>>();
    calls.sort_by_key(|(bytes, _)| bytes.len());
    let (mut bytes, path) = calls.pop().ok_or("no file of calls")?;
    let last = bytes
        .iter()
        .rposition(|&byte| byte != 0)
        .ok_or("an empty file of calls")?;
    let at = last * 3 / 5;
    bytes[at] ^= 1;
    std::fs::write(path, &bytes).map_err(|error| error.to_string())?;
    let store = device.stood(false, "x")?;
    let present = present(&store, LOST_ROWS)?;
    let prefix = present
        .iter()
        .copied()
        .eq(0..u32::try_from(present.len()).unwrap_or_default());
    let green = line(
        "lost",
        prefix && !present.is_empty() && present.len() < LOST_ROWS as usize,
        &format!(
            "a byte flipped {} bytes before the end of the batches: rows 0..{} of {LOST_ROWS} stand, a prefix of those written: {prefix}",
            last - at,
            present.len()
        ),
    );
    store.close().map_err(held)?;
    device.remove();
    Ok(green)
}

/// `twin kept device`: a local row is the device's, under every identity and through a `clear()`
/// and an emptying, and no other account's replicated row is read (patterns.yaml, Subject, Own).
fn device_case() -> Out<bool> {
    let device = Device {
        identity: "unauthenticated",
        ..Device::new("device")
    };
    let store = device.stood(false, "unauthenticated")?;
    write(&store, 0, true, vec![1; FIELD])?;
    stand(&store, "x")?;
    let mut green = line(
        "device",
        local(&store, 0)?,
        "a row saved before sign-in reads under x",
    );
    pushed(&store, "m-row", 0, false, Object::new())?;
    let row = crate::fixture::minted("rows", 0);
    if !read(&store, "rows", &row)? {
        return Err("x holds no replicated row".to_owned());
    }
    store.identity().clear(&[]).map_err(held)?;
    reconciled(&store)?;
    green &= line("device", local(&store, 0)?, "after x's clear() it reads");
    stand(&store, "y")?;
    green &= line("device", local(&store, 0)?, "y reads it");
    green &= line(
        "device",
        !read(&store, "rows", &row)?,
        "y reads no replicated row of x's by its id",
    );
    store.close().map_err(held)?;
    drop(store);
    let store = device.launch(false).map_err(held)?;
    store.relaid().map_err(held)?;
    store.close().map_err(held)?;
    drop(store);
    let store = device.stood(false, "y")?;
    green &= line(
        "device",
        local(&store, 0)?,
        "after an emptying while y stands, y reads it",
    );
    store.close().map_err(held)?;
    device.remove();
    Ok(green)
}

/// `twin kept piece`: a piece of a whole keep file that no longer reads is passed and reported,
/// every other row standing (docs/spec/storage/outbox.md, Keep).
fn piece_case() -> Out<bool> {
    let device = Device::new("piece");
    let store = device.stood(false, "x")?;
    for row in 0..CUT_ROWS {
        write(&store, row, true, vec![1; FIELD])?;
    }
    store.close().map_err(held)?;
    drop(store);
    let dir = std::path::Path::new(&device.db)
        .parent()
        .ok_or("no directory")?
        .to_owned();
    let pristine = dir.with_extension("pristine");
    copied(&dir, &pristine)?;
    let keep = storage::outbox::names(&device.db)
        .into_iter()
        .find(|path| path.ends_with("-outbox-keep") || path.ends_with("-outbox-kept-0"))
        .ok_or("no keep file")?;
    let mut green = false;
    for at in 0..1_000 {
        copied(&pristine, &dir)?;
        storage::FILES.fail_after(Some(at));
        drop(device.launch(true).map(drop));
        storage::FILES.fail_after(None);
        let mut bytes = std::fs::read(&keep).unwrap_or_default();
        if bytes.is_empty() {
            continue;
        }
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        std::fs::write(&keep, &bytes).map_err(|error| error.to_string())?;
        let store = device.launch(false).map_err(held)?;
        store.migration().prepare(&both_tables()).map_err(held)?;
        let (written, damaged) = stand(&store, "x")?;
        let standing = present(&store, CUT_ROWS)?.len();
        store.close().map_err(held)?;
        if damaged > 0 {
            green = line(
                "piece",
                standing < CUT_ROWS as usize && standing > 0,
                &format!(
                    "a byte of the keep file flipped before its take: {damaged} unread reported, {written} items restored, {standing} of {CUT_ROWS} rows standing"
                ),
            );
            break;
        }
    }
    std::fs::remove_dir_all(&pristine).ok();
    device.remove();
    if !green {
        println!("piece: RED no flipped piece was reported");
    }
    Ok(green)
}

/// `twin kept bytes <rows>`: every row written four times; what the outbox holds for the kept rows
/// at rest, and the most its files of calls held (principles.yaml, Cost).
fn bytes_case(rows: u32) -> Out<bool> {
    let dir: PathBuf = std::env::temp_dir().join("device-harness");
    let name = format!("twin-bytes-{}-{rows}", std::process::id());
    let db = crate::fixture::fresh(&dir, &name);
    let paths = storage::outbox::names(&db);
    let size = |path: &String| std::fs::metadata(path).map_or(0, |file| file.len());
    let sized = |kept: bool| {
        paths
            .iter()
            .filter(|path| kept != (path.ends_with("-outbox-0") || path.ends_with("-outbox-1")))
            .map(size)
            .sum::<u64>()
    };
    let mut random = Random::new(1);
    let script = script(&mut random, rows);
    let store = opened(&db, 0)?;
    let (mut peak, mut item) = (0, 0);
    for (commit, &row) in (1_usize..).zip(&script) {
        let field = drawn(FIELD, commit);
        item = write(&store, row, commit <= rows as usize, field)?;
        maintain(&store)?;
        fence(&store)?;
        peak = peak.max(sized(false));
    }
    let kept = sized(true);
    let newest = item * u64::from(rows);
    println!(
        "bytes: n {rows}: the outbox holds {kept} bytes outside its files of calls for kept rows, {:.2} times the {newest} bytes of their newest values; its files of calls held at most {peak}",
        over(kept, newest)
    );
    let before = storage::FILES.read();
    store.close().map_err(held)?;
    drop(store);
    let now = value::Time::decode(1.0, 1.8e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open_emptied(&db, "", "identity", [9; 32], bench_trace::KEY, now)
        .map_err(held)?;
    println!(
        "bytes: n {rows}: an emptying's open (keep, delete, take): {}",
        moved(&before)
    );
    store.migration().prepare(&both_tables()).map_err(held)?;
    let before = storage::FILES.read();
    let restored = store.lifecycle().outbox().restore_all().map_err(held)?;
    println!(
        "bytes: n {rows}: its restore wrote {} rows: {}",
        restored.written,
        moved(&before)
    );
    let green = restored.written == rows as usize;
    store.close().map_err(held)?;
    std::fs::remove_dir_all(dir.join(&name)).map_err(|error| error.to_string())?;
    Ok(line(
        "bytes",
        green,
        &format!("n {rows}: every row restored"),
    ))
}

/// A deployment's id of a row of `rows`.
const HOSTED: &str = "j570e1r70w3ge1r70w3ge1r70w3gekrr";

/// The most calls `twin kept renamed` settles while it waits for the files of calls to compact.
const SETTLED: usize = 100_000;

fn settled(store: &EmbeddedStore, mutation: &str, hosted: Option<String>) -> Out<()> {
    let seq = store
        .writes()
        .seq(mutation)
        .map_err(held)?
        .ok_or("the call is not queued")?;
    let outcome = storage::WriteOutcome::Applied {
        at: value::Version::new(1),
        receipt: storage::Receipt {
            ids: vec![hosted],
            ..storage::Receipt::default()
        },
    };
    store
        .writes()
        .settle(seq, outcome, None, value::Time::ZERO)
        .map_err(held)?;
    Ok(())
}

/// `twin kept renamed`: a local row holding the minted id of an own insert still resolves it after
/// the files of calls compacted and an emptying (docs/spec/storage/ids.md, Reset).
fn renamed_case() -> Out<bool> {
    let device = Device::new("renamed");
    let store = device.stood(false, "x")?;
    let minted = crate::fixture::minted("rows", 0);
    pushed(&store, "m-row", 0, false, Object::new())?;
    let mut fields = Object::new();
    fields.insert("to", Value::String(minted.clone()));
    let run = store.writes().run();
    run.start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })
    .map_err(held)?;
    run.write(
        &RunWrite::Insert {
            table: TABLE.to_owned(),
            id: crate::fixture::minted(TABLE, 0),
            root: true,
        },
        None,
        &Value::Object(fields).encode(),
        &mut |_| Ok(()),
    )
    .map_err(held)?;
    run.finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })
    .map_err(held)?;
    settled(&store, "m-row", Some(HOSTED.to_owned()))?;
    let calls: Vec<String> = storage::outbox::names(&device.db)
        .into_iter()
        .filter(|path| path.ends_with("-outbox-0") || path.ends_with("-outbox-1"))
        .collect();
    let sizes = || {
        calls
            .iter()
            .map(|path| std::fs::metadata(path).map_or(0, |file| file.len()))
            .collect::<Vec<_>>()
    };
    let (mut before, mut compacted) = (sizes(), 0);
    for call in 1..=SETTLED {
        let mutation = format!("m-{call}");
        pushed(&store, &mutation, call + 1, false, Object::new())?;
        settled(&store, &mutation, None)?;
        maintain(&store)?;
        fence(&store)?;
        let after = sizes();
        compacted += usize::from(before.iter().zip(&after).any(|(was, is)| is < was));
        before = after;
        if compacted > 0 {
            println!("renamed: the files of calls compacted after {call} settled calls");
            break;
        }
    }
    println!(
        "renamed: the files of calls hold {} bytes",
        before.iter().sum::<u64>()
    );
    store.close().map_err(held)?;
    drop(store);
    let store = device.launch(false).map_err(held)?;
    store.relaid().map_err(held)?;
    store.close().map_err(held)?;
    drop(store);
    let store = device.stood(false, "x")?;
    let held_to = device_row(&store, &crate::fixture::minted(TABLE, 0))?
        .and_then(|bytes| Value::decode(&bytes).ok())
        .and_then(|value| match value {
            Value::Object(object) => object.get("to").cloned(),
            _ => None,
        });
    let mapping = value::RowId::decode(&minted)
        .map(|id| store.ids().mapping("rows", id))
        .transpose()
        .map_err(held)?
        .flatten()
        .and_then(|mapping| mapping.convex_id().map(str::to_owned));
    let holds = held_to == Some(Value::String(minted));
    let green = line(
        "renamed",
        compacted > 0 && holds && mapping.as_deref() == Some(HOSTED),
        &format!(
            "{compacted} compactions then an emptying: the local row holds the minted id: {holds}; that id names {}",
            mapping.as_deref().unwrap_or("nothing")
        ),
    );
    store.close().map_err(held)?;
    device.remove();
    Ok(green)
}

/// The entries the store's table `table` holds, of every partition.
fn entries(store: &EmbeddedStore, table: &str) -> Out<u64> {
    let tally = store.lifecycle().maintenance().tally().map_err(held)?;
    Ok(tally
        .into_iter()
        .filter(|(label, ..)| label == table)
        .map(|(_, entries, ..)| entries)
        .sum())
}

/// `twin kept keyrings`: the items resets write for one keyring call are kept by their own key
/// (docs/spec/storage/outbox.md, Kept; docs/spec/sync/keys.yaml, Borne).
fn keyrings_case() -> Out<bool> {
    let device = Device::new("keyrings");
    let mut store = device.stood(false, "x")?;
    let root = [1; 32];
    let mut call = Object::new();
    call.insert("entries", Value::Array(vec![Value::Bytes(vec![2; 64])]));
    let mut proposed = storage::KeyringsHeld::default();
    proposed.proposed.insert(
        root,
        storage::KeyringProposed {
            root,
            append: Value::Object(call).encode(),
            entries: Vec::new(),
            owed: Vec::new(),
            staged: Vec::new(),
        },
    );
    let principal = store.identity().key();
    store.keyrings().keep(&principal, &proposed).map_err(held)?;
    let standing = |store: &EmbeddedStore| -> Out<bool> {
        Ok(store
            .keyrings()
            .held(&principal)
            .map_err(held)?
            .proposed
            .contains_key(&root))
    };
    let reset = |store: EmbeddedStore| -> Out<EmbeddedStore> {
        store.lifecycle().outbox().keep().map_err(held)?;
        store.close().map_err(held)?;
        drop(store);
        device.stood(true, "x")
    };
    let mut counts = Vec::new();
    for resets in 1..=100 {
        store = reset(store)?;
        if [1, 10, 100].contains(&resets) {
            counts.push((resets, entries(&store, "Items")?, standing(&store)?));
        }
    }
    let green = line(
        "keyrings",
        counts.iter().all(|&(_, held, stands)| held == 1 && stands),
        &format!("(resets, items held, call proposed): {counts:?}"),
    );
    let answered = storage::KeyringsHeld {
        answered: std::iter::once(root).collect(),
        ..storage::KeyringsHeld::default()
    };
    store.keyrings().keep(&principal, &answered).map_err(held)?;
    let gone = !standing(&store)?;
    store = reset(store)?;
    println!(
        "keyrings: once answered the call is gone: {gone}; after one more reset it is proposed again: {}; items held {}",
        standing(&store)?,
        entries(&store, "Items")?
    );
    store.close().map_err(held)?;
    device.remove();
    Ok(green)
}

/// A file of `twin kept cleared`: its number and its size, which alone sets its bytes.
#[derive(Clone, Copy)]
struct Stored(usize, usize);

impl Stored {
    fn id(self) -> String {
        crate::fixture::minted("_storage", self.0)
    }

    fn hosted(self) -> String {
        crate::fixture::convex_id(self.0)
    }
}

const LOCAL: Stored = Stored(1, 1000);
const WAITING: Stored = Stored(2, 1100);
/// Waits for its upload, deleted by its mutation.
const DELETED: Stored = Stored(3, 1200);
const UNNAMED: Stored = Stored(4, 1300);
const DOWNLOADED: Stored = Stored(5, 1400);
const UPLOADED: Stored = Stored(6, 1500);
/// A local file and an uploaded one of the same bytes.
const SHARED: [Stored; 2] = [Stored(7, 1600), Stored(8, 1600)];

/// Uploads every upload that waits, as a host does, answering each file's number of bytes and
/// whether its bytes read back.
fn uploaded_all(store: &EmbeddedStore, sizes: &[Stored]) -> Out<Vec<(usize, bool)>> {
    let files = store.files();
    let mut sent = Vec::new();
    while let Some(upload) = files
        .lease(storage::UploadLeaseWrite::Claimed {
            now_ms: 2,
            after: None,
            posting: Arc::default(),
        })
        .map_err(held)?
    {
        let file = sizes
            .iter()
            .find(|file| file.id() == upload.local_storage_id)
            .ok_or("an upload of no file of the case")?;
        sent.push((file.1, bytes(store, &upload.sha256, file.1)?));
        files
            .uploaded(&upload.local_storage_id, &file.hosted(), 2)
            .map_err(held)?;
    }
    sent.sort_unstable();
    Ok(sent)
}

/// A file the deployment told, fetched, answering the id the device filed it under.
fn downloaded(store: &EmbeddedStore, file: Stored) -> Out<String> {
    let spare = Stored(file.0 + 100, file.1);
    filed(store, &spare.id(), spare.1, "local")?;
    let sha256 = store
        .files()
        .read(&spare.id())
        .map_err(held)?
        .ok_or("no spare file")?
        .sha256;
    store.files().remove(&spare.id()).map_err(held)?;
    let request = storage::page::Request {
        path: "files:list".into(),
        args: Value::Object(Object::new()),
        paged: None,
    };
    let hosted = file.hosted();
    store
        .pages()
        .land(
            &[storage::landing::Reply {
                query: value::QueryKey::of(&request.path, &request.args, None),
                request: &request,
                answer: storage::landing::ReadAnswer::Result {
                    text: "[]".into(),
                    withheld: None,
                    rows: Vec::new(),
                    files: vec![storage::landing::File {
                        storage: storage::landing::HostedId::decode(&hosted)
                            .ok_or("no hosted id")?,
                        file: storage::HostedFile {
                            sha256,
                            size: i64::try_from(file.1).map_err(|error| error.to_string())?,
                            content_type: None,
                            created_time: Some(1),
                            served: Some(storage::ServedFile {
                                url: "https://files.invalid/one".to_owned(),
                                seal: storage::FileSeal::Plain,
                            }),
                        },
                    }],
                    texts: Vec::new(),
                    stand: Vec::new(),
                },
            }],
            &storage::Answered {
                through: value::Version::new(1),
                live: &|_| true,
                refused: &|_| false,
                switches: &|_| false,
            },
            value::Time::ZERO,
        )
        .map_err(held)?;
    let download = store
        .files()
        .downloads(None, 1)
        .map_err(held)?
        .pop()
        .ok_or("nothing to download")?;
    let stage = store.lifecycle().stage().map_err(held)?;
    store
        .lifecycle()
        .append(stage.stage, &drawn(file.1, 0))
        .map_err(held)?;
    store
        .files()
        .install(&download, Some(stage.stage))
        .map_err(held)?
        .ok_or_else(|| "the download did not install".to_owned())
}

/// What `twin kept cleared` holds of its files against what stood before the `clear()`.
fn own_files(
    store: &EmbeddedStore,
    at: &str,
    before: &[Option<storage::FileMetadata>],
    gone: &[String],
) -> Out<bool> {
    let files = store.files();
    let stands = |file: Stored, was: &Option<storage::FileMetadata>| -> Out<bool> {
        let now = files.read(&file.id()).map_err(held)?;
        Ok(now.is_some() && now == *was && whole(store, &file.id(), file.1)?)
    };
    let kept = [LOCAL, SHARED[0], WAITING, UNNAMED]
        .into_iter()
        .zip(before)
        .map(|(file, was)| stands(file, was))
        .collect::<Out<Vec<_>>>()?;
    let waits: Vec<String> = files
        .uploads(None, 8)
        .map_err(held)?
        .into_iter()
        .map(|upload| upload.local_storage_id)
        .collect();
    let mut named = Object::new();
    named.insert("file", Value::String(WAITING.id()));
    let blocked = files
        .waits(&Value::Object(named), &[], &mut std::iter::empty())
        .map_err(held)?;
    let queued = store.writes().seq("m-file").map_err(held)?.is_some();
    let mut left = 0;
    for id in gone {
        left += usize::from(files.read(id).map_err(held)?.is_some());
    }
    let contents = entries(store, "FileContents")?;
    let mut green = said(
        kept[0] && kept[1],
        &format!(
            "{at}, a local function's file reads, bytes and metadata: {}",
            kept[0] && kept[1]
        ),
    );
    green &= said(
        kept[2]
            && waits.contains(&WAITING.id())
            && waits.contains(&DELETED.id())
            && blocked
            && queued,
        &format!(
            "{at}, a file whose upload waits is there: {}; uploads that wait: {} of 2; the write naming it is queued and waits: {}",
            kept[2],
            waits.len(),
            queued && blocked
        ),
    );
    green &= said(
        kept[3] && files.unnamed(&UNNAMED.id()).map_err(held)?,
        &format!("{at}, a file no call named is there: {}", kept[3]),
    );
    green &= said(
        left == 0 && contents == 5,
        &format!(
            "{at}, downloaded and uploaded files left: {left} of {}; contents held: {contents}, of 5 own",
            gone.len()
        ),
    );
    Ok(green)
}

/// `twin kept cleared`: the files a `clear()` leaves, live, after a reopen and after an emptying
/// that follows (docs/spec/patterns.yaml, Own).
fn cleared_files() -> Out<bool> {
    let device = Device::new("own");
    let mut store = device.stood(false, "x")?;
    // Uploaded before any other file waits, so each claim is of the file just stored.
    let every = [
        LOCAL, WAITING, DELETED, UNNAMED, UPLOADED, SHARED[0], SHARED[1],
    ];
    for file in [UPLOADED, SHARED[1]] {
        filed(&store, &file.id(), file.1, "waiting")?;
        uploaded_all(&store, &every)?;
    }
    filed(&store, &LOCAL.id(), LOCAL.1, "local")?;
    filed(&store, &SHARED[0].id(), SHARED[0].1, "local")?;
    filed(&store, &WAITING.id(), WAITING.1, "waiting")?;
    filed(&store, &DELETED.id(), DELETED.1, "waiting")?;
    store.files().remove(&DELETED.id()).map_err(held)?;
    filed(&store, &UNNAMED.id(), UNNAMED.1, "unnamed")?;
    let fetched = downloaded(&store, DOWNLOADED)?;
    let mut args = Object::new();
    args.insert("file", Value::String(WAITING.id()));
    pushed(&store, "m-file", 0, false, args)?;
    let gone = vec![fetched, UPLOADED.hosted(), SHARED[1].hosted()];
    for id in &gone {
        if store.files().read(id).map_err(held)?.is_none() {
            return Err(format!("{id} is not there before the clear"));
        }
    }
    let before = [LOCAL, SHARED[0], WAITING, UNNAMED]
        .into_iter()
        .map(|file| store.files().read(&file.id()).map_err(held))
        .collect::<Out<Vec<_>>>()?;
    store.identity().clear(&[]).map_err(held)?;
    let (_, damaged) = reconciled(&store)?;
    let mut green = own_files(&store, "live", &before, &gone)?;
    store.close().map_err(held)?;
    drop(store);
    store = device.launch(false).map_err(held)?;
    store.migration().prepare(&both_tables()).map_err(held)?;
    let (_, reopened) = stand(&store, "x")?;
    green &= own_files(&store, "reopened", &before, &gone)?;
    store.close().map_err(held)?;
    drop(store);
    let dir = std::path::Path::new(&device.db)
        .parent()
        .ok_or("no directory")?
        .to_owned();
    let pristine = dir.with_extension("pristine");
    copied(&dir, &pristine)?;
    let emptied = device.launch(true).map_err(held)?;
    emptied.migration().prepare(&both_tables()).map_err(held)?;
    let (_, after) = stand(&emptied, "x")?;
    let read = [LOCAL, SHARED[0], WAITING, UNNAMED]
        .into_iter()
        .map(|file| whole(&emptied, &file.id(), file.1))
        .collect::<Out<Vec<_>>>()?;
    green &= said(
        damaged == 0 && reopened == 0 && after == 0 && read.iter().all(|&read| read),
        &format!(
            "items a restore cannot read after the clear: {damaged}, the reopen: {reopened}, an emptying: {after}; local, waiting and unnamed files read after it: {} of 4",
            read.iter().filter(|&&read| read).count()
        ),
    );
    emptied.close().map_err(held)?;
    drop(emptied);
    copied(&pristine, &dir)?;
    std::fs::remove_dir_all(&pristine).ok();
    store = device.launch(false).map_err(held)?;
    store.migration().prepare(&both_tables()).map_err(held)?;
    stand(&store, "x")?;
    store.files().remove(&LOCAL.id()).map_err(held)?;
    let deletes = store.files().read(&LOCAL.id()).map_err(held)?.is_none();
    green &= said(
        deletes && entries(&store, "FileContents")? == 4,
        &format!("a local file's delete still works: {deletes}"),
    );
    let sent = uploaded_all(&store, &every)?;
    let settles = sent == [(WAITING.1, true), (DELETED.1, true)]
        && settled(&store, "m-file", None).is_ok()
        && store.writes().seq("m-file").map_err(held)?.is_none();
    green &= said(
        settles && entries(&store, "FileContents")? == 3,
        &format!(
            "{} waiting files upload with their bytes and the write naming one settles: {settles}",
            sent.len()
        ),
    );
    let named = store.files().name(&UNNAMED.id()).map_err(held)?;
    green &= said(
        named,
        &format!("the file no call named can still be named: {named}"),
    );
    store.close().map_err(held)?;
    device.remove();
    green &= kept_nothing()?;
    Ok(green)
}

/// An emptying of a store that keeps nothing reports nothing unread
/// (docs/spec/storage/outbox.md, Keep).
fn kept_nothing() -> Out<bool> {
    let device = Device::new("nothing");
    device.stood(false, "x")?.close().map_err(held)?;
    let store = device.launch(true).map_err(held)?;
    store.migration().prepare(&both_tables()).map_err(held)?;
    let (written, damaged) = stand(&store, "x")?;
    store.close().map_err(held)?;
    device.remove();
    Ok(said(
        written == 0 && damaged == 0,
        &format!("an emptying of a store that keeps nothing: restored {written}, unread {damaged}"),
    ))
}

/// One named case's answer, a failure printed as red.
fn answered(name: &str, ran: Out<bool>) -> bool {
    ran.unwrap_or_else(|error| {
        println!("{name}: RED failed: {error}");
        false
    })
}

/// `twin kept cleared`: what one account's `clear()` and the reconcile after it keep
/// (docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/storage/outbox.md, Kept).
#[expect(
    clippy::too_many_lines,
    reason = "one scripted device, in the order it acts"
)]
fn cleared() -> Out<bool> {
    let dir = std::env::temp_dir().join("device-harness");
    let db = crate::fixture::fresh(&dir, &format!("twin-cleared-{}", std::process::id()));
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open(&db, "", "x", [7; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&both_tables()).map_err(held)?;
    store.identity().write("x", None, None).map_err(held)?;
    reconciled(&store)?;
    write(&store, 0, true, vec![0; FIELD])?;
    pushed(&store, "m-queued", 0, false, Object::new())?;
    pushed(&store, "m-job", 1, true, Object::new())?;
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
