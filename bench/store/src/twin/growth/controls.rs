//! The judges' controls (docs/engineering/shape.yaml, Gates): a case each judge must call red, run
//! before a sweep, so a judge that passes one is itself a red.

use std::collections::BTreeMap;
use std::sync::Arc;

use lsm::counted::Counted;
use lsm::{Engine, Error, Io, MemoryIo};

use super::{COUNTERS, Probe, SEGMENT, SPANNED, Sample, judge, spans};

/// The operation the controls' samples are judged as.
const CONTROL: &str = "control";

/// Answers whether every control was red, printing each one that was not.
pub(super) fn held() -> bool {
    let mut held = true;
    if !zeroed() {
        println!(
            "growth: RED control: a sample reading 2 segment units over 1 its keys reach, beside medians of 0, is no red"
        );
        held = false;
    }
    match repeated() {
        Ok(true) => {}
        Ok(false) => {
            println!(
                "growth: RED control: a key read twice from its segment in one writing transaction is within its span"
            );
            held = false;
        }
        Err(error) => {
            println!("growth: RED control: the repeated read failed: {error}");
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

/// One key folded into a segment, then read twice by one writing transaction, which admits no
/// block (docs/spec/storage/segments.md, Admission): the second read fetches a unit the first
/// already reached, a redundant read (docs/spec/principles.yaml, Cost), so its round is red.
fn repeated() -> Result<bool, Error> {
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), &storage::FILES));
    let reopen = || Engine::open(Arc::clone(&io), CONTROL).map(Arc::new);
    let engine = reopen()?;
    let mut txn = engine.transaction();
    txn.write(b"k", [7; 64]);
    txn.commit(false)?;
    engine.close()?;
    drop(engine);
    let engine = reopen()?;
    let probe = Probe::now(None);
    let txn = engine.writing();
    for _ in 0..2 {
        txn.read(b"k")?;
    }
    let mut counts = [0; COUNTERS.len()];
    for (at, count) in probe.since(None) {
        counts[at] = count;
    }
    let read = Sample {
        counts,
        bytes: 1,
        records: 1,
    };
    Ok(spans(CONTROL, "repeated read", &[sample(0, 0), read]))
}
