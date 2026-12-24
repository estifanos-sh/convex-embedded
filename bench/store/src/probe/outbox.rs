//! docs/spec/storage/outbox.md: the outbox's probes, over its counters hooks.

use std::borrow::Cow;
use std::sync::Arc;

use lsm::{Cipher, NONCE, TAG};
use storage::StorageError;
use storage::outbox::{
    AROUND, COPY, Compaction, FRAMES, Filed, Frame, HEAD, Handoff, Header, Keep, Outbox, Patch,
    Place, RESERVE, Reader, SEALED_HEADER, io, names, unreadable,
};
use storage::push::Image;
use value::{Object, Value};

pub(crate) fn probe_args(fields: &[(&str, &str)]) -> Value {
    let mut args = Object::new();
    for (name, text) in fields {
        args.insert(*name, Value::String((*text).to_owned()));
    }
    Value::Object(args)
}

fn probed(
    memory: &lsm::MemoryIo,
    name: &str,
    wrap: &dyn Fn(Arc<dyn lsm::File>) -> Arc<dyn lsm::File>,
) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
    let [first, second, kept, other] = names(name);
    Ok([
        wrap(lsm::Io::open(memory, &first).map_err(io)?),
        wrap(lsm::Io::open(memory, &second).map_err(io)?),
        wrap(lsm::Io::open(memory, &kept).map_err(io)?),
        wrap(lsm::Io::open(memory, &other).map_err(io)?),
    ])
}

pub(crate) fn keyed() -> Arc<Cipher> {
    Arc::new(Cipher::beside(&lsm::bench_key()))
}

/// docs/spec/storage/outbox.md, Cut
pub fn torn(stale: usize) -> Result<usize, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "torn", &|file| file);
    let call = |id: String| {
        Frame::call(
            id,
            "probe".to_owned(),
            "probe:write",
            &Value::Object(Object::new()),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[call("a".to_owned())])?;
    let lost = outbox.end;
    outbox.probe(&[call("b".to_owned())])?;
    let after = outbox.end;
    for at in 0..stale {
        outbox.probe(&[call(format!("stale{at}"))])?;
    }
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    let zeros = vec![0; usize::try_from(after - lost).unwrap_or(0)];
    file.write(lost, &zeros).map_err(io)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[call("d".to_owned())])?;
    if outbox.end != after {
        return Err(unreadable(
            "the probe's later call is not as long as the one lost",
        ));
    }
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    Ok(outbox
        .ids("probe")?
        .iter()
        .filter(|id| id.starts_with("stale"))
        .count())
}

/// docs/spec/storage/end.md, Sync: `n` calls laid unsynced, past a maintenance piece's writeback
/// start, a sync that fails, the middle call's frame rotted on the disk after it: what the
/// reopened store's scan read of the failed sync's calls.
pub fn gapped(n: usize) -> Result<storage::Survived, StorageError> {
    let padding = "x".repeat(lsm::STEP / n + 1);
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "gapped", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut starts = Vec::with_capacity(n);
    for at in 0..n {
        starts.push(outbox.end);
        outbox.probe(&[Frame::call(
            format!("gapped{at}"),
            "probe".to_owned(),
            "probe:write",
            &probe_args(&[("at", &at.to_string()), ("padding", &padding)]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )])?;
    }
    outbox.piece()?;
    outbox.fail(storage::outbox::Fault::Fails);
    if outbox.sync().is_ok() {
        return Err(unreadable("the probe's failing sync answered done"));
    }
    let unsure = outbox
        .unsure()
        .ok_or_else(|| unreadable("the probe's failed sync left nothing unsure"))?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    let at = starts[n / 2] + HEAD as u64;
    let mut byte = [0];
    file.read(at, &mut byte).map_err(io)?;
    file.write(at, &[!byte[0]]).map_err(io)?;
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(outbox.reaches(unsure))
}

/// docs/spec/storage/end.md, Sync; docs/spec/storage/durability.md, Asked: `n` calls an asked
/// fence syncs, `n` more appended after its handoff, a flush whose sync fails, then one call rotted
/// on the disk, the fenced middle one where `fenced`, else the middle of those after: what the
/// reopened store's scan read of the failed sync's calls.
pub fn handed(n: usize, fenced: bool) -> Result<storage::Survived, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "handed", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let lay = |outbox: &mut Outbox, at: usize| -> Result<u64, StorageError> {
        let start = outbox.end;
        outbox.probe(&[Frame::call(
            format!("handed{at}"),
            "probe".to_owned(),
            "probe:write",
            &probe_args(&[("at", &at.to_string())]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )])?;
        Ok(start)
    };
    let mut starts = Vec::with_capacity(2 * n);
    for at in 0..n {
        starts.push(lay(&mut outbox, at)?);
    }
    let (file, epoch, end) = outbox.log();
    for at in n..2 * n {
        starts.push(lay(&mut outbox, at)?);
    }
    file.sync().map_err(io)?;
    outbox.fence_kept(epoch, end);
    outbox.fail(storage::outbox::Fault::Fails);
    if outbox.sync().is_ok() {
        return Err(unreadable("the probe's failing sync answered done"));
    }
    let unsure = outbox
        .unsure()
        .ok_or_else(|| unreadable("the probe's failed sync left nothing unsure"))?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    let at = starts[if fenced { n / 2 } else { n + n / 2 }] + HEAD as u64;
    let mut byte = [0];
    file.read(at, &mut byte).map_err(io)?;
    file.write(at, &[!byte[0]]).map_err(io)?;
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(outbox.reaches(unsure))
}

/// docs/spec/storage/end.md, Sync: `n` calls synced, compacted into the next epoch, `n` more
/// appended, a flush whose sync fails, then the new file's region rotted on the disk: what the
/// reopened store's scan read of the failed sync's calls, and how many of the first calls it
/// still holds live from the file before the compaction.
pub fn crossed(n: usize) -> Result<(storage::Survived, usize), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "crossed", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let call = |id: String| {
        Frame::call(
            id,
            "probe".to_owned(),
            "probe:write",
            &probe_args(&[]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    for at in 0..n {
        outbox.probe(&[call(format!("first{at}"))])?;
    }
    outbox.sync()?;
    outbox.rows()?;
    outbox.compact()?;
    for at in 0..n {
        outbox.probe(&[call(format!("later{at}"))])?;
    }
    outbox.fail(storage::outbox::Fault::Fails);
    if outbox.sync().is_ok() {
        return Err(unreadable("the probe's failing sync answered done"));
    }
    let unsure = outbox
        .unsure()
        .ok_or_else(|| unreadable("the probe's failed sync left nothing unsure"))?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    let at = FRAMES as u64 + HEAD as u64;
    let mut byte = [0];
    file.read(at, &mut byte).map_err(io)?;
    file.write(at, &[!byte[0]]).map_err(io)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    let first = outbox
        .ids("probe")?
        .iter()
        .filter(|id| id.starts_with("first"))
        .count();
    Ok((outbox.reaches(unsure), first))
}

/// docs/spec/storage/outbox.md, Rot: `2r` calls synced, every other one rotted on the disk, the
/// last whole, then a reopen and a reread of the file: the rotted frames the reread's lookups
/// visited.
pub fn alternating(r: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "alternating", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut starts = Vec::with_capacity(2 * r);
    for at in 0..2 * r {
        starts.push(outbox.end);
        outbox.probe(&[Frame::call(
            format!("alternating{at}"),
            "probe".to_owned(),
            "probe:write",
            &probe_args(&[]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )])?;
    }
    outbox.sync()?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    for start in starts.iter().step_by(2) {
        let at = start + HEAD as u64;
        let mut byte = [0];
        file.read(at, &mut byte).map_err(io)?;
        file.write(at, &[!byte[0]]).map_err(io)?;
    }
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.release();
    outbox.rows()?;
    Ok(outbox.sought())
}

struct Full {
    file: Arc<dyn lsm::File>,
    full: Arc<std::sync::atomic::AtomicBool>,
}

impl lsm::File for Full {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if self.full.load(std::sync::atomic::Ordering::Acquire)
            && at + bytes.len() as u64 > self.file.size()?
        {
            if let Some((_, landed)) = bytes.split_last() {
                self.file.write(at, landed)?;
            }
            return Err(lsm::Error::Full {
                file: "outbox".to_owned(),
                detail: "no space left on device".to_owned(),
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

/// docs/spec/storage/outbox.md, Invariant
pub fn refused(tries: usize, grow: bool) -> Result<(usize, usize), StorageError> {
    let memory = lsm::MemoryIo::new();
    let full = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let files = || {
        probed(&memory, "refused", &|file| {
            Arc::new(Full {
                file,
                full: Arc::clone(&full),
            })
        })
    };
    let call = |id: String| {
        Frame::call(
            id,
            "probe".to_owned(),
            "notes:editTitle",
            &probe_args(&[("title", "a title being typed")]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut previous: Option<String> = None;
    let mut at = 0;
    while !grow && outbox.index.dead + 4096 < outbox.index.live().max(RESERVE as u64) {
        let id = format!("churn{at:08}");
        let mut frames = vec![call(id.clone())];
        frames.extend(previous.replace(id).map(Frame::Settled));
        outbox.probe(&frames)?;
        outbox.reserve()?;
        at += 1;
    }
    if grow {
        outbox.probe(&[call("seed".to_owned())])?;
    }
    full.store(true, std::sync::atomic::Ordering::Release);
    let filled = at;
    let mut failed = Vec::new();
    while failed.len() < tries {
        if at > 1_000_000 {
            return Err(unreadable("the probe's full disk never failed an append"));
        }
        let id = format!("churn{at:08}");
        let mut frames = vec![call(id.clone())];
        if grow {
            frames.push(call(format!("{id}b")));
        } else {
            frames.extend(previous.take().map(Frame::Settled));
        }
        match outbox.probe(&frames) {
            Ok(_) => previous = Some(id),
            Err(_) => failed.push(id),
        }
        at += 1;
    }
    let landed = at - filled - failed.len();
    drop(outbox);
    full.store(false, std::sync::atomic::Ordering::Release);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let live = failed
        .iter()
        .filter(|id| outbox.holds(id).unwrap_or(false))
        .count();
    Ok((landed, live))
}

fn counted(
    memory: &lsm::MemoryIo,
    name: &str,
    counts: &'static lsm::counted::Counts,
) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
    probed(memory, name, &|file| {
        lsm::counted::Counted::file(file, lsm::counted::Class::Outbox, counts)
    })
}

/// docs/spec/storage/maintenance.md, Fenced
pub fn emptied(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "emptied", counts)?, keyed())?;
    let truncates = || counts.read()[lsm::counted::Class::Outbox as usize].truncates;
    let pair = |outbox: &mut Outbox, at: usize| -> Result<(), StorageError> {
        let id = format!("call{at:08}");
        outbox.probe(&[Frame::call(
            id.clone(),
            "probe".to_owned(),
            "notes:editTitle",
            &probe_args(&[("id", &id), ("title", "a title being typed")]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )])?;
        outbox.probe(&[Frame::Settled(id)])?;
        Ok(())
    };
    pair(&mut outbox, 0)?;
    outbox.sync()?;
    let done = Arc::new(std::sync::OnceLock::new());
    outbox.fencing = Handoff::Handed {
        number: 1,
        epoch: outbox.epoch,
        end: outbox.end,
        done: Arc::clone(&done),
        again: false,
    };
    let before = truncates();
    for at in 1..=n {
        pair(&mut outbox, at)?;
    }
    let out = truncates() - before;
    #[expect(
        clippy::unused_result_ok,
        reason = "docs/spec/storage/durability.md, Asked"
    )]
    done.set(Ok(())).ok();
    outbox.fencing = Handoff::Idle;
    let before = truncates();
    for at in n + 1..=2 * n {
        pair(&mut outbox, at)?;
    }
    Ok((out, truncates() - before))
}

pub struct Grown {
    pub extends: u64,
    pub truncates: u64,
    pub sizes: u64,
    pub appended: u64,
    pub compactions: u64,
}

pub fn grown(n: usize) -> Result<Grown, StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "grown", counts)?, keyed())?;
    let before = counts.read()[lsm::counted::Class::Outbox as usize];
    let (mut appended, mut compactions) = (0, 0);
    let mut append = |outbox: &mut Outbox, frames: &[Frame]| -> Result<(), StorageError> {
        let (epoch, end) = (outbox.epoch, outbox.end.max(FRAMES as u64));
        outbox.probe(frames)?;
        let bytes = if outbox.epoch == epoch {
            outbox.end - end
        } else {
            let header = Header::read(outbox.files[outbox.current].as_ref(), &outbox.cipher)?
                .header()
                .ok_or_else(|| unreadable("a compaction left no header"))?;
            compactions += u64::from(epoch > 0);
            outbox.end - FRAMES as u64 - header.region
        };
        appended += bytes;
        outbox.reserve()?;
        Ok(())
    };
    for at in 0..n {
        let id = format!("call{at:08}");
        append(
            &mut outbox,
            &[Frame::call(
                id.clone(),
                "probe".to_owned(),
                "notes:editTitle",
                &probe_args(&[("id", &id), ("title", "a title being typed")]),
                &[],
                &[],
                None,
                crate::probe::CLAIM,
            )],
        )?;
        append(&mut outbox, &[Frame::Settled(id)])?;
    }
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok(Grown {
        extends: tally.extends,
        truncates: tally.truncates,
        sizes: tally.sizes,
        appended,
        compactions,
    })
}

pub struct Rebound {
    pub held: u64,
    pub calls: u64,
    pub kept: u64,
    pub compactions: u64,
    pub reserved: u64,
}

pub fn rebound(n: usize) -> Result<Rebound, StorageError> {
    let memory = lsm::MemoryIo::new();
    let calls: &'static lsm::counted::Counts = Box::leak(Box::default());
    let kept: &'static lsm::counted::Counts = Box::leak(Box::default());
    let [first, second, shelf, other] = probed(&memory, "rebound", &|file| file)?;
    let wrap =
        |file, counts| lsm::counted::Counted::file(file, lsm::counted::Class::Outbox, counts);
    let mut outbox = Outbox::open(
        [
            wrap(first, calls),
            wrap(second, calls),
            wrap(shelf, kept),
            wrap(other, kept),
        ],
        keyed(),
    )?;
    let mut fields = Object::new();
    fields.insert("ref", Value::String("minted".to_owned()));
    fields.insert("body", Value::String("x".repeat(1024)));
    let rows: Vec<(String, Object)> = (0..256)
        .map(|at| (format!("row{at:04}"), fields.clone()))
        .collect();
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &rows)?;
    outbox.keep_end()?;
    outbox.sync()?;
    let class = lsm::counted::Class::Outbox as usize;
    let (from_calls, from_kept, from_epoch) =
        (calls.read()[class], kept.read()[class], outbox.epoch);
    let (mut reserved, mut held) = (0, 0);
    for at in 0..n {
        held = held.max(outbox.filled[0] + outbox.filled[1]);
        let id = format!("call{at:08}");
        outbox.probe(&[Frame::call(
            id.clone(),
            "probe".to_owned(),
            "notes:editTitle",
            &probe_args(&[("id", &id), ("title", "a title being typed")]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )])?;
        reserved += outbox.reserve()?;
        outbox.probe(&[
            Frame::Bound {
                identity: "probe".to_owned(),
                pairs: vec![(format!("minted{at:08}"), format!("hosted{at:08}"))],
            },
            Frame::Settled(id),
        ])?;
        reserved += outbox.reserve()?;
        outbox.sync()?;
    }
    Ok(Rebound {
        held: held.max(outbox.filled[0] + outbox.filled[1]),
        calls: calls.read()[class].since(from_calls).bytes,
        kept: kept.read()[class].since(from_kept).bytes,
        compactions: outbox.epoch - from_epoch,
        reserved,
    })
}

/// docs/spec/storage/outbox.md, Compact
pub fn paced(n: usize, large: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "paced", &|file| file)?, keyed())?;
    let call = |id: &str, title: &str| {
        Frame::call(
            id.to_owned(),
            "probe".to_owned(),
            "notes:editTitle",
            &probe_args(&[("id", id), ("title", title)]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    outbox.probe(&[call("large", &"x".repeat(large))])?;
    let live: Vec<Frame> = (0..n)
        .map(|at| call(&format!("live{at:08}"), "a title"))
        .collect();
    outbox.probe(&live)?;
    outbox.release();
    outbox.probe(&[Frame::Settled("large".to_owned())])?;
    let filler = "y".repeat(RESERVE);
    let (mut begun, mut appended) = (None, 0);
    for at in 0..usize::MAX {
        let (epoch, end) = (outbox.epoch, outbox.end);
        let reading = matches!(outbox.compaction, Compaction::Rows(_));
        let id = format!("pair{at:08}");
        outbox.probe(&[call(&id, if reading { &filler } else { "a title" })])?;
        outbox.probe(&[Frame::Settled(id)])?;
        outbox.sync()?;
        if outbox.epoch != epoch {
            if let Some(live) = begun {
                return Ok((appended, live));
            }
            continue;
        }
        match (&outbox.compaction, begun) {
            (Compaction::Region(_), None) => begun = Some(outbox.index.live()),
            (Compaction::Region(_), Some(_)) => appended += outbox.end - end,
            _ => {}
        }
        if let Some(live) = begun
            && appended > 4 * live.max(RESERVE as u64)
        {
            return Ok((appended, live));
        }
    }
    Err(unreadable("the probe's compaction never ended"))
}

pub fn unemptied(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "unemptied", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut fields = Object::new();
    fields.insert("body", Value::String("x".repeat(256 * 1024 / n)));
    let rows: Vec<(String, Object)> = (0..n)
        .map(|at| (format!("row{at:04}"), fields.clone()))
        .collect();
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &rows)?;
    outbox.keep_end()?;
    outbox.sync()?;
    let pinned = outbox.pin();
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let mut restored = Vec::new();
    while items.next()?.is_some() {
        restored.push(items.done()?);
    }
    restored.pop();
    outbox.shelve(&pinned, "probe", &restored);
    outbox.probe(&[])?;
    drop(pinned);
    outbox.order()?;
    let left = 1 - outbox.kept_now().file;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.sync()?;
    outbox.shelves[left].size().map_err(io)
}

fn drafts(count: usize, each: usize, named: &str) -> Vec<(String, Object)> {
    let mut fields = Object::new();
    fields.insert("ref", Value::String(named.to_owned()));
    fields.insert("body", Value::String("x".repeat(each)));
    (0..count)
        .map(|at| (format!("row{at:06}"), fields.clone()))
        .collect()
}

fn readable(outbox: &Outbox) -> (u64, u64, u64) {
    let (mut read, mut named) = (0, 0);
    let Some(mut items) = outbox.items("probe") else {
        return (0, 0, 0);
    };
    while let Ok(Some(keep)) = items.next() {
        read += 1;
        if let Keep::Row { mut value, .. } = keep {
            outbox.rename("probe", &mut value);
            if let Value::Object(fields) = &value {
                named += u64::from(fields.get("ref") == Some(&Value::String("hosted".to_owned())));
            }
        }
    }
    (read, named, items.damaged() as u64)
}

fn churned(outbox: &mut Outbox, at: &mut usize, refused: &mut u64) {
    let id = format!("churn{at:08}");
    *at += 1;
    let call = Frame::call(
        id.clone(),
        "probe".to_owned(),
        "probe:write",
        &probe_args(&[("body", &"y".repeat(16 * 1024))]),
        &[],
        &[],
        None,
        crate::probe::CLAIM,
    );
    *refused += u64::from(outbox.probe(&[call]).is_err());
    *refused += u64::from(outbox.probe(&[Frame::Settled(id)]).is_err());
}

/// docs/spec/storage/outbox.md, Compact
pub fn moved(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "moved", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut durable = Vec::new();
    for file in &outbox.files {
        let mut bytes = vec![0; usize::try_from(file.size().map_err(io)?).unwrap_or(0)];
        file.read(0, &mut bytes).map_err(io)?;
        durable.push(bytes);
    }
    for _ in 0..2 {
        let pinned = outbox.pin();
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe kept nothing"))?;
        let (mut restored, mut index) = (Vec::new(), 0);
        while items.next()?.is_some() {
            index += 1;
            if index % 2 == 0 {
                restored.push(items.done()?);
            }
        }
        outbox.shelve(&pinned, "probe", &restored);
        outbox.probe(&[])?;
    }
    for (file, bytes) in outbox.files.iter().zip(&durable) {
        file.truncate(0).map_err(io)?;
        file.write(0, bytes).map_err(io)?;
    }
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(n as u64 - readable(&outbox).0)
}

/// docs/spec/storage/outbox.md, Kept
pub fn unkept_moved(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "unmoved", &|file| file)?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(256, 4096, "minted"))?;
    outbox.unkeep();
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(1, 64, "minted"))?;
    outbox.keep_end()?;
    if outbox.unkeep() {
        outbox.probe(&[])?;
    }
    outbox.sync()?;
    Ok((n as u64).saturating_sub(readable(&outbox).0))
}

pub struct Rotted {
    pub refused: u64,
    pub read: u64,
    pub renamed: u64,
    pub damaged: u64,
}

/// docs/spec/storage/outbox.md, Damaged
pub fn rotted(n: usize, length: bool) -> Result<Rotted, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rotted", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    let bad = if length { at } else { at + HEAD as u64 + 8 };
    let mut byte = [0; 1];
    file.read(bad, &mut byte).map_err(io)?;
    byte[0] ^= 0x40;
    file.write(bad, &byte).map_err(io)?;
    let (mut round, mut refused) = (0, 0);
    refused += u64::from(
        outbox
            .probe(&[Frame::Bound {
                identity: "probe".to_owned(),
                pairs: vec![("minted".to_owned(), "hosted".to_owned())],
            }])
            .is_err(),
    );
    for _ in 0..64 {
        churned(&mut outbox, &mut round, &mut refused);
    }
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    let (read, renamed, damaged) = readable(&outbox);
    Ok(Rotted {
        refused,
        read,
        renamed,
        damaged,
    })
}

/// docs/spec/storage/outbox.md, Renames
pub fn rebased(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rebased", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let call = |id: String, row: String, side: &str, version: f64| {
        let mut fields = Object::new();
        fields.insert("side", Value::String(side.to_owned()));
        fields.insert("version", Value::Float64(version));
        Frame::call(
            id,
            "probe".to_owned(),
            "probe:write",
            &Value::Object(Object::new()),
            &[],
            &[Image::Value {
                table: "notes".to_owned(),
                row_id: row,
                value: Value::Object(fields),
                collaborative: Vec::new(),
                creation_time: 1.0,
            }],
            None,
            crate::probe::CLAIM,
        )
    };
    let mut pairs = Vec::with_capacity(n);
    for at in 0..n {
        let (device, hosted) = (format!("d{at:06}"), format!("h{at:06}"));
        outbox.probe(&[
            call(format!("first{at}"), device.clone(), "device", 1.0),
            call(format!("second{at}"), hosted.clone(), "hosted", 2.0),
            call(format!("third{at}"), device.clone(), "device", 3.0),
        ])?;
        pairs.push((device, hosted));
    }
    outbox.probe(&[Frame::Bound {
        identity: "probe".to_owned(),
        pairs,
    }])?;
    let (mut round, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut round, &mut refused);
    }
    churned(&mut outbox, &mut round, &mut refused);
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut wrong = 0;
    for at in 0..n {
        let carried = outbox
            .read(&format!("third{at}"))?
            .ok_or_else(|| unreadable("the probe's call is gone"))?;
        let held = carried.images.iter().any(|image| match image {
            Image::Value {
                value: Value::Object(fields),
                ..
            } => fields.get("side") == Some(&Value::String("device".to_owned())),
            _ => false,
        });
        wrong += u64::from(!held);
    }
    Ok(wrong)
}

/// When a probe's frames land beside a compaction.
#[derive(Clone, Copy)]
pub enum Beside {
    /// After it.
    After,
    /// Once its copy reaches call `n`.
    Amid(usize),
    /// Once it has laid its bases, so the frames are its tail.
    Tail,
}

impl Beside {
    fn compact(self, outbox: &mut Outbox, frames: &[Frame]) -> Result<(), StorageError> {
        outbox.rows()?;
        outbox.sync()?;
        match self {
            Self::After => {
                outbox.compact()?;
                outbox.probe(frames).map(drop)
            }
            Self::Amid(calls) => outbox.compact_amid(Some(calls), frames),
            Self::Tail => outbox.compact_amid(None, frames),
        }
    }
}

fn row_fields(set: &[(&str, f64)]) -> Value {
    let mut fields = Object::new();
    for (name, value) in set {
        fields.insert(*name, Value::Float64(*value));
    }
    Value::Object(fields)
}

/// A call `id` patching row `k0` with `set`.
fn row_patched(id: &str, set: &[(&str, f64)]) -> Frame {
    Frame::patched(
        id.to_owned(),
        "probe".to_owned(),
        "notes:save",
        &Value::Object(Object::new()),
        &[],
        &[Cow::Owned(Image::Value {
            table: "notes".to_owned(),
            row_id: "k0".to_owned(),
            value: row_fields(set),
            collaborative: Vec::new(),
            creation_time: 1.0,
        })],
        &[Some(Patch {
            key: "k0".to_owned(),
            unset: Vec::new(),
        })],
        &[],
        &storage::outbox::Allocated::default(),
        &storage::Seals::default(),
        &storage::Outcome::Run(crate::probe::CLAIM),
    )
}

fn row_based(set: &[(&str, f64)]) -> Frame {
    Frame::based("probe", "notes", "k0", &row_fields(set))
}

/// Whether call `id` of `outbox` reads row `k0` whole as `want`.
fn row_reads(outbox: &mut Outbox, id: &str, want: &[(&str, f64)]) -> Result<bool, StorageError> {
    let carried = outbox
        .read(id)?
        .ok_or_else(|| unreadable("the probe's call is gone"))?;
    let want = row_fields(want);
    Ok(carried.images.iter().any(|image| match image {
        Image::Value { value, .. } => *value == want,
        Image::Deleted { .. } => false,
    }))
}

/// docs/spec/storage/outbox.md, Base, Compact: A, two calls of another partition and B, A and
/// B patching row `k0` on one base; the compaction copies A, then, `beside` it, A settles, C patches `k0` on that base
/// B keeps live and B settles: whether C reads its row whole once the outbox opens again.
pub fn unbased(beside: Beside) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "unbased", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let plain = |id: &str| {
        Frame::call(
            id.to_owned(),
            "other".to_owned(),
            "probe:write",
            &Value::Object(Object::new()),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    outbox.probe(&[
        row_based(&[("x", 0.0), ("y", 0.0)]),
        row_patched("a", &[("x", 1.0)]),
    ])?;
    outbox.probe(&[plain("f0"), plain("f1")])?;
    outbox.probe(&[row_patched("b", &[("x", 2.0)])])?;
    beside.compact(
        &mut outbox,
        &[
            Frame::Settled("a".to_owned()),
            row_patched("c", &[("y", 3.0)]),
            Frame::Settled("b".to_owned()),
        ],
    )?;
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    Ok(u64::from(!row_reads(
        &mut outbox,
        "c",
        &[("x", 0.0), ("y", 3.0)],
    )?))
}

/// docs/spec/storage/outbox.md, Compact, Named: A patches row `k0` after calls each larger than a
/// share; before the compaction's copy reaches it, A is laid again in its place on a newer base,
/// settled and laid again: the calls laid after the compaction began that its copy laid, and
/// whether A reads its row whole once the outbox opens again.
pub fn reclaimed_twice() -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "reclaimed_twice", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let ahead: Vec<Frame> = (0..16)
        .map(|at| {
            Frame::call(
                format!("ahead{at:02}"),
                "probe".to_owned(),
                "probe:write",
                &probe_args(&[("pad", &"p".repeat(4096))]),
                &[],
                &[],
                None,
                crate::probe::CLAIM,
            )
        })
        .collect();
    outbox.probe(&ahead)?;
    outbox.probe(&[
        row_based(&[("x", 0.0), ("y", 0.0)]),
        row_patched("a", &[("x", 1.0)]),
    ])?;
    Beside::Amid(0).compact(
        &mut outbox,
        &[
            Frame::Settled("a".to_owned()),
            row_based(&[("x", 1.0), ("y", 1.0)]),
            row_patched("a", &[("x", 2.0)]),
            Frame::Settled("a".to_owned()),
            row_patched("a", &[("x", 3.0)]),
        ],
    )?;
    let late = outbox.tally().late;
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    Ok((
        late,
        u64::from(!row_reads(&mut outbox, "a", &[("x", 3.0), ("y", 1.0)])?),
    ))
}

/// docs/spec/storage/outbox.md, Compact, Live: a live call of another partition larger than `n`
/// rows, each laid with a base and a call that settled, so no compaction falls due among them:
/// the bases the backlog keeps live, and the bases a compaction's start reads.
pub fn backlogged(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "backlogged", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[Frame::call(
        "live".to_owned(),
        "pad".to_owned(),
        "probe:write",
        &probe_args(&[("pad", &"p".repeat(256 * n))]),
        &[],
        &[],
        None,
        crate::probe::CLAIM,
    )])?;
    for at in 0..n {
        let (id, row) = (format!("dead{at:08}"), format!("r{at:08}"));
        outbox.probe(&[
            Frame::based("probe", "notes", &row, &row_fields(&[("x", 0.0)])),
            Frame::call(
                id.clone(),
                "probe".to_owned(),
                "probe:write",
                &Value::Object(Object::new()),
                &[],
                &[],
                None,
                crate::probe::CLAIM,
            ),
            Frame::Settled(id),
        ])?;
    }
    let counted = outbox.counted()? as u64;
    let before = outbox.tally().begun;
    outbox.sync()?;
    outbox.compact()?;
    Ok((counted, outbox.tally().begun - before))
}

/// docs/spec/storage/outbox.md, Base: one frame stages `n` bases before the one call they stand
/// under, as a push over `n` rows does: records looked at to name its bases as it is laid, then
/// as the outbox opens again.
pub fn named(n: usize) -> Result<(u64, u64), StorageError> {
    use std::sync::atomic::Ordering::Relaxed;
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "named", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut frames: Vec<Frame> = (0..n)
        .map(|at| {
            let row = format!("r{at:08}");
            Frame::based("probe", "notes", &row, &row_fields(&[("x", 0.0)]))
        })
        .collect();
    frames.push(Frame::call(
        "named".to_owned(),
        "probe".to_owned(),
        "probe:write",
        &Value::Object(Object::new()),
        &[],
        &[],
        None,
        crate::probe::CLAIM,
    ));
    let before = storage::outbox::NAMING.load(Relaxed);
    outbox.probe(&frames)?;
    outbox.sync()?;
    let laid = storage::outbox::NAMING.load(Relaxed) - before;
    drop(outbox);
    let before = storage::outbox::NAMING.load(Relaxed);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.rows()?;
    Ok((laid, storage::outbox::NAMING.load(Relaxed) - before))
}

/// docs/spec/storage/outbox.md, Base, Named: X lays row `k0` with `x` 0, A and B patch it on
/// that base, X settles, A is laid again on a base of `x` 1 and B, `beside` a compaction, again
/// with `y` alone, as the store's queue holds `x` 1: whether B, then A, read back with `x` 1 once
/// the outbox opens again.
pub fn renamed_base(beside: Beside) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "renamed_base", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[
        row_based(&[("x", 0.0), ("y", 0.0)]),
        row_patched("x", &[("x", 0.0)]),
    ])?;
    outbox.probe(&[row_patched("a", &[("x", 1.0)])])?;
    outbox.probe(&[row_patched("b", &[("x", 1.0), ("y", 1.0)])])?;
    outbox.probe(&[Frame::Settled("x".to_owned())])?;
    outbox.probe(&[
        Frame::Settled("a".to_owned()),
        row_based(&[("x", 1.0), ("y", 0.0)]),
        row_patched("a", &[("x", 1.0)]),
    ])?;
    let again = [
        Frame::Settled("b".to_owned()),
        row_patched("b", &[("y", 1.0)]),
    ];
    beside.compact(&mut outbox, &again)?;
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut wrong = 0;
    for (id, want) in [
        ("b", [("x", 1.0), ("y", 1.0)]),
        ("a", [("x", 1.0), ("y", 0.0)]),
    ] {
        wrong += u64::from(!row_reads(&mut outbox, id, &want)?);
    }
    Ok(wrong)
}

/// docs/spec/storage/outbox.md, Named: the places `n` calls settled in one frame leave for a
/// call of their id to take back.
pub fn vacated(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "vacated", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let calls: Vec<Frame> = (0..n)
        .map(|at| {
            Frame::call(
                format!("call{at:08}"),
                "probe".to_owned(),
                "probe:write",
                &Value::Object(Object::new()),
                &[],
                &[],
                None,
                crate::probe::CLAIM,
            )
        })
        .collect();
    outbox.probe(&calls)?;
    let settled: Vec<Frame> = (0..n)
        .map(|at| Frame::Settled(format!("call{at:08}")))
        .collect();
    outbox.probe(&settled)?;
    Ok(outbox.vacated()? as u64)
}

pub(crate) type Appends<'a> = &'a mut dyn FnMut() -> Result<(), StorageError>;

pub struct Typed {
    pub fetched: u64,
    pub written: u64,
}

/// docs/spec/storage/outbox.md, Coded
pub fn typed(
    size: usize,
    keystrokes: usize,
    title: bool,
    measure: &mut dyn FnMut(Appends<'_>) -> Result<(), StorageError>,
) -> Result<Typed, StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "typed", counts)?, keyed())?;
    let mut heading = String::from("a title");
    let mut body = "x".repeat(size);
    let mut base = Object::new();
    base.insert("title", Value::String(heading.clone()));
    base.insert("body", Value::String(body.clone()));
    let call = |at: usize, set: Object| {
        Frame::patched(
            format!("call{at:08}"),
            "probe".to_owned(),
            "notes:save",
            &Value::Object(Object::new()),
            &[],
            &[Cow::Owned(Image::Value {
                table: "notes".to_owned(),
                row_id: "k0".to_owned(),
                value: Value::Object(set),
                collaborative: Vec::new(),
                creation_time: 1.0,
            })],
            &[Some(Patch {
                key: "k0".to_owned(),
                unset: Vec::new(),
            })],
            &[],
            &storage::outbox::Allocated::default(),
            &storage::Seals::default(),
            &storage::Outcome::Run(crate::probe::CLAIM),
        )
    };
    outbox.probe(&[
        Frame::based("probe", "notes", "k0", &Value::Object(base)),
        call(0, Object::new()),
    ])?;
    let frames: Vec<Frame> = (1..=keystrokes)
        .map(|at| {
            let mut set = Object::new();
            if title {
                heading.push('a');
                set.insert("title", Value::String(heading.clone()));
            } else {
                body.push('a');
                set.insert("body", Value::String(body.clone()));
            }
            call(at, set)
        })
        .collect();
    let reach = (keystrokes as u64 + 2) * (size as u64 + 1024) + RESERVE as u64;
    outbox.files[outbox.current]
        .write(outbox.held + reach, &[0])
        .map_err(io)?;
    let before = counts.read()[lsm::counted::Class::Outbox as usize];
    measure(&mut || {
        for frame in &frames {
            outbox.probe(std::slice::from_ref(frame))?;
        }
        Ok(())
    })?;
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    // docs/spec/storage/outbox.md, Base
    let last = format!("call{keystrokes:08}");
    for compacted in [false, true] {
        if compacted {
            outbox.rows()?;
            outbox.sync()?;
            outbox.compact()?;
        }
        let read = outbox
            .read(&last)?
            .ok_or_else(|| unreadable("the probe's last call is gone"))?;
        let whole = read.images.iter().any(|image| match image {
            Image::Value {
                value: Value::Object(fields),
                ..
            } => {
                fields.get("title") == Some(&Value::String(heading.clone()))
                    && fields.get("body") == Some(&Value::String(body.clone()))
            }
            _ => false,
        });
        if !whole {
            return Err(unreadable("the probe's last call does not read back whole"));
        }
    }
    Ok(Typed {
        fetched: tally.fetched,
        written: tally.bytes,
    })
}

struct Armed {
    file: Arc<dyn lsm::File>,
    index: usize,
    bits: Arc<std::sync::atomic::AtomicU8>,
}

impl Armed {
    const fn failure() -> &'static str {
        "the probe's failure"
    }
}

impl lsm::File for Armed {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        let bit = 1 << self.index;
        if self
            .bits
            .fetch_and(!bit, std::sync::atomic::Ordering::AcqRel)
            & bit
            != 0
        {
            return Err(lsm::Error::Io {
                file: "outbox".to_owned(),
                detail: Self::failure().to_owned(),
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

type Trigger = Arc<std::sync::atomic::AtomicU8>;

fn armed(memory: &lsm::MemoryIo, name: &str) -> Result<(Outbox, Trigger), StorageError> {
    let armed = Arc::new(std::sync::atomic::AtomicU8::new(0));
    let index = std::sync::atomic::AtomicUsize::new(0);
    let outbox = Outbox::open(
        probed(memory, name, &|file| {
            Arc::new(Armed {
                file,
                index: index.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                bits: Arc::clone(&armed),
            })
        })?,
        keyed(),
    )?;
    Ok((outbox, armed))
}

fn images(outbox: &Outbox) -> Result<Vec<Vec<u8>>, StorageError> {
    outbox
        .files
        .iter()
        .map(|file| {
            let mut bytes = vec![0; usize::try_from(file.size().map_err(io)?).unwrap_or(0)];
            file.read(0, &mut bytes).map_err(io)?;
            Ok(bytes)
        })
        .collect()
}

fn power_cut(outbox: &Outbox, images: &[Vec<u8>]) -> Result<(), StorageError> {
    for (file, bytes) in outbox.files.iter().zip(images) {
        file.truncate(0).map_err(io)?;
        file.write(0, bytes).map_err(io)?;
    }
    Ok(())
}

fn bound_to(identity: &str, from: &str, to: &str) -> Frame {
    Frame::Bound {
        identity: identity.to_owned(),
        pairs: vec![(from.to_owned(), to.to_owned())],
    }
}

pub struct Unlaid {
    pub moved: u64,
    pub left: u64,
    pub cut: u64,
    pub retried: u64,
}

pub fn unlaid(n: usize) -> Result<Unlaid, StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, arming) = armed(&memory, "unlaid")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let durable = images(&outbox)?;
    let from = outbox.index.kept.file;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    arming.store(
        1 << (1 - outbox.current),
        std::sync::atomic::Ordering::Release,
    );
    let epoch = outbox.epoch;
    let mut failed = false;
    while !failed && outbox.epoch == epoch {
        failed = outbox.probe(&[Frame::Settled("none".to_owned())]).is_err();
    }
    arming.store(0, std::sync::atomic::Ordering::Release);
    let moved = u64::from(outbox.shelves[1 - from].size().map_err(io)? > 0);
    if !failed {
        return Err(unreadable("the probe's lay did not fail"));
    }
    outbox.sync()?;
    let left = outbox.shelves[1 - from].size().map_err(io)?;
    let survivor = images(&outbox)?;
    power_cut(&outbox, &durable)?;
    let cut = Outbox::open(probed(&memory, "unlaid", &|file| file)?, keyed())?;
    let cut_read = readable(&cut).0;
    drop(cut);
    power_cut(&outbox, &survivor)?;
    outbox.probe(&[Frame::Settled("none".to_owned())])?;
    outbox.sync()?;
    Ok(Unlaid {
        moved,
        left,
        cut: (n as u64).saturating_sub(cut_read),
        retried: (n as u64).saturating_sub(readable(&outbox).0),
    })
}

pub fn withdrawn_pinned(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, arming) = armed(&memory, "pinned")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let durable = images(&outbox)?;
    let shelve = |outbox: &mut Outbox, skip: usize| -> Result<(), StorageError> {
        let pinned = outbox.pin();
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe kept nothing"))?;
        let (mut restored, mut index) = (Vec::new(), 0);
        while items.next()?.is_some() {
            index += 1;
            if index > skip {
                restored.push(items.done()?);
            }
        }
        outbox.shelve(&pinned, "probe", &restored);
        Ok(())
    };
    let cut_read = |outbox: &Outbox| -> Result<u64, StorageError> {
        let held = images(outbox)?;
        power_cut(outbox, &durable)?;
        let cut = Outbox::open(probed(&memory, "pinned", &|file| file)?, keyed())?;
        let read = readable(&cut).0;
        drop(cut);
        power_cut(outbox, &held)?;
        Ok((n as u64).saturating_sub(read))
    };
    shelve(&mut outbox, (n / 2).max(1))?;
    arming.store(1 << outbox.current, std::sync::atomic::Ordering::Release);
    if outbox.probe(&[]).is_ok() {
        return Err(unreadable("the probe's append did not fail"));
    }
    arming.store(0, std::sync::atomic::Ordering::Release);
    let withdrawn = cut_read(&outbox)?;
    outbox.probe(&[])?;
    shelve(&mut outbox, 1)?;
    outbox.probe(&[])?;
    Ok((withdrawn, cut_read(&outbox)?))
}

pub struct Extents {
    pub overlap: u64,
    pub unnamed: u64,
    pub unread: u64,
    pub abandoned: u64,
}

fn kept_chunks(
    outbox: &mut Outbox,
    id: &str,
    chunks: usize,
    size: usize,
) -> Result<(), StorageError> {
    let mut left = chunks;
    let filed = Filed {
        id,
        content_type: None,
        url: None,
        created: 0,
        size: (chunks * size) as u64,
    };
    outbox.keep_file("probe", &filed, &mut |into| {
        if left == 0 {
            return Ok(false);
        }
        left -= 1;
        into.resize(into.len() + size, 7);
        Ok(true)
    })
}

fn flip(file: &dyn lsm::File, at: u64, mask: u8) -> Result<(), StorageError> {
    let mut byte = [0; 1];
    file.read(at, &mut byte).map_err(io)?;
    byte[0] ^= mask;
    file.write(at, &byte).map_err(io)
}

pub fn extents(n: usize) -> Result<Extents, StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, _) = armed(&memory, "extents")?;
    let row = 1024;
    let at_of = |outbox: &Outbox| outbox.filled[outbox.index.kept.file];
    outbox.keep_begin()?;
    let good = at_of(&outbox);
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    let rotted_file = at_of(&outbox);
    kept_chunks(&mut outbox, "rotted-file", 3, 4096)?;
    let cut_row = at_of(&outbox);
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_rows("other", "drafts", &drafts(n, row, "minted"))?;
    let cut_file = at_of(&outbox);
    kept_chunks(&mut outbox, "cut-file", 3, 4096)?;
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_rows("other", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let shelf = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let frame_end = |at: u64| -> Result<u64, StorageError> {
        let mut head = [0; 4];
        shelf.read(at, &mut head).map_err(io)?;
        Ok(at + AROUND as u64 + u64::from(u32::from_be_bytes(head)))
    };
    let mut second = good;
    for _ in 0..n / 2 {
        second = frame_end(second)?;
    }
    flip(shelf.as_ref(), second + HEAD as u64 + 8, 0x40)?;
    let chunk = frame_end(rotted_file)?;
    flip(shelf.as_ref(), chunk + HEAD as u64 + 8, 0x40)?;
    flip(shelf.as_ref(), cut_row, 0x40)?;
    let chunk = frame_end(frame_end(cut_file)?)?;
    flip(shelf.as_ref(), chunk, 0x40)?;
    let damaged_bytes = |outbox: &Outbox| -> Result<u64, StorageError> {
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe's index named nothing"))?;
        while items.next()?.is_some() {}
        Ok(items.damaged.iter().map(|&(_, length)| length).sum())
    };
    let before = damaged_bytes(&outbox)?;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.probe(&[Frame::Settled("none".to_owned())])?;
    outbox.sync()?;
    let overlaps = |outbox: &Outbox| -> u64 {
        let mut runs: Vec<(u64, u64)> = outbox
            .index
            .kept
            .runs
            .iter()
            .map(|run| (run.at, run.at + run.length))
            .collect();
        runs.sort_unstable();
        runs.array_windows().filter(|[a, b]| a.1 > b.0).count() as u64
    };
    let mut overlap = overlaps(&outbox);
    let unnamed = before.saturating_sub(damaged_bytes(&outbox)?);
    let unread = (2 * n as u64 + 1).saturating_sub(readable(&outbox).0);
    let pinned = outbox.pin();
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe's rewrite named nothing"))?;
    let mut taken = Vec::new();
    let mut failures = 0;
    while let Some(keep) = items.next()? {
        if matches!(keep, Keep::File { .. }) {
            while let Ok(Some(_)) = items.chunk() {}
            items.abandon()?;
            failures += 1;
        } else {
            taken.push(items.done()?);
        }
    }
    drop(items);
    outbox.shelve(&pinned, "probe", &taken);
    outbox.probe(&[])?;
    drop(pinned);
    outbox.sync()?;
    overlap += overlaps(&outbox);
    let mut rest = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe's restore named nothing"))?;
    let mut files = 0;
    while let Some(keep) = rest.next()? {
        files += u64::from(matches!(keep, Keep::File { .. }));
    }
    let left: u64 = rest.damaged.iter().map(|&(_, length)| length).sum();
    Ok(Extents {
        overlap,
        unnamed: unnamed + before.saturating_sub(left),
        unread,
        abandoned: failures - files.min(failures),
    })
}

pub fn rewritten(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let wrong = |outbox: &Outbox,
                 newest: &dyn Fn(usize) -> &'static str|
     -> Result<u64, StorageError> {
        let latest = outbox.latest("probe")?;
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe kept nothing"))?;
        let mut wrong = 0;
        while let Some(keep) = items.next()? {
            let Keep::Row { table, id, value } = keep else {
                continue;
            };
            let at = items.done()?.0;
            if latest.get(&(table, id.clone())) != Some(&at) {
                continue;
            }
            let row: usize = id
                .strip_prefix("row")
                .and_then(|at| at.parse().ok())
                .unwrap_or(usize::MAX);
            let Value::Object(fields) = &value else {
                continue;
            };
            wrong += u64::from(fields.get("ref") != Some(&Value::String(newest(row).to_owned())));
        }
        Ok(wrong)
    };
    let memory = lsm::MemoryIo::new();
    let (mut outbox, _) = armed(&memory, "rewritten")?;
    let each = (1 << 20) / n;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, each, "one"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, each, "two"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let copies = 2 * n as u64;
    outbox.probe(&[bound_to("probe", "unrelated", "renamed")])?;
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.probe(&[Frame::Settled("none".to_owned())])?;
    outbox.sync()?;
    let rewrite = wrong(&outbox, &|_| "two")?;
    let unread = copies.saturating_sub(readable(&outbox).0);
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n / 2, each, "three"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let pinned = outbox.pin();
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let latest = outbox.latest("probe")?;
    let mut older = Vec::new();
    while let Some(keep) = items.next()? {
        if let Keep::Row { table, id, .. } = keep {
            let extent = items.done()?;
            if latest.get(&(table, id)) != Some(&extent.0) {
                older.push(extent);
            }
        }
    }
    let half = n / 2;
    outbox.shelve(&pinned, "probe", &older);
    outbox.probe(&[])?;
    drop(pinned);
    outbox.sync()?;
    let moved = wrong(&outbox, &|row| if row < half { "three" } else { "two" })?;
    Ok((rewrite, moved, unread))
}

/// docs/spec/storage/outbox.md, Rewritten
struct Sectored {
    file: Arc<dyn lsm::File>,
    writes: Arc<std::sync::atomic::AtomicUsize>,
    cut: usize,
}

impl Sectored {
    const SECTOR: u64 = 512;

    fn gone(&self) -> bool {
        self.writes.load(std::sync::atomic::Ordering::Acquire) > self.cut
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn failure() -> lsm::Error {
        lsm::Error::Io {
            file: "outbox".to_owned(),
            detail: "the probe's power cut".to_owned(),
        }
    }
}

impl lsm::File for Sectored {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        let write = self
            .writes
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if write < self.cut {
            return self.file.write(at, bytes);
        }
        if write == self.cut {
            let from = at / Self::SECTOR * Self::SECTOR;
            let to = (at + bytes.len() as u64).div_ceil(Self::SECTOR) * Self::SECTOR;
            let garbage = vec![0xA5; usize::try_from(to - from).unwrap_or(0)];
            self.file.write(from, &garbage)?;
        }
        Err(Self::failure())
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        if self.gone() {
            return Err(Self::failure());
        }
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        if self.gone() {
            return Err(Self::failure());
        }
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        if self.gone() {
            return Err(Self::failure());
        }
        self.file.truncate(size)
    }
}

/// docs/spec/storage/outbox.md, Rewritten, Current
pub fn rewritten_torn(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "rewritten_torn", &|file| file)?, keyed())?;
    for at in 0..n {
        outbox.probe(&[marked(at)])?;
    }
    outbox.sync()?;
    let current = outbox.current;
    drop(outbox);
    let names = names("rewritten_torn");
    let image = |names: &[String; 4]| -> Result<Vec<Vec<u8>>, StorageError> {
        names
            .iter()
            .map(|name| {
                let file = lsm::Io::open(&memory, name).map_err(io)?;
                let mut bytes = vec![0; usize::try_from(file.size().map_err(io)?).unwrap_or(0)];
                file.read(0, &mut bytes).map_err(io)?;
                Ok(bytes)
            })
            .collect()
    };
    let laid = image(&names)?;
    let (mut cuts, mut lost) = (0, [0; 2]);
    for (copy, lost) in lost.iter_mut().enumerate() {
        let mut torn = laid.clone();
        if let Some(byte) = torn[current].get_mut(copy * COPY + 20) {
            *byte ^= 0x40;
        }
        let mut cut = 0;
        loop {
            for (name, bytes) in names.iter().zip(&torn) {
                let file = lsm::Io::open(&memory, name).map_err(io)?;
                file.truncate(0).map_err(io)?;
                file.write(0, bytes).map_err(io)?;
            }
            let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let sectored = probed(&memory, "rewritten_torn", &|file| {
                Arc::new(Sectored {
                    file,
                    writes: Arc::clone(&writes),
                    cut,
                })
            })?;
            if Outbox::open(sectored, keyed()).is_ok() {
                break;
            }
            cuts += 1;
            cut += 1;
            let file = lsm::Io::open(&memory, &names[current]).map_err(io)?;
            *lost += u64::from(Header::read(file.as_ref(), &keyed())?.header().is_none());
        }
    }
    Ok((cuts, lost[0], lost[1]))
}

pub fn resynced(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, _) = armed(&memory, "resynced")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let shelf = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        shelf.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    flip(shelf.as_ref(), at, 0x40)?;
    let (reached, _, _) = readable(&outbox);
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    while items.next()?.is_some() {}
    let mut found = 0;
    let mut scanned = 0;
    for &(from, length) in &items.damaged {
        let mut bytes = vec![0; usize::try_from(length).unwrap_or(0)];
        shelf.read(from, &mut bytes).map_err(io)?;
        scanned += length;
        let sealing = outbox.sealing(Place::Kept(Outbox::kept(outbox.index.kept.file)));
        let mut cursor = 0;
        while cursor + AROUND < bytes.len() {
            let size = u32::from_be_bytes([
                bytes[cursor],
                bytes[cursor + 1],
                bytes[cursor + 2],
                bytes[cursor + 3],
            ]) as usize;
            let payload = cursor + HEAD;
            let holds = size > 0 && payload + size + TAG <= bytes.len() && {
                let mut nonce = [0; NONCE];
                nonce.copy_from_slice(&bytes[cursor + 4..payload]);
                let mut opened = bytes[payload..payload + size].to_vec();
                sealing.cipher.open(
                    &sealing.data(from + cursor as u64),
                    &nonce,
                    &mut opened,
                    &bytes[payload + size..payload + size + TAG],
                ) && Keep::decode(&opened, "probe", true).is_ok()
            };
            if holds {
                found += 1;
                cursor = payload + size + TAG;
            } else {
                cursor += 1;
            }
        }
    }
    Ok((reached, found, scanned))
}

/// docs/spec/storage/outbox.md, Renames
pub fn unread_page(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unread", &|file| file)?;
    let unread = Unread::new(&all[2], 0, u64::MAX);
    let mut outbox = Outbox::open(unread.files(&all), keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    unread.fail(true);
    let (mut at, mut refused) = (0, 0);
    for _ in 0..256 {
        churned(&mut outbox, &mut at, &mut refused);
    }
    unread.fail(false);
    outbox.sync()?;
    let read = readable(&outbox).0;
    drop(outbox);
    let outbox = Outbox::open(unread.files(&all), keyed())?;
    let size = n as u64;
    Ok((
        refused,
        size.saturating_sub(read),
        size.saturating_sub(readable(&outbox).1),
    ))
}

const MARK: &str = "plainmarkxyzzy";

fn marked(at: usize) -> Frame {
    let mut value = Object::new();
    value.insert("secret", Value::String(format!("{MARK}{at}")));
    Frame::call(
        format!("call{at:06}"),
        "probe".to_owned(),
        "probe:write",
        &probe_args(&[("secret", &format!("{MARK}{at}"))]),
        &[],
        &[Image::Value {
            table: "drafts".to_owned(),
            row_id: format!("row{at:06}"),
            value: Value::Object(value),
            collaborative: Vec::new(),
            creation_time: 1.0,
        }],
        None,
        crate::probe::CLAIM,
    )
}

fn plain(files: &[&Arc<dyn lsm::File>]) -> Result<u64, StorageError> {
    let mut found = 0;
    for file in files {
        let size = usize::try_from(file.size().map_err(io)?).unwrap_or(0);
        let mut bytes = vec![0; size];
        file.read(0, &mut bytes).map_err(io)?;
        found += bytes
            .windows(MARK.len())
            .filter(|window| *window == MARK.as_bytes())
            .count() as u64;
    }
    Ok(found)
}

fn replayed(outbox: &mut Outbox) -> Result<u64, StorageError> {
    let mut read = 0;
    for id in outbox.ids("probe")? {
        let Some(carried) = outbox.read(&id)? else {
            continue;
        };
        let named = |value: &Value| {
            matches!(value, Value::Object(fields)
                if matches!(fields.get("secret"), Some(Value::String(text)) if text.starts_with(MARK)))
        };
        let image =
            matches!(carried.images.as_slice(), [Image::Value { value, .. }] if named(value));
        read += u64::from(named(&carried.args) && image);
    }
    Ok(read)
}

/// docs/spec/storage/outbox.md, Key, Frame
#[derive(Default)]
pub struct Sealed {
    pub plain: u64,
    pub bytes: u64,
    pub frames: u64,
    pub kept: u64,
    pub seals: u64,
    pub opens: u64,
    pub calls: u64,
    pub rows: u64,
    pub foreign: u64,
    pub owned: u64,
    /// docs/spec/storage/outbox.md, Rot
    pub rotted: u64,
    pub headless: u64,
}

/// docs/spec/storage/outbox.md, Key, Frame
pub fn sealed(n: usize) -> Result<Sealed, StorageError> {
    use lsm::counted::AEAD;
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "sealed", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut report = Sealed::default();
    outbox.probe(&[])?;
    let (before, _) = AEAD.read();
    let mut middle = 0;
    for at in 0..n {
        let from = outbox.end.max(FRAMES as u64);
        if at == n / 2 {
            middle = from;
        }
        outbox.probe(&[marked(at)])?;
        report.bytes += outbox.end - from;
    }
    report.frames = 2 * n as u64;
    report.seals = AEAD.read().0 - before;
    outbox.keep_begin()?;
    let from = outbox.filled[outbox.index.kept.file];
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, MARK))?;
    report.kept = outbox.filled[outbox.index.kept.file] - from;
    outbox.keep_end()?;
    outbox.sync()?;
    let [first, second] = &outbox.files;
    let [kept, other] = &outbox.shelves;
    report.plain = plain(&[first, second, kept, other])?;
    let calls = Arc::clone(first);
    drop(outbox);
    let (_, before) = AEAD.read();
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.calls = replayed(&mut outbox)?;
    report.opens = AEAD.read().1 - before;
    report.rows = readable(&outbox).0;
    drop(outbox);
    let other = Arc::new(Cipher::beside(&lsm::Key::new([9; 32], [1; 32])));
    let mut outbox = Outbox::open(files()?, other)?;
    report.foreign = replayed(&mut outbox)? + readable(&outbox).0;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.owned = replayed(&mut outbox)?;
    drop(outbox);
    flip(calls.as_ref(), middle + HEAD as u64 + 2, 0x40)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.rotted = replayed(&mut outbox)?;
    drop(outbox);
    for copy in [0, COPY as u64] {
        flip(calls.as_ref(), copy + (SEALED_HEADER - 1) as u64, 0x40)?;
    }
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.headless = replayed(&mut outbox)?;
    Ok(report)
}

struct Unread {
    file: Arc<dyn lsm::File>,
    from: u64,
    to: u64,
    failing: std::sync::atomic::AtomicBool,
    transient: std::sync::atomic::AtomicU64,
}

impl Unread {
    fn new(file: &Arc<dyn lsm::File>, from: u64, to: u64) -> Arc<Self> {
        Arc::new(Self {
            file: Arc::clone(file),
            from,
            to,
            failing: std::sync::atomic::AtomicBool::new(false),
            transient: std::sync::atomic::AtomicU64::new(0),
        })
    }

    fn files(self: &Arc<Self>, all: &[Arc<dyn lsm::File>; 4]) -> [Arc<dyn lsm::File>; 4] {
        self.at(all, 2)
    }

    fn at(
        self: &Arc<Self>,
        all: &[Arc<dyn lsm::File>; 4],
        index: usize,
    ) -> [Arc<dyn lsm::File>; 4] {
        std::array::from_fn(|file| {
            if file == index {
                Arc::clone(self) as Arc<dyn lsm::File>
            } else {
                Arc::clone(&all[file])
            }
        })
    }

    fn fail(&self, failing: bool) {
        self.failing
            .store(failing, std::sync::atomic::Ordering::Release);
    }
}

impl lsm::File for Unread {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        let reaches = at < self.to && at + buffer.len() as u64 > self.from;
        if reaches
            && (self.failing.load(std::sync::atomic::Ordering::Acquire)
                || Faults::spent(&self.transient))
        {
            return Err(Faults::failure());
        }
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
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

/// docs/spec/storage/outbox.md, Renames
pub fn misbound(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "misbound", &|file| file)?;
    let unread = Unread::new(&all[2], 0, u64::MAX);
    let mut outbox = Outbox::open(unread.files(&all), keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut refused = u64::from(
        outbox
            .probe(&[Frame::Bound {
                identity: "probe".to_owned(),
                pairs: vec![("minted".to_owned(), "hosted".to_owned())],
            }])
            .is_err(),
    );
    unread
        .transient
        .store(1, std::sync::atomic::Ordering::Release);
    let (epoch, mut at) = (outbox.epoch, 0);
    while outbox.epoch == epoch {
        if at > 10_000 {
            return Err(unreadable("the probe's appends never compacted"));
        }
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(unread.files(&all), keyed())?;
    Ok((refused, readable(&outbox).1))
}

/// docs/spec/storage/outbox.md, Damaged
pub fn misjoined(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "misjoined", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, "minted"))?;
    outbox.keep_rows("other", "drafts", &drafts(1, 64, "minted"))?;
    outbox.keep_rows("probe", "notes", &drafts(n, 64, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    flip(file.as_ref(), at, 0x40)?;
    let before = readable(&outbox).0;
    let kept = outbox.index.kept.clone();
    let moved = outbox.move_runs(&kept)?;
    outbox.naming = Some(moved);
    outbox.probe(&[])?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok((before, readable(&outbox).0))
}

/// docs/spec/storage/outbox.md, Version
pub fn guessed(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "guessed", &|file| file)?, keyed())?;
    for at in 0..n {
        outbox.probe(&[marked(at)])?;
    }
    outbox.sync()?;
    outbox.rows()?;
    outbox.compact()?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    let header = Header::read(file.as_ref(), &outbox.cipher)?
        .header()
        .ok_or_else(|| unreadable("the probe's compaction left no header"))?;
    let form = outbox.sealing(Place::Calls(outbox.epoch));
    let region = FRAMES as u64 + header.region;
    let mut reader = Reader::new(file, form, FRAMES as u64, region);
    let mut sum = lsm::Accumulator::new();
    while let Some(frame) = reader.frame()? {
        sum.feed(frame.bytes);
    }
    Ok(u64::from(sum.finish() == header.sum))
}

fn sealed_at(file: &dyn lsm::File, index: usize) -> Result<u64, StorageError> {
    let mut at = 0;
    for _ in 0..index {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    Ok(at)
}

fn compacted_once(outbox: &mut Outbox) -> Result<u64, StorageError> {
    let (epoch, mut at, mut refused) = (outbox.epoch, 0, 0);
    while outbox.epoch == epoch {
        if at > 10_000 {
            return Err(unreadable("the probe's appends never compacted"));
        }
        churned(outbox, &mut at, &mut refused);
    }
    Ok(refused)
}

/// docs/spec/storage/outbox.md, Renames
pub fn rejoined(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rejoined", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    flip(file.as_ref(), sealed_at(file.as_ref(), n / 2)?, 0x40)?;
    let mut refused = u64::from(
        outbox
            .probe(&[bound_to("probe", "minted", "hosted")])
            .is_err(),
    );
    refused += compacted_once(&mut outbox)?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok((refused, readable(&outbox).1))
}

/// docs/spec/storage/outbox.md, Kept
pub fn rekept(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rekept", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    flip(file.as_ref(), sealed_at(file.as_ref(), 1)?, 0x40)?;
    let pinned = outbox.pin();
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let mut restored = Vec::new();
    while items.next()?.is_some() {
        restored.push(items.done()?);
    }
    outbox.shelve(&pinned, "probe", &restored);
    outbox.probe(&[])?;
    drop(pinned);
    outbox.sync()?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "notes", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(readable(&outbox).0)
}

/// docs/spec/storage/outbox.md, Current
#[derive(Default)]
pub struct Unopened {
    pub refused: u64,
    pub lost: u64,
    pub revived: u64,
}

/// docs/spec/storage/outbox.md, Current
pub fn unopened(n: usize, place: u8) -> Result<Unopened, StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unopened", &|file| file)?;
    let mut outbox = Outbox::open(all.clone(), keyed())?;
    let mut starts = Vec::with_capacity(n);
    for at in 0..n {
        starts.push(outbox.probe(&[marked(at)])?);
    }
    outbox.sync()?;
    if place == 0 {
        outbox.rows()?;
        outbox.compact()?;
        outbox.sync()?;
    }
    let current = outbox.current;
    drop(outbox);
    let (from, held) = match place {
        0 => (FRAMES as u64 + 10, n),
        1 => (starts.get(n / 2).copied().unwrap_or_default() + 10, n / 2),
        _ => (0, n),
    };
    let unread = Unread::new(&all[current], from, from + 1);
    unread.fail(true);
    let mut report = Unopened::default();
    let Ok(mut outbox) = Outbox::open(unread.at(&all, current), keyed()) else {
        report.refused = 1;
        return Ok(report);
    };
    trust(&mut outbox)?;
    for at in 0..held {
        report.lost += u64::from(!outbox.holds(&format!("call{at:06}"))?);
    }
    outbox.order()?;
    outbox.probe(&[Frame::Settled("call000000".to_owned())])?;
    outbox.sync()?;
    drop(outbox);
    unread.fail(false);
    let mut outbox = Outbox::open(unread.at(&all, current), keyed())?;
    trust(&mut outbox)?;
    report.revived = u64::from(outbox.holds("call000000")?);
    Ok(report)
}

/// docs/spec/storage/outbox.md, Left
fn trust(outbox: &mut Outbox) -> Result<(), StorageError> {
    outbox.upgrade()?;
    outbox.rejoin()?;
    outbox.order()?;
    Ok(())
}

/// docs/spec/storage/outbox.md, Left
#[derive(Default)]
pub struct Unjoined {
    pub refused: u64,
    pub missing: u64,
    pub lost: u64,
    pub revived: u64,
    pub twice: u64,
    pub again: u64,
    pub compacted: u64,
}

/// docs/spec/storage/outbox.md, Left
pub fn unjoined(n: usize, place: u8) -> Result<Unjoined, StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unjoined", &|file| file)?;
    let mut outbox = Outbox::open(all.clone(), keyed())?;
    let mut starts = Vec::with_capacity(2 * n);
    for at in 0..n {
        starts.push(outbox.probe(&[marked(at)])?);
    }
    outbox.sync()?;
    let (total, held) = if place == 0 {
        (n, n / 2)
    } else {
        outbox.rows()?;
        outbox.compact()?;
        outbox.sync()?;
        for at in n..2 * n {
            starts.push(outbox.probe(&[marked(at)])?);
        }
        outbox.sync()?;
        (2 * n, n)
    };
    let id = |at: usize| format!("call{at:06}");
    let current = outbox.current;
    drop(outbox);
    let (from, to) = match place {
        0 => {
            let at = starts.get(n / 2).copied().unwrap_or_default() + 10;
            (at, at + 1)
        }
        1 => (FRAMES as u64 + 10, FRAMES as u64 + 11),
        _ => (0, FRAMES as u64),
    };
    let unread = Unread::new(&all[current], from, to);
    unread.fail(true);
    let files = || unread.at(&all, current);
    let mut report = Unjoined::default();
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused = 1;
        return Ok(report);
    };
    trust(&mut outbox)?;
    for at in 0..held {
        report.missing += u64::from(!outbox.holds(&id(at))?);
    }
    report.compacted = u64::from(
        !outbox
            .compact_held()
            .is_err_and(|error| error.code() == "EMBEDDED_STORAGE"),
    );
    let again = id(total - 2);
    outbox.probe(&[Frame::Settled(id(0))])?;
    outbox.probe(&[marked(total - 2)])?;
    outbox.probe(&[Frame::Settled(again.clone())])?;
    outbox.sync()?;
    drop(outbox);
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused += 1;
        return Ok(report);
    };
    trust(&mut outbox)?;
    outbox.sync()?;
    drop(outbox);
    unread.fail(false);
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused += 1;
        return Ok(report);
    };
    trust(&mut outbox)?;
    for at in (1..total).filter(|at| *at != total - 2) {
        report.lost += u64::from(!outbox.holds(&id(at))?);
    }
    report.revived = u64::from(outbox.holds(&id(0))?);
    report.twice = u64::from(outbox.holds(&again)?);
    let live = outbox.ids("probe")?;
    outbox.probe(&live.into_iter().map(Frame::Settled).collect::<Vec<_>>())?;
    outbox.sync()?;
    drop(outbox);
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused += 1;
        return Ok(report);
    };
    trust(&mut outbox)?;
    report.again = outbox.ids("probe")?.len() as u64;
    Ok(report)
}

/// docs/spec/storage/outbox.md, Compact
pub fn unretired(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "unretired", &|file| file)?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let pinned = outbox.pin();
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let mut restored = Vec::new();
    while items.next()?.is_some() {
        restored.push(items.done()?);
    }
    outbox.shelve(&pinned, "probe", &restored);
    outbox.probe(&[])?;
    drop(pinned);
    outbox.order()?;
    Ok(outbox.shelves[0].size().map_err(io)? + outbox.shelves[1].size().map_err(io)?)
}

/// docs/spec/storage/outbox.md, Current, Compact: half of `n` kept rows restored, the rest copied
/// to the other kept file by a compaction and fenced, the new region rotted and the outbox
/// reopened: the kept rows the file of calls the compaction left behind names that read at the
/// open, and after one more fence.
pub fn fallen(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "fallen", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let pinned = outbox.pin();
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let (mut restored, mut index) = (Vec::new(), 0);
    while items.next()?.is_some() {
        index += 1;
        if index % 2 == 0 {
            restored.push(items.done()?);
        }
    }
    outbox.shelve(&pinned, "probe", &restored);
    outbox.probe(&[])?;
    drop(pinned);
    outbox.sync()?;
    let kept = (n - restored.len()) as u64;
    let (from, mut at, mut refused) = (outbox.kept_now().file, 0, 0);
    while outbox.kept_now().file == from {
        if at > 10_000 {
            return Err(unreadable(
                "the probe's compactions never copied the kept file",
            ));
        }
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.sync()?;
    let current = Arc::clone(&outbox.files[outbox.current]);
    flip(current.as_ref(), FRAMES as u64 + AROUND as u64, 0x40)?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let opened = readable(&outbox).0;
    outbox.sync()?;
    outbox.probe(&[])?;
    outbox.sync()?;
    Ok((
        kept.saturating_sub(opened) + refused,
        kept.saturating_sub(readable(&outbox).0),
    ))
}

struct Faults;

impl Faults {
    fn spent(left: &std::sync::atomic::AtomicU64) -> bool {
        let now = left.load(std::sync::atomic::Ordering::Acquire);
        if now == 0 {
            return false;
        }
        left.store(now - 1, std::sync::atomic::Ordering::Release);
        now == 1
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn failure() -> lsm::Error {
        lsm::Error::Full {
            file: "outbox".to_owned(),
            detail: "no space left on device".to_owned(),
        }
    }
}

/// docs/spec/storage/outbox.md, Current
pub fn mixed() -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "mixed", &|file| file);
    let call = |id: &str| {
        Frame::call(
            id.to_owned(),
            "probe".to_owned(),
            "probe:write",
            &Value::Object(Object::new()),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[call("calla"), call("callb"), call("callc")])?;
    outbox.sync()?;
    let durable = images(&outbox)?;
    outbox.rows()?;
    outbox.compact()?;
    let laid = Arc::clone(&outbox.files[outbox.current]);
    let mut first = vec![0; usize::try_from(laid.size().map_err(io)?).unwrap_or(0)];
    laid.read(0, &mut first).map_err(io)?;
    power_cut(&outbox, &durable)?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[Frame::Settled("callb".to_owned()), call("calld")])?;
    outbox.sync()?;
    outbox.rows()?;
    outbox.compact()?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    let region = outbox.end - FRAMES as u64;
    drop(outbox);
    let each = usize::try_from(region / 3).unwrap_or(0);
    let second = FRAMES + each;
    let kept = first
        .get(second..second + each)
        .ok_or_else(|| unreadable("the probe's first lay is short"))?;
    file.write(second as u64, kept).map_err(io)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    let revived = u64::from(outbox.holds("callb")?);
    let mut lost = 0;
    for id in ["calla", "callc", "calld"] {
        lost += u64::from(!outbox.holds(id)?);
    }
    Ok((revived, lost))
}

pub type Measure<'a> = dyn FnMut(
        &'static str,
        &'static lsm::counted::Counts,
        &mut dyn FnMut() -> Result<(), StorageError>,
    ) -> Result<(), StorageError>
    + 'a;

pub fn tails(held: usize, rounds: usize, measure: &mut Measure<'_>) -> Result<(), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "tails", counts)?, keyed())?;
    let call = |name: &str| {
        Frame::call(
            name.to_owned(),
            "probe".to_owned(),
            "notes:editTitle",
            &probe_args(&[("id", name), ("title", "a title being typed")]),
            &[],
            &[],
            None,
            crate::probe::CLAIM,
        )
    };
    for at in 0..held {
        outbox.probe(&[call(&format!("held{at:08}"))])?;
        outbox.reserve()?;
    }
    outbox.synced()?;
    for at in 0..rounds {
        let id = format!("call{at:08}");
        for frame in [call(&id), Frame::Settled(id.clone())] {
            measure("append", counts, &mut || {
                outbox.probe(std::slice::from_ref(&frame)).map(drop)
            })?;
            measure("step", counts, &mut || outbox.reserve().map(drop))?;
        }
    }
    Ok(())
}
