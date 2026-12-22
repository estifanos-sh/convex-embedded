//! The judges' controls (docs/engineering/shape.yaml, Gates): a case each judge must call red, run
//! before a sweep, so a judge that passes one is itself a red.

use std::collections::BTreeMap;
use std::sync::Arc;

use lsm::counted::{Counted, SLOTS, SPANS, Slot, Slots, Spans, UNITS};
use lsm::{Engine, Error, File, Io, MemoryIo};

use super::{ANSWERED, COUNTERS, PUSH, Probe, SEGMENT, SPANNED, Sample, judge, overspent, reached};

/// The operation the controls' samples are judged as.
const CONTROL: &str = "control";

/// Answers whether every control held, printing each one that did not.
pub(super) fn held() -> bool {
    let mut held = true;
    if !zeroed() {
        println!(
            "growth: RED control: a sample reading 2 segment units over 1 its keys reach, beside medians of 0, is no red"
        );
        held = false;
    }
    if !distinct() {
        println!(
            "growth: RED control: a unit reached twice in one operation is not reached once, or once in each of two"
        );
        held = false;
    }
    let (unbegun, begun, between) = placed();
    if unbegun != 0 || begun > 2 * UNITS || between != 0 || BEGUN.full() {
        println!(
            "growth: RED control: placing a reached unit probes {unbegun} slots over {} reaches before any operation, {begun} over {UNITS} reaches in one operation, and {between} over {} reaches after it ended, the table full: {}",
            3 * UNITS,
            3 * UNITS,
            BEGUN.full()
        );
        held = false;
    }
    if !product() {
        println!(
            "growth: RED control: a landing whose records and answer bytes each grow tenfold allocating a hundredfold is no red, or allocating tenfold is"
        );
        held = false;
    }
    if !wire() {
        println!(
            "growth: RED control: a landing's answer bytes growing a hundredfold over a tenfold value, element count and record count is no red, or growing tenfold is"
        );
        held = false;
    }
    match doubled() {
        Ok(true) => {}
        Ok(false) => {
            println!(
                "growth: RED control: a unit read twice from its file for one reach is within its span"
            );
            held = false;
        }
        Err(error) => {
            println!("growth: RED control: the doubled read failed: {error}");
            held = false;
        }
    }
    held
}

fn sample(reads: u64, spanned: u64) -> Sample {
    let mut counts = [0; COUNTERS.len()];
    for (at, counter) in COUNTERS.iter().enumerate() {
        if *counter == SEGMENT {
            counts[at] = reads;
        } else if *counter == SPANNED {
            counts[at] = spanned;
        }
    }
    Sample {
        counts,
        bytes: 1,
        records: 1,
        elements: 1,
    }
}

/// Six small rounds and five big ones reading nothing, and one big round reading 2 segment units
/// over the 1 its keys reach: both medians are 0, and the round past its span is red.
fn zeroed() -> bool {
    let small = BTreeMap::from([(CONTROL, vec![sample(0, 0); 6])]);
    let mut grown = vec![sample(0, 0); 5];
    grown.push(sample(2, 1));
    let big = BTreeMap::from([(CONTROL, grown)]);
    let mut red = false;
    judge(&small, &big, &mut |_, counter, judged| {
        red |= counter == SEGMENT && judged.red();
    });
    red
}

/// A landing's sample: its allocations, answer bytes, records, value bytes and elements carried.
fn landed(allocations: u64, answered: u64, records: u64, bytes: u64, elements: u64) -> Sample {
    let mut counts = [0; COUNTERS.len()];
    counts[0] = allocations;
    counts[ANSWERED] = answered;
    Sample {
        counts,
        bytes,
        records,
        elements,
    }
}

/// Whether `counter` of a push is red with `small` samples at `s` and `big` at `10s`.
fn red(counter: &str, small: Sample, big: Sample) -> bool {
    let small = BTreeMap::from([(PUSH, vec![small; 6])]);
    let big = BTreeMap::from([(PUSH, vec![big; 6])]);
    let mut red = false;
    judge(&small, &big, &mut |_, judged_counter, judged| {
        red |= judged_counter == counter && judged.red();
    });
    red
}

/// A push whose records and answer bytes both grow tenfold: allocating a hundredfold is red,
/// for no product of its inputs stands for one of them, and allocating tenfold is not.
fn product() -> bool {
    let small = landed(1_000, 1_000, 10, 1_000, 10);
    red(
        "allocations",
        small,
        landed(100_000, 10_000, 100, 10_000, 100),
    ) && !red(
        "allocations",
        small,
        landed(10_000, 10_000, 100, 10_000, 100),
    )
}

/// A push's answer bytes, judged against the inputs that are not the wire: growing a hundredfold
/// over a tenfold value, element count and record count is red, and growing tenfold is not.
fn wire() -> bool {
    let small = landed(1_000, 1_000, 10, 1_000, 10);
    red(
        "answer bytes",
        small,
        landed(10_000, 100_000, 100, 10_000, 100),
    ) && !red(
        "answer bytes",
        small,
        landed(10_000, 10_000, 100, 10_000, 100),
    )
}

/// One unit reached twice in an operation counts once, and again in the next operation.
fn distinct() -> bool {
    let cache = SPANS.cache();
    SPANS.begin();
    let before = SPANS.reached();
    SPANS.reach(cache, 1, 7);
    SPANS.reach(cache, 1, 7);
    let once = SPANS.reached() - before;
    SPANS.begin();
    SPANS.reach(cache, 1, 7);
    SPANS.end();
    once == 1 && SPANS.reached() - before == 2
}

/// Units reached where no bench operation measures, as the core's own runs reach them.
static UNBEGUN: Spans = Spans::new(&UNBEGUN_SLOTS);
static UNBEGUN_SLOTS: Slots = [const { Slot::vacant() }; SLOTS];
/// Units one bench operation reaches, then more after it ends.
static BEGUN: Spans = Spans::new(&BEGUN_SLOTS);
static BEGUN_SLOTS: Slots = [const { Slot::vacant() }; SLOTS];

/// The slots probed placing three tables' worth of units before any operation, a table's worth in
/// one operation, and three tables' worth after it ended: none, about one a reach at any fill, and
/// none (docs/spec/storage/lsm.yaml, Counted).
fn placed() -> (u64, u64, u64) {
    let (cache, before) = (UNBEGUN.cache(), UNBEGUN.probed());
    for unit in 0..3 * UNITS {
        UNBEGUN.reach(cache, 1, unit);
    }
    let unbegun = UNBEGUN.probed() - before;
    let (cache, before) = (BEGUN.cache(), BEGUN.probed());
    BEGUN.begin();
    for unit in 0..UNITS {
        BEGUN.reach(cache, 1, unit);
    }
    BEGUN.end();
    let begun = BEGUN.probed() - before;
    let before = BEGUN.probed();
    for unit in UNITS..4 * UNITS {
        BEGUN.reach(cache, 1, unit);
    }
    (unbegun, begun, BEGUN.probed() - before)
}

/// One key folded into a segment and read once over files that read every request twice: each
/// unit the read reaches is fetched twice, a redundant read (docs/spec/principles.yaml, Cost),
/// whatever the engine caches, so its round is red.
fn doubled() -> Result<bool, Error> {
    let counted: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), &storage::FILES));
    let io: Arc<dyn Io> = Arc::new(Twice(counted));
    let reopen = || Engine::open(Arc::clone(&io), CONTROL).map(Arc::new);
    let engine = reopen()?;
    let mut txn = engine.transaction();
    txn.write(b"k", [7; 64]);
    txn.commit(false)?;
    engine.close()?;
    drop(engine);
    let engine = reopen()?;
    let probe = Probe::apart(None);
    engine.snapshot()?.read(b"k")?;
    let mut counts = [0; COUNTERS.len()];
    for (at, count) in probe.since(None) {
        counts[at] = count;
    }
    SPANS.end();
    let read = Sample {
        counts,
        bytes: 1,
        records: 1,
        elements: 1,
    };
    Ok(overspent(&reached([read].iter())) > 0)
}

/// Files that read every request twice.
struct Twice(Arc<dyn Io>);

struct TwiceFile(Arc<dyn File>);

impl Io for Twice {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        Ok(Arc::new(TwiceFile(self.0.open(name)?)))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        self.0.delete(name)
    }

    fn retire(&self, name: &str) -> Result<(), Error> {
        self.0.retire(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.0.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.0.names()
    }

    fn capacity(&self) -> Option<usize> {
        self.0.capacity()
    }
}

impl File for TwiceFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.0.read(at, buffer)?;
        self.0.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        self.0.write(at, bytes)
    }

    fn sync(&self) -> Result<(), Error> {
        self.0.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.0.order()
    }

    fn start(&self, at: u64, len: u64) -> Result<(), Error> {
        self.0.start(at, len)
    }

    fn size(&self) -> Result<u64, Error> {
        self.0.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.0.truncate(size)
    }
}
