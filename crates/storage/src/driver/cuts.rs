//! docs/spec/storage/outbox.md, Kept, Restored, Renames, Compact, on the driver's own paths.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use rustc_hash::FxHashSet;
use value::{Object, Value};

use super::Driver;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::engine;
use crate::outbox::{names, Filed, Frame, Keep, Outbox};

const LOG: usize = 4;
const TABLE: &str = "drafts";
const ROWS: usize = 160 * 1024;
const FILE: usize = 128 * 1024;
const ARGS: usize = 16 * 1024;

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
}

impl Tape {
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
#[inline(never)]
fn failed() -> lsm::Error {
    lsm::Error::Io {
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
        if self.index != LOG && self.tape.fails() {
            return Err(failed());
        }
        self.file.sync()?;
        self.tape.ops.lock().push(Op::Sync { file: self.index });
        Ok(())
    }

    fn order(&self) -> Result<(), lsm::Error> {
        if self.index != LOG && self.tape.fails() {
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

enum Mark {
    Kept(Vec<String>),
    Restored(Vec<String>),
    Shelved(Vec<String>),
    Bound(String),
}

struct Play {
    driver: Driver,
    tape: Arc<Tape>,
    marks: Vec<(usize, Mark)>,
    rows: usize,
    at: usize,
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
        if let Some(txn) = self.driver.open.lock().txn.as_mut() {
            txn.write(b"key".to_vec(), vec![1]);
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
        let kept = driver
            .outbox_keep(&mut |outbox| outbox.keep_begin())
            .and_then(|()| {
                driver.outbox_keep(&mut |outbox| outbox.keep_rows(identity, TABLE, &rows))
            })
            .and_then(|()| {
                if !file {
                    return Ok(());
                }
                let id = format!("{prefix}file");
                let filed = Filed {
                    id: &id,
                    content_type: None,
                    source: None,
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
                })
            })
            .and_then(|()| driver.outbox_keep(&mut |outbox| outbox.keep_end()))
            .and_then(|()| driver.fence(false));
        if kept.is_err() {
            driver.outbox_unkeep().ok();
            return;
        }
        if file {
            ids.push(format!("{prefix}file"));
        }
        self.mark(Mark::Kept(ids));
    }

    fn restore(&mut self, identity: &str, even: bool) {
        if self.driver.ended() || self.driver.outbox_land().is_err() {
            return;
        }
        let Some(mut items) = self
            .driver
            .outbox_read(&mut |outbox| outbox.items(identity))
        else {
            return;
        };
        let (mut held, mut ids) = (Vec::new(), Vec::new());
        let mut index = 0;
        while let Ok(Some(keep)) = items.next() {
            let id = match keep {
                Keep::Row { id, .. } | Keep::File { id, .. } => id,
            };
            index += 1;
            if even && index % 2 == 1 {
                continue;
            }
            let Ok(extent) = items.done() else {
                break;
            };
            held.push(extent);
            ids.push(id);
        }
        if held.is_empty() || self.commit(Vec::new()).is_err() || self.driver.fence(false).is_err()
        {
            return;
        }
        self.mark(Mark::Restored(ids.clone()));
        if self.driver.outbox_shelve(identity, &held).is_ok() {
            self.mark(Mark::Shelved(ids));
        }
    }

    fn churn(&mut self, identity: &str, rounds: usize, from: &str, to: &str) {
        let args = format!("{{\"body\":\"{}\"}}", "y".repeat(ARGS));
        for round in 0..rounds {
            if self.driver.ended() {
                return;
            }
            self.at += 1;
            let id = format!("call{}", self.at);
            let call = Frame::Call {
                id: id.clone(),
                identity: identity.to_owned(),
                path: "probe:write".to_owned(),
                args: args.clone(),
                inserts: Vec::new(),
                images: Vec::new(),
            };
            if self.commit(vec![call]).is_err() {
                continue;
            }
            let mut frames = Vec::new();
            if round == 0 {
                frames.push(Frame::Bound {
                    identity: identity.to_owned(),
                    pairs: vec![(from.to_owned(), to.to_owned())],
                });
            }
            frames.push(Frame::Settled(vec![id]));
            let bound = self.commit(frames).is_ok() && round == 0;
            if bound && self.driver.fence(false).is_ok() {
                self.mark(Mark::Bound(from.to_owned()));
            }
        }
    }

    fn script(&mut self) {
        self.keep("a", "a", "minted-a", true);
        self.keep("b", "b", "minted-b", true);
        self.churn("a", 48, "minted-a", "hosted-a");
        self.restore("a", true);
        self.churn("a", 48, "hosted-a", "hosted-a2");
        self.keep("a", "c", "hosted-a2", false);
        self.restore("a", false);
        self.churn("a", 2, "hosted-a2", "hosted-a3");
        self.keep("d", "d", "minted-d", false);
        self.restore("b", false);
        self.restore("d", false);
    }
}

fn play(rows: usize, from: usize, to: usize, follow: bool) -> Result<Play, StorageError> {
    let tape = Arc::new(Tape::default());
    tape.follow.store(follow, Ordering::Relaxed);
    let memory = lsm::MemoryIo::new();
    let names = names("cuts");
    let mut files: Vec<Arc<dyn lsm::File>> = Vec::with_capacity(4);
    for (index, name) in names.iter().enumerate() {
        files.push(Arc::new(Taped {
            file: lsm::Io::open(&memory, name).map_err(engine)?,
            index,
            tape: Arc::clone(&tape),
        }));
    }
    let io: Arc<dyn lsm::Io> = Arc::new(TapedIo {
        io: lsm::MemoryIo::new(),
        tape: Arc::clone(&tape),
    });
    let driver = Driver::named(&io, "cuts", Outbox::open(Driver::four(files)?)?)?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn.as_mut() {
        txn.write(b"setup".to_vec(), vec![1]);
    }
    driver.commit()?;
    tape.count.store(0, Ordering::Relaxed);
    tape.from.store(from, Ordering::Relaxed);
    tape.to.store(to, Ordering::Relaxed);
    let mut played = Play {
        driver,
        tape,
        marks: Vec::new(),
        rows,
        at: 0,
    };
    played.script();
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

fn image(ops: &[Op], fates: &[u8]) -> [Vec<u8>; 4] {
    let mut images: [Vec<u8>; 4] = Default::default();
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
    pub cuts: u64,
    pub lost: u64,
    pub twice: u64,
    pub unreadable: u64,
    pub stale: u64,
    pub left: u64,
    pub compacted: u64,
    pub moved: u64,
}

fn check(images: &[Vec<u8>; 4], marks: &[(usize, Mark)], at: usize, tally: &mut Cuts) {
    tally.cuts += 1;
    if verify(images, marks, at, tally).is_err() {
        tally.unreadable += 1;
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
    let outbox = Outbox::open(Driver::four(files)?)?;
    let (mut kept, mut restored, mut shelved, mut bound) = (
        FxHashSet::default(),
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
        }
    }
    let mut named = FxHashSet::default();
    for identity in ["a", "b", "d"] {
        let Some(mut items) = outbox.items(identity) else {
            continue;
        };
        while let Some(keep) = items.next()? {
            match keep {
                Keep::Row { id, mut value, .. } => {
                    outbox.rename(&mut value);
                    if let Value::Object(fields) = &value {
                        if let Some(Value::String(named)) = fields.get("ref") {
                            tally.stale += u64::from(bound.contains(named.as_str()));
                        }
                    }
                    named.insert(id);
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
            }
        }
    }
    tally.lost += kept
        .iter()
        .filter(|id| !restored.contains(*id) && !named.contains(**id))
        .count() as u64;
    tally.twice += shelved.iter().filter(|id| named.contains(**id)).count() as u64;
    Ok(())
}

pub fn cuts(rows: usize) -> Result<Cuts, StorageError> {
    let mut tally = Cuts::default();
    let whole = play(rows, 0, 0, false)?;
    {
        let ops = whole.tape.ops.lock();
        for at in 0..=ops.len() {
            for seed in 0..6 {
                let fates = landed(&ops[..at], seed);
                check(&image(&ops[..at], &fates), &whole.marks, at, &mut tally);
            }
        }
        let images = image(&ops, &landed(&ops, 1));
        tally.left = (images[2].len() + images[3].len()) as u64;
        for op in ops.iter() {
            if let Op::Write { file, bytes, .. } = op {
                match file {
                    1 => tally.compacted += bytes.len() as u64,
                    3 => tally.moved += bytes.len() as u64,
                    _ => {}
                }
            }
        }
    }
    let count = whole.tape.count.load(Ordering::Relaxed);
    for from in 0..count {
        for (to, follow) in [(from + 1, false), (usize::MAX, false), (from + 1, true)] {
            let failing = play(rows, from, to, follow)?;
            let ops = failing.tape.ops.lock();
            for seed in 0..2 {
                let fates = landed(&ops, seed);
                check(&image(&ops, &fates), &failing.marks, ops.len(), &mut tally);
            }
        }
    }
    Ok(tally)
}
