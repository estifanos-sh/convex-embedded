//! `scale memtable`: what a log's writes hold resident (docs/spec/storage/segments.md, Sorted),
//! counted in one process on the same commits: the memtable that takes a log's commits, every
//! version of each key, against the sorted run it is sorted into, one entry a key, each at 4 MiB
//! of framed log (the store's backlog), and a point read of every key from each, the two
//! alternating over the rounds, in the instructions this process retired (`proc_pid_rusage`); and
//! the sorts the same commits cost settled one by one, the bytes they wrote a logged byte and what
//! the memtable and run held.
//! Two shapes: a held page's write, 17 records of about 58 bytes over 12 keys, five rewritten by
//! a later commit (docs/spec/sync/pages.yaml, Held), and replicated inserts, a 100-byte row and
//! eleven index keys a row, 1,000 rows a commit. Reported, never gated.
//! And what a memtable costs before its first value: the bytes an open store holds resident, and
//! the allocations of the commits after a sort, of which the first touches a fresh memtable, each
//! one 20-byte value, so a first commit that pays for more than it stores shows apart from the
//! ones after it.

use std::process::ExitCode;
use std::sync::Arc;

use lsm::{Batch, Engine, Error, MemoryIo, Probe};

use crate::HEAP;

const LOG: u64 = 4 * 1024 * 1024;
const ROUNDS: usize = 9;

/// The instructions this process has retired.
#[cfg(target_vendor = "apple")]
fn instructions() -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` is a `rusage_info_v4`, the record `RUSAGE_INFO_V4` asks the kernel to fill.
    let read = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast(),
        )
    };
    if read != 0 {
        return 0;
    }
    // SAFETY: the kernel filled the record.
    unsafe { info.assume_init() }.ri_instructions
}

#[cfg(not(target_vendor = "apple"))]
const fn instructions() -> u64 {
    0
}

/// A `SplitMix64` stream, so ids spread over the key space as minted ids do.
struct Ids(u64);

impl Ids {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = self.0;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        drawn ^ (drawn >> 31)
    }
}

fn key(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// Held pages' writes until the log reaches `LOG`: each page's 12 keys under its subscription
/// written in one commit, then five of them again in the next.
fn held() -> Vec<Batch> {
    let mut ids = Ids(1);
    let mut batches = Vec::new();
    let mut logged = 0u64;
    while logged < LOG {
        let subscription = ids.next().to_be_bytes();
        let keys: Vec<Vec<u8>> = (0..12u8)
            .map(|kind| {
                key(&[
                    b"\x07held",
                    &subscription,
                    &[kind],
                    &ids.next().to_be_bytes()[..6],
                ])
            })
            .collect();
        let mut first = Batch::new();
        for (at, held) in keys.iter().enumerate() {
            first.write(held.clone(), vec![u8::try_from(at).unwrap_or(0); 20]);
            logged += 58;
        }
        let mut again = Batch::new();
        for held in keys.iter().take(5) {
            again.write(held.clone(), vec![0xee; 20]);
            logged += 58;
        }
        batches.push(first);
        batches.push(again);
    }
    batches
}

/// Replicated inserts until the log reaches `LOG`: each row's document and eleven index entries.
fn inserts() -> Vec<Batch> {
    let mut ids = Ids(7);
    let mut batches = Vec::new();
    let mut logged = 0u64;
    while logged < LOG {
        let mut batch = Batch::new();
        for _ in 0..1_000 {
            let id = ids.next().to_be_bytes();
            batch.write(key(&[b"\x02doc\x00\x11", &id]), vec![0x61; 120]);
            logged += 140;
            for index in 0..11u8 {
                let field = ids.next().to_be_bytes();
                batch.write(
                    key(&[b"\x03idx\x00\x11", &[index], &field[..4], &id]),
                    id.to_vec(),
                );
                logged += 36;
            }
        }
        batches.push(batch);
    }
    batches
}

#[expect(
    clippy::cast_precision_loss,
    reason = "bytes and instructions stay far below 2^52, where an f64 is exact"
)]
fn print(shape: &str, probe: &Probe) {
    let per = |bytes: u64| bytes as f64 / probe.logged.max(1) as f64;
    let read = |instructions: u64| instructions as f64 / probe.keys.max(1) as f64;
    println!(
        "memtable {shape}: {} B logged, {} keys, {} versions; memtable {} B ({:.3} a logged byte), sorted {} B ({:.3} a logged byte, {:.3}x the memtable); a point read of each key: memtable {:.0} instructions, sorted {:.0} ({:.3}x), median of {ROUNDS} alternating rounds",
        probe.logged,
        probe.keys,
        probe.versions,
        probe.memtable,
        per(probe.memtable),
        probe.sorted,
        per(probe.sorted),
        probe.sorted as f64 / probe.memtable.max(1) as f64,
        read(probe.memtable_reads),
        read(probe.sorted_reads),
        probe.sorted_reads as f64 / probe.memtable_reads.max(1) as f64,
    );
    let sorts = &probe.sorts;
    println!(
        "memtable {shape} settled: {} sorts over {} commits, {} B written ({:.3} a logged byte) in {} instructions ({:.2} a byte written), peak {} B ({:.3} a logged byte), mean held {:.0} B ({:.3} a logged byte)",
        sorts.sorts,
        sorts.commits,
        sorts.written,
        per(sorts.written),
        sorts.instructions,
        sorts.instructions as f64 / sorts.written.max(1) as f64,
        sorts.peak,
        per(sorts.peak),
        sorts.held as f64 / sorts.commits.max(1) as f64,
        sorts.held as f64 / sorts.commits.max(1) as f64 / probe.logged.max(1) as f64,
    );
}

/// The bytes an open store holds resident, and after its first commit, which sorts into the
/// run it starts and leaves a fresh memtable; then the allocations of the commits after it.
fn touched() -> Result<(), Error> {
    let (opened, engine) = HEAP.measure(|| Engine::open(Arc::new(MemoryIo::new()), "touched"));
    let engine = Arc::new(engine?);
    let (sorted, committed) = HEAP.measure(|| {
        let mut txn = engine.transaction();
        for at in 0..100u32 {
            txn.write(format!("k{at:08}").into_bytes(), vec![0x61; 20]);
        }
        txn.commit(false)
    });
    committed?;
    println!(
        "memtable first touch: open holds {} B in {} blocks; the first commit, 100 values and a sort, {} B more",
        opened.live, opened.blocks, sorted.live,
    );
    for at in 0..4u32 {
        let (usage, committed) = HEAP.measure(|| {
            let mut txn = engine.transaction();
            txn.write(format!("t{at:08}").into_bytes(), vec![0x62; 20]);
            txn.commit(false)
        });
        committed?;
        println!(
            "memtable first touch: commit {} after the sort, one 20 B value: {} B allocated in {} blocks, {} B live",
            at + 1,
            usage.allocated,
            usage.blocks,
            usage.live,
        );
    }
    Ok(())
}

fn measured() -> Result<(), Error> {
    touched()?;
    for (shape, batches) in [("held", held()), ("inserts", inserts())] {
        let probe = lsm::probe(batches, &instructions, ROUNDS)?;
        print(shape, &probe);
    }
    Ok(())
}

pub fn run() -> ExitCode {
    match measured() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("memtable: {error}");
            ExitCode::FAILURE
        }
    }
}
