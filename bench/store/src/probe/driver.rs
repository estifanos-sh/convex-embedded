//! docs/spec/storage/outbox.md: the driver's probes, over its counters hooks.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use storage::StorageError;
use storage::driver::{Driver, Life, engine};
use storage::outbox::{Frame, Outbox};

pub fn fenced(ordered: bool) -> Result<(u64, u64), StorageError> {
    let path = ":memory:fenced";
    let driver = Driver::open(path, &lsm::bench_key())?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn() {
        txn.write(b"fenced", vec![1]);
    }
    driver.outbox_stage(Frame::call(
        "fenced".to_owned(),
        "probe".to_owned(),
        "probe:write",
        &value::Value::Object(value::Object::new()),
        &[],
        &[],
        None,
        crate::probe::CLAIM,
    ))?;
    driver.commit()?;
    let before = storage::FILES.read();
    driver.fence(ordered)?;
    let after = storage::FILES.read();
    Ok(before
        .iter()
        .zip(after)
        .fold((0, 0), |(syncs, orders), (before, after)| {
            let done = after.since(*before);
            (syncs + done.syncs, orders + done.orders)
        }))
}

/// docs/spec/storage/maintenance.md, Fenced
pub fn drained(n: usize) -> Result<(u64, u64), StorageError> {
    let path = ":memory:drained";
    let driver = Driver::open(path, &lsm::bench_key())?;
    let at = lsm::counted::Class::ALL
        .iter()
        .position(|class| *class == lsm::counted::Class::Outbox)
        .unwrap_or(0);
    let orders = || storage::FILES.read()[at].orders;
    let commit = |key: usize, size: usize| -> Result<(), StorageError> {
        driver.begin_setup()?;
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(format!("drained{key:08}").as_bytes(), vec![7; size]);
        }
        driver.commit()
    };
    commit(0, 1)?;
    driver.fence_ask()?;
    let fence = driver
        .fence_hand()
        .ok_or_else(|| StorageError::Invariant("the probe's fence was not handed".to_owned()))?;
    let size = usize::try_from(2 * lsm::Options::default().backlog).unwrap_or(usize::MAX) / n;
    let before = orders();
    for key in 1..=n {
        commit(key, size)?;
    }
    let out = orders() - before;
    fence.sync();
    driver.fence_take()?;
    let before = orders();
    while driver.step(u64::MAX)?.1 > 0 {}
    Ok((out, orders() - before))
}

/// docs/spec/storage/maintenance.md, Unit; docs/spec/storage/durability.md, Asked: calls staged
/// and settled with no fence between them until a commit makes the outbox's compaction due while
/// its bytes are unkept, then the kernel's turn after that commit: it takes the fence the commit
/// asked once the host synced it inline. Whether the compaction was due once the fence returned,
/// and whether its take said the store owes a turn.
pub fn exposed() -> Result<(bool, bool), StorageError> {
    let driver = Driver::open(":memory:exposed", &lsm::bench_key())?;
    let mut args = value::Object::new();
    args.insert("title", value::Value::String("t".repeat(1024)));
    let args = value::Value::Object(args);
    for at in 0..1_000 {
        let id = format!("exposed{at:08}");
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        driver.outbox_stage(Frame::call(
            id.clone(),
            "probe".to_owned(),
            "probe:write",
            &args,
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        ))?;
        driver.commit()?;
        driver.begin()?;
        driver.outbox_stage(Frame::Settled(id))?;
        driver.commit()?;
        if let Some(fence) = driver.fence_hand() {
            fence.sync();
            let owes = driver.fence_take()?;
            return Ok((driver.outbox_read(&mut |outbox| outbox.due()), owes));
        }
    }
    Err(StorageError::Invariant(
        "no commit of the probe made the compaction due while unkept".to_owned(),
    ))
}

/// docs/spec/storage/maintenance.md, Fenced; docs/spec/storage/segments.md, Clear
pub fn cleared(n: usize) -> Result<(u64, u64), StorageError> {
    let driver = Driver::open(":memory:cleared", &lsm::bench_key())?;
    let size = usize::try_from(lsm::Options::default().backlog).unwrap_or(usize::MAX) / n;
    let commit = |key: usize, value: Option<usize>| -> Result<(), StorageError> {
        driver.begin_setup()?;
        if let Some(txn) = driver.open.lock().txn() {
            let key = format!("cleared{key:08}");
            match value {
                Some(size) => txn.write(key.as_bytes(), vec![7; size]),
                None => txn.delete(key.as_bytes()),
            }
        }
        driver.commit()
    };
    for key in 0..2 * n {
        commit(key, Some(size))?;
    }
    while driver.step(u64::MAX)?.1 > 0 {}
    for key in 0..2 * n {
        commit(key, None)?;
    }
    driver.fence_ask()?;
    let fence = driver
        .fence_hand()
        .ok_or_else(|| StorageError::Invariant("the probe's fence was not handed".to_owned()))?;
    for key in 2 * n..4 * n {
        commit(key, Some(size / 2))?;
    }
    let out = driver.counters().clears;
    fence.sync();
    driver.fence_take()?;
    while driver.step(u64::MAX)?.1 > 0 {}
    for key in 4 * n..6 * n {
        commit(key, Some(size / 2))?;
    }
    while driver.step(u64::MAX)?.1 > 0 {}
    Ok((out, driver.counters().planned))
}

#[derive(Clone, Copy, Default)]
pub struct Synced {
    pub syncs: u64,
    pub orders: u64,
}

#[derive(Clone, Copy, Default)]
pub struct Committed {
    pub commits: Synced,
    pub steps: Synced,
    pub fence: Synced,
}

/// docs/spec/storage/durability.md, Commit
pub fn committed(path: &str, commits: usize, full: bool) -> Result<Committed, StorageError> {
    let driver = Driver::open(path, &lsm::bench_key())?;
    driver.synchronous(full);
    let since = |before: &[lsm::counted::Tally; lsm::counted::Class::ALL.len()],
                 into: &mut Synced| {
        for (before, after) in before.iter().zip(storage::FILES.read()) {
            let done = after.since(*before);
            into.syncs += done.syncs;
            into.orders += done.orders;
        }
    };
    let mut counted = Committed::default();
    let row = vec![7; 256];
    for at in 0..commits {
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(format!("row{at:08}").into_bytes(), row.clone());
        }
        driver.outbox_stage(Frame::call(
            format!("call{at:08}"),
            "probe".to_owned(),
            "probe:write",
            &value::Value::Object(value::Object::new()),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        ))?;
        let before = storage::FILES.read();
        driver.commit()?;
        since(&before, &mut counted.commits);
        let before = storage::FILES.read();
        let due = driver.due();
        if due > 0 {
            driver.step(due)?;
        }
        since(&before, &mut counted.steps);
    }
    let before = storage::FILES.read();
    driver.fence(false)?;
    since(&before, &mut counted.fence);
    Ok(counted)
}

/// docs/spec/storage/lifecycle.yaml, Shut
pub struct Reopened {
    pub written: u64,
    pub syncs: u64,
    pub size: u64,
}

/// docs/spec/storage/lifecycle.yaml, Shut
pub fn shut(path: &str, calls: usize, closed: bool) -> Result<(), StorageError> {
    let title = value::Value::String("t".repeat(1024));
    let driver = Driver::open(path, &lsm::bench_key())?;
    for at in 0..calls.div_ceil(100) {
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        for call in at * 100..calls.min(at * 100 + 100) {
            let mut args = value::Object::new();
            args.insert("title", title.clone());
            driver.outbox_stage(Frame::call(
                format!("call{call:08}"),
                "probe".to_owned(),
                "probe:write",
                &value::Value::Object(args),
                &[],
                &[],
                None,
                crate::probe::CLAIM,
            ))?;
        }
        driver.commit()?;
    }
    driver.fence(false)?;
    while closed && !driver.close_step(true)? {}
    Ok(())
}

/// docs/spec/storage/lifecycle.yaml, Shut
pub fn reopened(path: &str) -> Result<Reopened, StorageError> {
    let before = storage::FILES.read()[lsm::counted::Class::Outbox as usize];
    let driver = Driver::open(path, &lsm::bench_key())?;
    let done = storage::FILES.read()[lsm::counted::Class::Outbox as usize].since(before);
    let size = driver.outbox.lock().log().0.size().map_err(engine)?;
    Ok(Reopened {
        written: done.bytes,
        syncs: done.syncs,
        size,
    })
}

struct Breaker {
    io: Arc<lsm::MemoryIo>,
    armed: Arc<AtomicBool>,
    growing: bool,
}

impl lsm::Io for Breaker {
    fn open(&self, name: &str) -> Result<Arc<dyn lsm::File>, lsm::Error> {
        Ok(Arc::new(FailingFile {
            file: lsm::Io::open(self.io.as_ref(), name)?,
            failing: Arc::clone(&self.armed),
            growing: self.growing,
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

struct FailingFile {
    file: Arc<dyn lsm::File>,
    failing: Arc<AtomicBool>,
    growing: bool,
}

impl lsm::File for FailingFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if self.failing.load(Ordering::Acquire) {
            if self.growing {
                if at + bytes.len() as u64 <= self.file.size()? {
                    return self.file.write(at, bytes);
                }
                if let Some((_, landed)) = bytes.split_last() {
                    self.file.write(at, landed)?;
                }
            }
            return Err(lsm::Error::Io {
                file: "log".to_owned(),
                detail: "an input/output error".to_owned(),
            });
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// docs/spec/storage/outbox.md, Order
pub fn withdrawn(calls: usize) -> Result<(usize, bool), StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let names = storage::outbox::names("withdrawn");
    let files = |io: &dyn lsm::Io| -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
        Ok([
            io.open(&names[0]).map_err(engine)?,
            io.open(&names[1]).map_err(engine)?,
            io.open(&names[2]).map_err(engine)?,
            io.open(&names[3]).map_err(engine)?,
        ])
    };
    let failing = Arc::new(AtomicBool::new(false));
    let io: Arc<dyn lsm::Io> = Arc::new(Breaker {
        io: Arc::clone(&memory),
        armed: Arc::clone(&failing),
        growing: false,
    });
    let driver = Driver::named(
        &io,
        "withdrawn",
        Outbox::open(files(io.as_ref())?, super::outbox::keyed())?,
        &lsm::bench_key(),
    )?;
    let write = |key: &str| {
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(key.as_bytes(), vec![1]);
        }
    };
    driver.begin_setup()?;
    write("setup");
    driver.commit()?;
    let ids: Vec<String> = (0..calls).map(|at| format!("call{at}")).collect();
    for id in &ids {
        driver.begin()?;
        write(id);
        driver.outbox_stage(Frame::call(
            id.clone(),
            "probe".to_owned(),
            "probe:write",
            &value::Value::Object(value::Object::new()),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        ))?;
        driver.commit()?;
    }
    failing.store(true, Ordering::Release);
    driver.begin()?;
    write("settlement");
    for id in &ids {
        driver.outbox_stage(Frame::Settled(id.clone()))?;
    }
    if driver.commit().is_ok() {
        return Err(StorageError::Invariant(
            "the probe's failing outbox took a commit".to_owned(),
        ));
    }
    let ended = driver.ended();
    drop(driver);
    let mut outbox = Outbox::open(files(memory.as_ref())?, super::outbox::keyed())?;
    let live = ids
        .iter()
        .filter(|id| outbox.holds(id).unwrap_or(false))
        .count();
    Ok((live, ended))
}

/// docs/spec/storage/outbox.md, Batch
fn noise(seed: &str, bytes: usize) -> Vec<u8> {
    let mut state = seed.bytes().fold(0x9E37_79B9_7F4A_7C15_u64, |state, byte| {
        (state ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    }) | 1;
    (0..bytes)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

pub struct Filled {
    pub lost: usize,
    pub doubled: usize,
    pub split: usize,
    pub answered: (usize, usize, usize),
    pub ended: bool,
    pub served: bool,
}

/// docs/spec/storage/outbox.md, Withdrawn
pub fn filled(calls: usize) -> Result<Filled, StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let full = Arc::new(AtomicBool::new(false));
    let open = || -> Result<Driver, StorageError> {
        let io: Arc<dyn lsm::Io> = Arc::new(Breaker {
            io: Arc::clone(&memory),
            armed: Arc::clone(&full),
            growing: true,
        });
        let names = storage::outbox::names("filled");
        let files = [
            io.open(&names[0]).map_err(engine)?,
            io.open(&names[1]).map_err(engine)?,
            io.open(&names[2]).map_err(engine)?,
            io.open(&names[3]).map_err(engine)?,
        ];
        Driver::named(
            &io,
            "filled",
            Outbox::open(files, super::outbox::keyed())?,
            &lsm::bench_key(),
        )
    };
    let commit = |driver: &Driver, id: &str, bytes: usize| -> Result<(), StorageError> {
        driver.begin()?;
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(id.as_bytes(), noise(id, bytes));
        }
        driver.outbox_stage(Frame::call(
            id.to_owned(),
            "probe".to_owned(),
            "probe:write",
            &value::Value::Object(value::Object::new()),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        ))?;
        driver.commit()
    };
    let driver = open()?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn() {
        txn.write(b"setup", vec![1]);
    }
    driver.commit()?;
    let mut answers: Vec<(String, Option<&'static str>)> = Vec::new();
    for at in 0..calls {
        let id = format!("call{at}");
        commit(&driver, &id, 1024)?;
        answers.push((id, None));
    }
    full.store(true, Ordering::Release);
    let mut answered = (0, 0, 0);
    for at in 0..64 {
        if driver.ended() {
            break;
        }
        let id = format!("late{at}");
        let code = commit(&driver, &id, 4096).err().map(|error| error.code());
        match code {
            None => answered.0 += 1,
            Some("EMBEDDED_COMMIT_INDETERMINATE") => answered.2 += 1,
            Some(_) => answered.1 += 1,
        }
        answers.push((id, code));
    }
    let ended = driver.ended();
    drop(driver);
    let served = open().is_ok();
    full.store(false, Ordering::Release);
    let driver = open()?;
    driver.begin()?;
    let (mut lost, mut doubled, mut split) = (0, 0, 0);
    for (id, code) in &answers {
        let live = driver.outbox_read(&mut |outbox| outbox.holds(id))?;
        let held = match driver.open.lock().txn() {
            Some(txn) => txn.read(id.as_bytes()).map_err(engine)?.is_some(),
            None => false,
        };
        match code {
            None => lost += usize::from(!(live && held)),
            Some("EMBEDDED_COMMIT_INDETERMINATE") => split += usize::from(live != held),
            Some(_) => doubled += usize::from(live || held),
        }
    }
    Ok(Filled {
        lost,
        doubled,
        split,
        answered,
        ended,
        served,
    })
}

/// docs/spec/storage/close.md, Settled
pub struct Unclosed {
    pub failed: Option<&'static str>,
    pub refused: Option<&'static str>,
    pub fenced: bool,
    pub closed: bool,
    pub again: bool,
}

pub fn unclosed(rows: usize) -> Result<Unclosed, StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let failing = Arc::new(AtomicBool::new(false));
    let io: Arc<dyn lsm::Io> = Arc::new(Breaker {
        io: Arc::clone(&memory),
        armed: Arc::clone(&failing),
        growing: false,
    });
    let names = storage::outbox::names("unclosed");
    let files = [
        io.open(&names[0]).map_err(engine)?,
        io.open(&names[1]).map_err(engine)?,
        io.open(&names[2]).map_err(engine)?,
        io.open(&names[3]).map_err(engine)?,
    ];
    let driver = Driver::named(
        &io,
        "unclosed",
        Outbox::open(files, super::outbox::keyed())?,
        &lsm::bench_key(),
    )?;
    for at in 0..=rows {
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(format!("row{at:08}").into_bytes(), noise("unclosed", 256));
        }
        driver.commit()?;
    }
    failing.store(true, Ordering::Release);
    let mut failed = None;
    while failed.is_none() {
        match driver.close_step(true) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => failed = Some(error.code()),
        }
    }
    let refused = driver.begin().err().map(|error| error.code());
    let fenced = driver.life() == Life::Fenced;
    failing.store(false, Ordering::Release);
    let mut closed = false;
    while !closed {
        closed = driver.close_step(true)?;
    }
    Ok(Unclosed {
        failed,
        refused,
        fenced,
        closed: driver.life() == Life::Closed,
        again: driver.close_step(true).is_ok_and(|closed| closed),
    })
}
