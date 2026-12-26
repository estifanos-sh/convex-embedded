//! docs/spec/storage/outbox.md, Kept, Restored, Renames, Compact

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rustc_hash::FxHashSet;
use value::{Object, Value};

use storage::StorageError;
use storage::driver::{Driver, engine};
use storage::guarded::Guarded;
use storage::outbox::{COPY, Filed, Frame, Keep, Outbox, names};

const LOG: usize = 4;
const TABLE: &str = "drafts";
const ROWS: usize = 160 * 1024;
const FILE: usize = 128 * 1024;
const ARGS: usize = 16 * 1024;
const LONG: usize = 128 * 1024;
const SEEDS: u64 = 6;

enum Op {
    Write {
        file: usize,
        at: u64,
        bytes: Vec<u8>,
    },
    Truncate {
        file: usize,
        size: u64,
    },
    Order {
        file: usize,
    },
    Sync {
        file: usize,
    },
}

#[derive(Default)]
struct Tape {
    ops: Guarded<Vec<Op>>,
    count: AtomicUsize,
    from: AtomicUsize,
    to: AtomicUsize,
    follow: AtomicBool,
    log_fails: AtomicBool,
    ends: AtomicUsize,
}

impl Tape {
    fn new() -> Arc<Self> {
        let tape = Arc::new(Self::default());
        tape.ends.store(usize::MAX, Ordering::Relaxed);
        tape
    }

    fn ended(&self) -> bool {
        self.ops.lock().len() >= self.ends.load(Ordering::Relaxed)
    }

    fn fails(&self) -> bool {
        let at = self.count.fetch_add(1, Ordering::Relaxed);
        let fails =
            (self.from.load(Ordering::Relaxed)..self.to.load(Ordering::Relaxed)).contains(&at);
        if fails && self.follow.load(Ordering::Relaxed) {
            self.log_fails.store(true, Ordering::Relaxed);
        }
        fails
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed() -> lsm::Error {
    lsm::Error::Full {
        file: "outbox".to_owned(),
        detail: "no space left on device".to_owned(),
    }
}

struct Taped {
    file: Arc<dyn lsm::File>,
    index: usize,
    tape: Arc<Tape>,
}

impl lsm::File for Taped {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if self.tape.ended() {
            return Err(failed());
        }
        if self.index == LOG {
            if self.tape.log_fails.swap(false, Ordering::Relaxed) {
                return Err(failed());
            }
            return self.file.write(at, bytes);
        }
        if self.tape.fails() {
            if let Some((_, landed)) = bytes.split_last() {
                self.file.write(at, landed)?;
                self.tape.ops.lock().push(Op::Write {
                    file: self.index,
                    at,
                    bytes: landed.to_vec(),
                });
            }
            return Err(failed());
        }
        self.file.write(at, bytes)?;
        self.tape.ops.lock().push(Op::Write {
            file: self.index,
            at,
            bytes: bytes.to_vec(),
        });
        Ok(())
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        if self.tape.ended() || self.index != LOG && self.tape.fails() {
            return Err(failed());
        }
        self.file.sync()?;
        self.tape.ops.lock().push(Op::Sync { file: self.index });
        Ok(())
    }

    fn order(&self) -> Result<(), lsm::Error> {
        if self.tape.ended() || self.index != LOG && self.tape.fails() {
            return Err(failed());
        }
        self.file.order()?;
        self.tape.ops.lock().push(Op::Order { file: self.index });
        Ok(())
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        if self.tape.ended() {
            return Err(failed());
        }
        if self.index != LOG {
            if self.tape.fails() {
                return Err(failed());
            }
            self.tape.ops.lock().push(Op::Truncate {
                file: self.index,
                size,
            });
        }
        self.file.truncate(size)
    }
}

struct TapedIo {
    io: lsm::MemoryIo,
    tape: Arc<Tape>,
}

impl lsm::Io for TapedIo {
    fn open(&self, name: &str) -> Result<Arc<dyn lsm::File>, lsm::Error> {
        Ok(Arc::new(Taped {
            file: lsm::Io::open(&self.io, name)?,
            index: LOG,
            tape: Arc::clone(&self.tape),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), lsm::Error> {
        self.io.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, lsm::Error> {
        self.io.has(name)
    }

    fn names(&self) -> Result<Vec<String>, lsm::Error> {
        self.io.names()
    }
}

#[derive(Clone)]
enum Mark {
    Kept(Vec<String>),
    Restored(Vec<String>),
    Shelved(Vec<String>),
    Bound(String),
    Called(String),
    Settled(String),
    Refused(String),
}

struct Play {
    driver: Driver,
    memory: lsm::MemoryIo,
    tape: Arc<Tape>,
    marks: Vec<(usize, Mark)>,
    rows: usize,
    at: usize,
    live: Vec<String>,
}

fn row_id(prefix: &str, at: usize) -> String {
    format!("{prefix}{at:06}")
}

impl Play {
    fn mark(&mut self, mark: Mark) {
        let at = self.tape.ops.lock().len();
        self.marks.push((at, mark));
    }

    fn commit(&self, frames: Vec<Frame>) -> Result<(), StorageError> {
        self.driver.begin()?;
        if let Some(txn) = self.driver.open.lock().txn() {
            txn.write(b"key", vec![1]);
        }
        for frame in frames {
            self.driver.outbox_stage(frame)?;
        }
        self.driver.commit()
    }

    fn keep(&mut self, identity: &str, prefix: &str, named: &str, file: bool) {
        if self.driver.ended() {
            return;
        }
        let size = ROWS / self.rows;
        let rows: Vec<(String, Object)> = (0..self.rows)
            .map(|at| {
                let mut fields = Object::new();
                fields.insert("ref", Value::String(named.to_owned()));
                fields.insert("body", Value::String("x".repeat(size)));
                (row_id(prefix, at), fields)
            })
            .collect();
        let mut ids: Vec<String> = rows.iter().map(|(id, _)| id.clone()).collect();
        let driver = &self.driver;
        let kept = driver.outbox_keeping(&mut || {
            driver.outbox_keep(&mut |outbox| outbox.keep_rows(identity, TABLE, &rows))?;
            if !file {
                return Ok(rows.len());
            }
            let id = format!("{prefix}file");
            let filed = Filed {
                id: &id,
                content_type: None,
                url: None,
                created: 0,
                size: FILE as u64,
            };
            driver.outbox_keep(&mut |outbox| {
                let mut chunk = 0;
                outbox.keep_file(identity, &filed, &mut |into| {
                    chunk += 1;
                    if chunk > 2 {
                        return Ok(false);
                    }
                    into.resize(into.len() + FILE / 2, 7);
                    Ok(true)
                })
            })?;
            Ok(rows.len() + 1)
        });
        if kept.is_err() {
            return;
        }
        if file {
            ids.push(format!("{prefix}file"));
        }
        self.mark(Mark::Kept(ids));
    }

    fn restore(&mut self, identity: &str, even: bool) {
        if self.driver.ended() {
            return;
        }
        let mut ids = Vec::new();
        let mut from = 0;
        let restored = (|| {
            self.driver.outbox_land()?;
            let Some((mut items, _, pinned)) = self.driver.outbox_open(identity)? else {
                return Ok(());
            };
            let (mut extents, mut read, mut index) = (Vec::new(), Vec::new(), 0);
            while let Some(keep) = items.next()? {
                let id = match keep {
                    Keep::Row { id, .. }
                    | Keep::File { id, .. }
                    | Keep::Pair { from: id, .. }
                    | Keep::Gone { id, .. }
                    | Keep::Rejected { id, .. }
                    | Keep::Retracted { id }
                    | Keep::Job { id, .. }
                    | Keep::Framed { id, .. }
                    | Keep::Pushed { id, .. } => id,
                    Keep::Keyring { .. } => continue,
                };
                index += 1;
                if even && index % 2 == 1 {
                    continue;
                }
                extents.push(items.done()?);
                read.push(id);
            }
            if !extents.is_empty() {
                self.commit(Vec::new())?;
            }
            from = self.tape.ops.lock().len();
            ids = read;
            self.driver.outbox_shelve(&pinned, identity, &extents)
        })();
        let synced = self.tape.ops.lock()[from..]
            .iter()
            .position(|op| matches!(op, Op::Sync { file } if *file < 2));
        if let (false, Some(synced)) = (ids.is_empty(), synced) {
            self.marks
                .push((from + synced + 1, Mark::Restored(ids.clone())));
            if restored.is_ok() {
                self.mark(Mark::Shelved(ids));
            }
        }
    }

    fn call(&mut self, identity: &str, size: usize) -> Option<String> {
        self.at += 1;
        let id = format!("call{}", self.at);
        let call = Frame::call(
            id.clone(),
            identity.to_owned(),
            "probe:write",
            &super::outbox::probe_args(&[("body", &"y".repeat(size))]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        );
        if self.commit(vec![call]).is_ok() {
            return Some(id);
        }
        if !self.driver.ended() {
            self.mark(Mark::Refused(id));
        }
        None
    }

    fn stay(&mut self, identity: &str) {
        if self.driver.ended() {
            return;
        }
        let Some(id) = self.call(identity, LONG) else {
            return;
        };
        if self.driver.fence(false).is_ok() {
            self.mark(Mark::Called(id.clone()));
        }
        self.live.push(id);
    }

    fn settle(&mut self) {
        let live = std::mem::take(&mut self.live);
        if self.driver.ended() || live.is_empty() {
            return;
        }
        for id in &live {
            self.mark(Mark::Settled(id.clone()));
        }
        #[expect(
            clippy::unused_result_ok,
            reason = "a commit that fails ends the driver, which the next step reads"
        )]
        self.commit(live.into_iter().map(Frame::Settled).collect())
            .ok();
    }

    fn due(&mut self, identity: &str) {
        for _ in 0..64 {
            if self.driver.ended() || self.driver.outbox_read(&mut |outbox| outbox.due()) {
                return;
            }
            let Some(id) = self.call(identity, ARGS) else {
                return;
            };
            self.mark(Mark::Settled(id.clone()));
            #[expect(
                clippy::unused_result_ok,
                reason = "a commit that fails ends the driver, which the next step reads"
            )]
            self.commit(vec![Frame::Settled(id)]).ok();
        }
    }

    /// docs/spec/storage/outbox.md, Compact: the compaction that writes over the file of calls the
    /// last one left behind, and the fence after it.
    fn compacted(&mut self) {
        let epoch = |driver: &Driver| driver.outbox_read(&mut |outbox| outbox.epoch);
        let from = epoch(&self.driver);
        for _ in 0..64 {
            if self.driver.ended() || epoch(&self.driver) != from {
                break;
            }
            let Some(id) = self.call("d", ARGS) else {
                return;
            };
            if self.commit(vec![Frame::Settled(id)]).is_err() || self.driver.fence(false).is_err() {
                return;
            }
        }
        #[expect(
            clippy::unused_result_ok,
            reason = "a fence that fails ends the driver, whose files the tally reads as they lie"
        )]
        self.driver.fence(false).ok();
    }

    fn churn(&mut self, identity: &str, rounds: usize, from: &str, to: &str) {
        for round in 0..rounds {
            if self.driver.ended() {
                return;
            }
            let size = if round % 8 == 7 { LONG } else { ARGS };
            let Some(id) = self.call(identity, size) else {
                continue;
            };
            self.mark(Mark::Settled(id.clone()));
            let mut frames = Vec::new();
            if round == 0 {
                frames.push(Frame::Bound {
                    identity: identity.to_owned(),
                    pairs: vec![(from.to_owned(), to.to_owned())],
                });
            }
            frames.push(Frame::Settled(id));
            let bound = self.commit(frames).is_ok() && round == 0;
            if bound && self.driver.fence(false).is_ok() {
                self.mark(Mark::Bound(from.to_owned()));
            }
        }
    }

    fn script(&mut self) {
        self.keep("a", "a", "minted-a", true);
        self.keep("b", "b", "minted-b", true);
        self.stay("a");
        self.churn("a", 48, "minted-a", "hosted-a");
        self.restore("a", true);
        self.churn("a", 48, "hosted-a", "hosted-a2");
        self.keep("a", "c", "hosted-a2", false);
        self.restore("a", false);
        self.churn("a", 2, "hosted-a2", "hosted-a3");
        self.keep("d", "d", "minted-d", false);
        self.restore("b", false);
        self.settle();
        self.due("d");
        self.restore("d", false);
    }

    fn after(&mut self) {
        if self.driver.ended() || self.driver.fence(false).is_err() {
            return;
        }
        self.keep("e", "e", "minted-e", false);
        self.restore("a", false);
        self.restore("b", false);
        self.restore("d", false);
        self.churn("e", 2, "minted-e", "hosted-e");
        self.restore("e", true);
        self.due("e");
        self.restore("e", false);
    }

    fn reborn(&mut self) -> Result<(), StorageError> {
        self.driver = start(&self.memory, &self.tape)?;
        self.after();
        Ok(())
    }
}

fn start(memory: &lsm::MemoryIo, tape: &Arc<Tape>) -> Result<Driver, StorageError> {
    let mut files: Vec<Arc<dyn lsm::File>> = Vec::with_capacity(4);
    for (index, name) in names("cuts").iter().enumerate() {
        files.push(Arc::new(Taped {
            file: lsm::Io::open(memory, name).map_err(engine)?,
            index,
            tape: Arc::clone(tape),
        }));
    }
    let io: Arc<dyn lsm::Io> = Arc::new(TapedIo {
        io: lsm::MemoryIo::new(),
        tape: Arc::clone(tape),
    });
    let driver = Driver::named(
        &io,
        "cuts",
        Outbox::open(Driver::four(files)?, super::outbox::keyed())?,
        &lsm::bench_key(),
    )?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn() {
        txn.write(b"setup", vec![1]);
    }
    driver.commit()?;
    Ok(driver)
}

fn play(
    rows: usize,
    from: usize,
    to: usize,
    follow: bool,
    ends: usize,
) -> Result<Play, StorageError> {
    let tape = Tape::new();
    tape.follow.store(follow, Ordering::Relaxed);
    let memory = lsm::MemoryIo::new();
    let driver = start(&memory, &tape)?;
    tape.count.store(0, Ordering::Relaxed);
    tape.from.store(from, Ordering::Relaxed);
    tape.to.store(to, Ordering::Relaxed);
    tape.ends.store(ends, Ordering::Relaxed);
    let mut played = Play {
        driver,
        memory,
        tape,
        marks: Vec::new(),
        rows,
        at: 0,
        live: Vec::new(),
    };
    played.script();
    Ok(played)
}

fn after_cut(
    rows: usize,
    images: &[Vec<u8>; 4],
    marks: Vec<(usize, Mark)>,
    at: usize,
) -> Result<Play, StorageError> {
    let tape = Tape::new();
    let memory = lsm::MemoryIo::new();
    for (image, name) in images.iter().zip(names("cuts")) {
        lsm::Io::open(&memory, &name)
            .and_then(|file| file.write(0, image))
            .map_err(engine)?;
    }
    let driver = start(&memory, &tape)?;
    let mut played = Play {
        driver,
        memory,
        tape,
        marks,
        rows,
        at,
        live: Vec::new(),
    };
    played.after();
    Ok(played)
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn landed(ops: &[Op], seed: u64) -> Vec<u8> {
    let mut durable = vec![false; ops.len()];
    let mut ordered = [None; 5];
    for (at, op) in ops.iter().enumerate() {
        match op {
            Op::Order { file } => ordered[*file] = Some(at),
            Op::Sync { file } => {
                for (before, fate) in durable.iter_mut().enumerate().take(at) {
                    let (Op::Write { file: of, .. } | Op::Truncate { file: of, .. }) = &ops[before]
                    else {
                        continue;
                    };
                    if of == file || ordered[*of].is_some_and(|order| before < order) {
                        *fate = true;
                    }
                }
            }
            _ => {}
        }
    }
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut lost = [false; 5];
    let mut broken = false;
    ops.iter()
        .zip(&durable)
        .map(|(op, &durable)| match op {
            Op::Order { file } => {
                broken |= lost[*file];
                0
            }
            Op::Sync { .. } => 0,
            Op::Write { file, .. } | Op::Truncate { file, .. } => {
                if durable {
                    return 2;
                }
                let fate = match (broken, seed) {
                    (true, _) | (_, 0) => 0,
                    (_, 1) => 2,
                    _ => match random.next() % 4 {
                        0 => 0,
                        1 => 1,
                        _ => 2,
                    },
                };
                lost[*file] |= fate < 2;
                fate
            }
        })
        .collect()
}

fn image(base: &[Vec<u8>; 4], ops: &[Op], fates: &[u8]) -> [Vec<u8>; 4] {
    let mut images = base.clone();
    for (op, &fate) in ops.iter().zip(fates) {
        match op {
            Op::Write { file, at, bytes } if fate > 0 && *file < LOG => {
                let bytes = if fate == 1 {
                    &bytes[..bytes.len() / 2]
                } else {
                    &bytes[..]
                };
                let at = usize::try_from(*at).unwrap_or(usize::MAX);
                let end = at + bytes.len();
                if images[*file].len() < end {
                    images[*file].resize(end, 0);
                }
                images[*file][at..end].copy_from_slice(bytes);
            }
            Op::Truncate { file, size } if fate > 0 => {
                images[*file].truncate(usize::try_from(*size).unwrap_or(usize::MAX));
            }
            _ => {}
        }
    }
    images
}

#[derive(Default)]
pub struct Cuts {
    pub taken: u64,
    pub lost: u64,
    pub twice: u64,
    pub unreadable: u64,
    pub stale: u64,
    pub left: u64,
    pub compacted: u64,
    pub moved: u64,
    pub calls: u64,
    pub refused: u64,
    pub second: u64,
    pub damaged: u64,
    pub damaged_refused: u64,
    pub damaged_lost: u64,
    pub damaged_items: u64,
    pub copy: u64,
    pub copy_refused: u64,
    pub copy_lost: u64,
    pub copy_items: u64,
    pub copy_twice: u64,
    items_damaged: u64,
}

fn check(images: &[Vec<u8>; 4], marks: &[(usize, Mark)], at: usize, tally: &mut Cuts) {
    tally.taken += 1;
    if verify(images, marks, at, tally).is_err() {
        tally.unreadable += 1;
    }
    tally.unreadable += std::mem::take(&mut tally.items_damaged);
}

fn damaged(images: &[Vec<u8>; 4], marks: &[(usize, Mark)], at: usize, tally: &mut Cuts) {
    let flip = |rotted: &mut [Vec<u8>; 4], file: usize, at: usize| {
        if let Some(byte) = rotted[file].get_mut(at) {
            *byte ^= 0x40;
        }
    };
    for (files, copies) in [
        (&[0][..], &[0][..]),
        (&[1], &[COPY]),
        (&[0], &[COPY]),
        (&[0, 1], &[0]),
    ] {
        let mut rotted = images.clone();
        for &file in files {
            for &copy in copies {
                flip(&mut rotted, file, copy + 20);
            }
        }
        let mut seen = Cuts::default();
        tally.copy += 1;
        tally.copy_refused += u64::from(verify(&rotted, marks, at, &mut seen).is_err());
        tally.copy_lost += seen.lost;
        tally.copy_items += seen.items_damaged;
        tally.copy_twice += seen.twice;
    }
    for files in [&[0][..], &[1], &[0, 1]] {
        let mut rotted = images.clone();
        for &file in files {
            flip(&mut rotted, file, 20);
            flip(&mut rotted, file, COPY + 20);
        }
        let mut seen = Cuts::default();
        tally.damaged += 1;
        tally.damaged_refused += u64::from(verify(&rotted, marks, at, &mut seen).is_err());
        tally.damaged_lost += seen.lost;
        tally.damaged_items += seen.items_damaged;
    }
}

fn verify(
    images: &[Vec<u8>; 4],
    marks: &[(usize, Mark)],
    at: usize,
    tally: &mut Cuts,
) -> Result<(), StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut files: Vec<Arc<dyn lsm::File>> = Vec::with_capacity(4);
    for (image, name) in images.iter().zip(names("checked")) {
        let file = lsm::Io::open(&memory, &name).map_err(engine)?;
        file.write(0, image).map_err(engine)?;
        files.push(file);
    }
    let mut outbox = Outbox::open(Driver::four(files)?, super::outbox::keyed())?;
    let (mut kept, mut restored, mut shelved, mut bound) = (
        FxHashSet::default(),
        FxHashSet::default(),
        FxHashSet::default(),
        FxHashSet::default(),
    );
    let (mut called, mut settling, mut refused) = (
        FxHashSet::default(),
        FxHashSet::default(),
        FxHashSet::default(),
    );
    for (_, mark) in marks.iter().filter(|(when, _)| *when <= at) {
        match mark {
            Mark::Kept(ids) => kept.extend(ids.iter().map(String::as_str)),
            Mark::Restored(ids) => restored.extend(ids.iter().map(String::as_str)),
            Mark::Shelved(ids) => shelved.extend(ids.iter().map(String::as_str)),
            Mark::Bound(from) => {
                bound.insert(from.as_str());
            }
            Mark::Called(id) => {
                called.insert(id.as_str());
            }
            Mark::Settled(id) => {
                settling.insert(id.as_str());
            }
            Mark::Refused(id) => {
                refused.insert(id.as_str());
            }
        }
    }
    tally.calls += called
        .iter()
        .filter(|id| !settling.contains(*id) && !outbox.holds(id).unwrap_or(false))
        .count() as u64;
    tally.refused += refused
        .iter()
        .filter(|id| outbox.holds(id).unwrap_or(false))
        .count() as u64;
    let mut named = FxHashSet::default();
    for identity in ["a", "b", "d", "e"] {
        let Some(mut items) = outbox.items(identity) else {
            continue;
        };
        while let Some(keep) = items.next()? {
            match keep {
                Keep::Row { id, mut value, .. } => {
                    outbox.rename(identity, &mut value);
                    if let Value::Object(fields) = &value
                        && let Some(Value::String(named)) = fields.get("ref")
                    {
                        tally.stale += u64::from(bound.contains(named.as_str()));
                    }
                    named.insert(id);
                }
                Keep::Pair { from, .. } => {
                    named.insert(from);
                }
                Keep::File { id, size, .. } => {
                    let mut read = 0;
                    while let Some(chunk) = items.chunk()? {
                        read += chunk.len() as u64;
                    }
                    if read != size {
                        tally.unreadable += 1;
                    }
                    named.insert(id);
                }
                Keep::Rejected { id, .. } | Keep::Job { id, .. } => {
                    named.insert(id);
                }
                Keep::Gone { .. }
                | Keep::Retracted { .. }
                | Keep::Framed { .. }
                | Keep::Pushed { .. }
                | Keep::Keyring { .. } => {}
            }
        }
        tally.items_damaged += items.damaged() as u64;
    }
    tally.lost += kept
        .iter()
        .filter(|id| !restored.contains(*id) && !named.contains(**id))
        .count() as u64;
    tally.twice += shelved.iter().filter(|id| named.contains(**id)).count() as u64;
    Ok(())
}

fn turning(ops: &[Op]) -> Vec<usize> {
    let mut turns: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| match op {
            Op::Sync { file } | Op::Order { file } => *file < LOG,
            Op::Write { file, at, .. } => *file < 2 && (*at == 0 || *at == COPY as u64),
            Op::Truncate { file, .. } => *file >= 2,
        })
        .flat_map(|(at, _)| [at, at + 1])
        .collect();
    turns.sort_unstable();
    turns.dedup();
    turns
}

fn second_cuts(
    ops: &[Op],
    from: usize,
    base: &[Vec<u8>; 4],
    marks: &[(usize, Mark)],
    tally: &mut Cuts,
) {
    let mut cuts: Vec<usize> = turning(&ops[from..])
        .into_iter()
        .map(|at| at + from)
        .collect();
    cuts.push(ops.len());
    let mut verified = FxHashSet::default();
    for at in cuts {
        let marked = marks.iter().filter(|(when, _)| *when <= at).count();
        for seed in 0..SEEDS {
            let fates = landed(&ops[..at], seed);
            let cut = (image(base, &ops[..at], &fates), marked);
            tally.second += 1;
            if verified.contains(&cut) {
                continue;
            }
            check(&cut.0, marks, at, tally);
            damaged(&cut.0, marks, at, tally);
            verified.insert(cut);
        }
    }
}

pub fn cuts(rows: usize) -> Result<Cuts, StorageError> {
    let mut tally = Cuts::default();
    let empty: [Vec<u8>; 4] = Default::default();
    let mut whole = play(rows, 0, 0, false, usize::MAX)?;
    let turns;
    {
        let ops = whole.tape.ops.lock();
        for at in 0..=ops.len() {
            for seed in 0..SEEDS {
                let fates = landed(&ops[..at], seed);
                check(
                    &image(&empty, &ops[..at], &fates),
                    &whole.marks,
                    at,
                    &mut tally,
                );
            }
        }
        for op in ops.iter() {
            if let Op::Write { file, bytes, .. } = op {
                match file {
                    1 => tally.compacted += bytes.len() as u64,
                    3 => tally.moved += bytes.len() as u64,
                    _ => {}
                }
            }
        }
        turns = turning(&ops);
    }
    let count = whole.tape.count.load(Ordering::Relaxed);
    for from in 0..count {
        for (to, follow) in [(from + 1, false), (usize::MAX, false), (from + 1, true)] {
            let failing = play(rows, from, to, follow, usize::MAX)?;
            let ops = failing.tape.ops.lock();
            for seed in 0..2 {
                let fates = landed(&ops, seed);
                check(
                    &image(&empty, &ops, &fates),
                    &failing.marks,
                    ops.len(),
                    &mut tally,
                );
            }
        }
    }
    for &ends in &turns {
        let mut ended = play(rows, 0, 0, false, ends)?;
        let marks: Vec<(usize, Mark)> = ended
            .marks
            .iter()
            .map(|(_, mark)| (0, mark.clone()))
            .collect();
        ended.tape.ends.store(usize::MAX, Ordering::Relaxed);
        ended.reborn()?;
        let ops = ended.tape.ops.lock();
        second_cuts(&ops, ends, &empty, &ended.marks, &mut tally);
        for seed in [0, 2] {
            let cut = image(&empty, &ops[..ends], &landed(&ops[..ends], seed));
            let settled = after_cut(rows, &cut, marks.clone(), ended.at)?;
            let again = settled.tape.ops.lock();
            second_cuts(&again, 0, &cut, &settled.marks, &mut tally);
        }
    }
    whole.compacted();
    let ops = whole.tape.ops.lock();
    let images = image(&empty, &ops, &landed(&ops, 1));
    tally.left = (images[2].len() + images[3].len()) as u64;
    Ok(tally)
}
