//! `bench-store trace <trace.json> [plain | mark <out.json>]`: the outbox domain's Rust port. It replays a trace
//! `lake exe oracle outbox gen` drew on the real store, on disk under
//! `$TMPDIR/device-harness/`, and prints the line `lake exe oracle outbox check` prints for each
//! op (`lean/Oracle/Outbox.lean`), each with the `cost` the op took: the bytes and operations the
//! store's files took (`storage::FILES`) and the engine's read counters (`lsm::Counters`), a
//! reopen's each named `reopen <counter>`.
//!
//! A call is a replicated insert (`notes:put`), its answer the deployment's `applied` settlement,
//! a sync a fence; a reopen closes and opens the store, replays each call its outbox carried, as
//! the core's carry does, fences, and lists the queue in commit order. The faults are applied to
//! the store's files between a close and an open:
//!
//! - a power cut (`cut k torn`) writes back the files as they stood after the `k`th append past
//!   the last durable point (a fence, or a reopen's), and with `torn` the next append's bytes half
//!   landed in each file it wrote: an image a power cut that kept every write in order up to there
//!   leaves (docs/spec/storage/outbox.md, Cut, Tail);
//! - rot (`rot`) takes the files as they stand, unclosed, and flips the first payload byte of the
//!   last frame but one of the current file of calls (docs/spec/storage/outbox.md, Rot); the last
//!   two appends must have written those two frames into the one file, else the line says
//!   `compacted`;
//! - a full disk (`full`) refuses every write longer than a byte (`lsm::counted::Counts::fill`)
//!   until `free`, which reopens.
//!
//! - a `compact` op says the append before it compacted the file of calls, so its frame alone
//!   lies past the region (docs/spec/storage/outbox.md, Compact); its line says `uncompacted`
//!   when the store did not.
//!
//! - an answer to a call whose push the store does not hold (`ack c` after a cut or a rot took its
//!   call, or a second one) appends nothing and says `absent` (docs/spec/storage/outbox.md,
//!   Stale).
//!
//! `plain`, the control, skips the replay of the carried calls: a store that loses what its
//! emptied open left to the outbox. `mark` writes the trace to `out.json` with a `compact` op
//! after each append that compacted, the trace the oracle and the port compare on: when a store
//! compacts is its own byte count, which no op of the drawn trace fixes.
//!
//! The marks are annotations: a `compact` op is checked against what the store did and drives
//! nothing, and a cut's image is taken after the appends that happened, not the ops that asked
//! for one, so the marking pass and the compare pass run the store identically and the marks
//! the first wrote are what the second meets.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value as Json, json};
use storage::{EmbeddedStore, StorageError};

use crate::fixture::fresh;
use crate::scale::store::damage::{applied, io, put};
use crate::scale::store::notes;
use crate::scale::store::notes::NOTES;

enum Op {
    Call(usize),
    Ack(usize),
    Sync,
    Cut(usize, bool),
    Rot,
    Full,
    Free,
    Reopen,
    Compact,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invariant(what: &str) -> StorageError {
    StorageError::Invariant(what.to_owned())
}

fn decode(trace: &Json) -> Result<Vec<Op>, StorageError> {
    let ops = trace
        .get("ops")
        .and_then(Json::as_array)
        .ok_or_else(|| invariant("the trace holds no ops"))?;
    let nat = |op: &[Json], at: usize| {
        op.get(at)
            .and_then(Json::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| invariant("an op's count is not a number"))
    };
    ops.iter()
        .map(|op| {
            let op = op
                .as_array()
                .ok_or_else(|| invariant("an op is not an array"))?;
            match op.first().and_then(Json::as_str) {
                Some("call") => Ok(Op::Call(nat(op, 1)?)),
                Some("ack") => Ok(Op::Ack(nat(op, 1)?)),
                Some("sync") => Ok(Op::Sync),
                Some("cut") => Ok(Op::Cut(
                    nat(op, 1)?,
                    op.get(2).and_then(Json::as_bool).unwrap_or(false),
                )),
                Some("rot") => Ok(Op::Rot),
                Some("full") => Ok(Op::Full),
                Some("free") => Ok(Op::Free),
                Some("reopen") => Ok(Op::Reopen),
                Some("compact") => Ok(Op::Compact),
                _ => Err(invariant("an op the outbox domain does not name")),
            }
        })
        .collect()
}

/// The store's files, by path, as they stand.
type Image = BTreeMap<PathBuf, Vec<u8>>;

fn image(dir: &Path) -> Result<Image, StorageError> {
    let mut files = Image::new();
    for entry in std::fs::read_dir(dir).map_err(|error| io(&error))? {
        let path = entry.map_err(|error| io(&error))?.path();
        files.insert(
            path.clone(),
            std::fs::read(&path).map_err(|error| io(&error))?,
        );
    }
    Ok(files)
}

fn restore(dir: &Path, files: &Image) -> Result<(), StorageError> {
    for entry in std::fs::read_dir(dir).map_err(|error| io(&error))? {
        let path = entry.map_err(|error| io(&error))?.path();
        if !files.contains_key(&path) {
            std::fs::remove_file(&path).map_err(|error| io(&error))?;
        }
    }
    for (path, bytes) in files {
        std::fs::write(path, bytes).map_err(|error| io(&error))?;
    }
    Ok(())
}

/// `before` with the first half of the frame the append after it laid at the end of the current
/// file of calls landed, and nothing else the append wrote: a power cut keeps writes only in the
/// order the store made them, so a later write (a manifest past the outbox's order, a compaction's
/// header) cannot land while the frame before it tore. An append that compacted tore at its first
/// byte, so the image is `before`.
fn torn(before: &Image, after: &Image) -> Image {
    let mut image = before.clone();
    let newest = |files: &Image| {
        files
            .iter()
            .filter(|(path, _)| {
                path.to_string_lossy()
                    .rsplit_once("-outbox-")
                    .is_some_and(|(_, at)| at == "0" || at == "1")
            })
            .filter_map(|(path, bytes)| {
                let epoch = u64::from_be_bytes(bytes.get(12..20)?.try_into().ok()?);
                Some((path.clone(), epoch))
            })
            .max_by_key(|(_, epoch)| *epoch)
    };
    let current = newest(after);
    if current.is_none() || current != newest(before) {
        return image;
    }
    let Some((path, _)) = current else {
        return image;
    };
    let (Some(laid), Some(held)) = (after.get(&path), image.get_mut(&path)) else {
        return image;
    };
    let Some(&start) = frames(laid).last() else {
        return image;
    };
    let length = laid
        .get(start..start + 4)
        .and_then(|length| <[u8; 4]>::try_from(length).ok())
        .map_or_default(|length| u32::from_be_bytes(length) as usize);
    let end = (start + (4 + lsm::NONCE + length + lsm::TAG) / 2).min(laid.len());
    if held.len() < end {
        held.resize(end, 0);
    }
    held[start..end].copy_from_slice(&laid[start..end]);
    image
}

/// The current file of calls beside the store at `path`, the one whose header names the later
/// epoch, and its epoch.
fn current(path: &str) -> Result<(String, u64), StorageError> {
    (0..2)
        .map(|at| format!("{path}-outbox-{at}"))
        .filter_map(|file| {
            let bytes = std::fs::read(&file).ok()?;
            let epoch = u64::from_be_bytes(bytes.get(12..20)?.try_into().ok()?);
            Some((file, epoch))
        })
        .max_by_key(|(_, epoch)| *epoch)
        .ok_or_else(|| invariant("the store holds no file of calls"))
}

/// Where each frame of the file of calls `bytes` starts (docs/spec/storage/outbox.md, Frame).
fn frames(bytes: &[u8]) -> Vec<usize> {
    let mut frames = Vec::new();
    let mut at = storage::FRAMES;
    while let Some(length) = bytes
        .get(at..at + 4)
        .and_then(|length| <[u8; 4]>::try_from(length).ok())
        .map(u32::from_be_bytes)
        .filter(|&length| length > 0)
    {
        frames.push(at);
        at += 4 + lsm::NONCE + length as usize + lsm::TAG;
    }
    frames
}

/// The ops from one durable point (the first open, a fence, a reopen, a rot that reopened) to the
/// next, and the images the cut ending them, if one does, is taken from: after the `k`th append
/// past the point, and with a torn append after the one following it. Appends are counted as
/// they happen, so an answer the store found absent, or an append a full disk withdrew, is none,
/// as in the model; a cut past every append keeps what the files hold.
#[derive(Default)]
struct Segment {
    cut: Option<(usize, bool)>,
    appends: usize,
    point: Option<Image>,
    next: Option<Image>,
}

impl Segment {
    /// The segment after op `from - 1`: the cut it ends in is the first before a fence, a reopen
    /// or a return of space, the store's files at `dir` the image of a cut keeping no append.
    fn new(ops: &[Op], from: usize, dir: &Path) -> Result<Self, StorageError> {
        let cut = ops
            .get(from..)
            .unwrap_or_default()
            .iter()
            .find_map(|op| match op {
                Op::Cut(k, torn) => Some(Some((*k, *torn))),
                Op::Sync | Op::Free | Op::Reopen => Some(None),
                _ => None,
            })
            .flatten();
        let point = match cut {
            Some((0, _)) => Some(image(dir)?),
            _ => None,
        };
        Ok(Self {
            cut,
            appends: 0,
            point,
            next: None,
        })
    }

    fn appended(&mut self, dir: &Path) -> Result<(), StorageError> {
        self.appends += 1;
        match self.cut {
            Some((k, _)) if self.appends == k => self.point = Some(image(dir)?),
            Some((k, true)) if self.appends == k + 1 => self.next = Some(image(dir)?),
            _ => {}
        }
        Ok(())
    }

    /// The image the cut ending the segment restores.
    fn image(self, dir: &Path) -> Result<Image, StorageError> {
        Ok(match (self.point, self.next) {
            (None, _) => image(dir)?,
            (Some(before), Some(after)) => torn(&before, &after),
            (Some(before), None) => before,
        })
    }
}

fn call(c: usize) -> String {
    format!("c{c}")
}

/// A sum of what each class of the store's files took.
fn files() -> lsm::counted::Tally {
    storage::FILES
        .read()
        .into_iter()
        .fold(lsm::counted::Tally::default(), |sum, class| {
            lsm::counted::Tally {
                writes: sum.writes + class.writes,
                bytes: sum.bytes + class.bytes,
                extends: sum.extends + class.extends,
                truncates: sum.truncates + class.truncates,
                syncs: sum.syncs + class.syncs,
                orders: sum.orders + class.orders,
                reads: sum.reads + class.reads,
                fetched: sum.fetched + class.fetched,
                sizes: sum.sizes + class.sizes,
            }
        })
}

struct Port {
    dir: PathBuf,
    path: String,
    entropy: value::Entropy,
    now: value::Time,
    plain: bool,
    store: Option<EmbeddedStore>,
    /// Rows a replay inserted, each minted past every call's.
    minted: usize,
    /// The file of calls and its epoch each of the last two appends left current.
    appended: [Option<(String, u64)>; 2],
    /// Whether the last op was an append that compacted.
    compacted: bool,
}

impl Port {
    fn open(dir: &Path, plain: bool) -> Result<Self, StorageError> {
        let path = fresh(dir, if plain { "trace-plain" } else { "trace" });
        let inputs = crate::fixture::inputs::Inputs::open(&path)?;
        let mut port = Self {
            dir: dir.join(if plain { "trace-plain" } else { "trace" }),
            path,
            entropy: value::Entropy::new(inputs.entropy),
            now: inputs.now,
            plain,
            store: None,
            minted: 1 << 40,
            appended: [None, None],
            compacted: false,
        };
        port.reopen()?;
        Ok(port)
    }

    fn store(&self) -> Result<&EmbeddedStore, StorageError> {
        self.store
            .as_ref()
            .ok_or_else(|| invariant("the port holds no store"))
    }

    fn close(&mut self) {
        if let Some(store) = self.store.take() {
            store.close().ok();
        }
    }

    /// Opens the store, carries its outbox's calls as the core does and fences: answers whether
    /// the open emptied the store, and the queue in commit order.
    fn reopen(&mut self) -> Result<(bool, Vec<usize>), StorageError> {
        self.close();
        let store = EmbeddedStore::open(
            &self.path,
            "selector",
            "identity",
            self.entropy.read(),
            crate::KEY,
            self.now,
        )?;
        store.migration().prepare(&notes())?;
        let emptied = store.emptied();
        for carried in store.outbox().carry()? {
            if self.plain {
                continue;
            }
            let inserts = carried
                .inserts
                .iter()
                .map(|_| {
                    self.minted += 1;
                    crate::fixture::minted(NOTES, self.minted)
                })
                .collect();
            store.outbox().replay(storage::Replayed {
                id: carried.id,
                id_paths: Vec::new(),
                inserts,
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
            })?;
        }
        store.outbox().carried()?;
        store.wal().fence_write()?;
        let mut queue = Vec::new();
        let mut previous: Option<(i64, String)> = None;
        while let Some(queued) = store
            .remote()
            .envelope()
            .after(previous.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
        {
            let id = queued.push.mutation_id;
            queue.push(
                id.strip_prefix('c')
                    .and_then(|c| c.parse().ok())
                    .ok_or_else(|| invariant("a queued push the trace did not call"))?,
            );
            previous = Some((queued.push.commit_seq, id));
        }
        self.store = Some(store);
        self.appended = [None, None];
        Ok((emptied, queue))
    }

    fn appended(&mut self) -> Result<(), StorageError> {
        let [_, last] = std::mem::take(&mut self.appended);
        self.appended = [last, Some(current(&self.path)?)];
        Ok(())
    }

    fn answered(&mut self, done: bool, was: u64) -> Result<&'static str, StorageError> {
        if !done {
            return Ok("refused");
        }
        self.appended()?;
        self.compacted = self.appended[1].as_ref().map(|(_, epoch)| *epoch) != Some(was);
        Ok("ok")
    }

    fn rot(&mut self) -> Result<Option<&'static str>, StorageError> {
        let now = current(&self.path)?;
        if self
            .appended
            .iter()
            .any(|appended| appended.as_ref() != Some(&now))
        {
            return Ok(Some("compacted"));
        }
        let files = image(&self.dir)?;
        self.close();
        restore(&self.dir, &files)?;
        let mut bytes = std::fs::read(&now.0).map_err(|error| io(&error))?;
        let spans = frames(&bytes);
        let Some(&frame) = spans.len().checked_sub(2).and_then(|at| spans.get(at)) else {
            return Ok(Some("unframed"));
        };
        if let Some(byte) = bytes.get_mut(frame + 4 + lsm::NONCE) {
            *byte ^= 0xff;
        }
        std::fs::write(&now.0, &bytes).map_err(|error| io(&error))?;
        Ok(None)
    }

    /// Op `step`'s line, its `cost` beside it.
    fn step(&mut self, step: usize, op: &Op, cut: Option<Image>) -> Result<Json, StorageError> {
        let before = files();
        let counted = self.store()?.maintenance().counters();
        let compacted = std::mem::take(&mut self.compacted);
        let was = match op {
            Op::Call(_) | Op::Ack(_) => current(&self.path)?.1,
            _ => 0,
        };
        let mut line = match op {
            Op::Call(c) => {
                let done = put(self.store()?, &call(*c), *c).is_ok();
                json!({ "step": step, "call": c, "answered": self.answered(done, was)? })
            }
            Op::Ack(c) => {
                let store = self.store()?;
                let answered = match store.remote().envelope().seq(&call(*c)) {
                    Ok(Some(seq)) => {
                        let done = applied(store, &call(*c), seq).is_ok();
                        self.answered(done, was)?
                    }
                    Ok(None) => "absent",
                    Err(_) => "refused",
                };
                json!({ "step": step, "ack": c, "answered": answered })
            }
            Op::Sync => {
                self.store()?.wal().fence_write()?;
                json!({ "step": step })
            }
            Op::Full => {
                storage::FILES.fill(1);
                json!({ "step": step })
            }
            Op::Cut(..) => {
                let files = cut.ok_or_else(|| invariant("no image for the cut"))?;
                self.close();
                restore(&self.dir, &files)?;
                self.reopened(step)?
            }
            Op::Rot => match self.rot()? {
                Some(error) => json!({ "step": step, "error": error }),
                None => self.reopened(step)?,
            },
            Op::Free => {
                storage::FILES.fill(0);
                self.reopened(step)?
            }
            Op::Reopen => self.reopened(step)?,
            Op::Compact if compacted => json!({ "step": step }),
            Op::Compact => json!({ "step": step, "error": "uncompacted" }),
        };
        let after = files();
        let reopens = matches!(op, Op::Cut(..) | Op::Rot | Op::Free | Op::Reopen);
        let engine = self.store()?.maintenance().counters();
        let since = if reopens {
            lsm::Counters::default()
        } else {
            counted
        };
        let calls = matches!(op, Op::Call(_)) && line["answered"] == "ok";
        let prefix = if reopens { "reopen " } else { "" };
        let mut cost = serde_json::Map::new();
        cost.insert("calls".to_owned(), json!(u64::from(calls)));
        cost.insert("reopens".to_owned(), json!(u64::from(reopens)));
        cost.insert("ended".to_owned(), json!(u64::from(self.store()?.ended())));
        for (name, count) in [
            ("written", after.bytes - before.bytes),
            ("writes", after.writes - before.writes),
            ("extends", after.extends - before.extends),
            ("syncs", after.syncs - before.syncs),
            ("read", after.fetched - before.fetched),
            ("reads", after.reads - before.reads),
            ("operations", engine.operations - since.operations),
            ("steps", engine.steps - since.steps),
            ("decoded", engine.decoded - since.decoded),
        ] {
            cost.insert(format!("{prefix}{name}"), json!(count));
        }
        let cost = Json::Object(cost);
        if let Json::Object(fields) = &mut line {
            fields.insert("cost".to_owned(), cost);
        }
        Ok(line)
    }

    fn reopened(&mut self, step: usize) -> Result<Json, StorageError> {
        let (emptied, live) = self.reopen()?;
        Ok(json!({ "step": step, "live": live, "emptied": emptied }))
    }
}

fn replay(path: &str, plain: bool, mark: Option<&str>) -> Result<(), StorageError> {
    let text = std::fs::read_to_string(path).map_err(|error| io(&error))?;
    let trace: Json =
        serde_json::from_str(&text).map_err(|error| StorageError::Invariant(error.to_string()))?;
    let ops = decode(&trace)?;
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join("outbox-trace");
    let mut port = Port::open(&dir, plain)?;
    let mut marked = Vec::new();
    let mut segment = Segment::new(&ops, 0, &port.dir)?;
    for (step, op) in ops.iter().enumerate() {
        let cut = match op {
            Op::Cut(..) => Some(std::mem::take(&mut segment).image(&port.dir)?),
            _ => None,
        };
        let line = port.step(step, op, cut)?;
        println!("{line}");
        if let Some(op) = trace["ops"].get(step) {
            marked.push(op.clone());
        }
        if port.compacted && !matches!(ops.get(step + 1), Some(Op::Compact)) {
            marked.push(json!(["compact"]));
        }
        let durable = match op {
            Op::Sync | Op::Cut(..) | Op::Free | Op::Reopen => true,
            Op::Rot => line.get("error").is_none(),
            _ => false,
        };
        if durable {
            segment = Segment::new(&ops, step + 1, &port.dir)?;
        } else if matches!(op, Op::Call(_) | Op::Ack(_)) && line["answered"] == "ok" {
            segment.appended(&port.dir)?;
        }
    }
    port.close();
    std::fs::remove_dir_all(&port.dir).ok();
    if let Some(out) = mark {
        let mut trace = trace;
        trace["ops"] = Json::Array(marked);
        std::fs::write(out, trace.to_string()).map_err(|error| io(&error))?;
    }
    Ok(())
}

pub fn run(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("usage: bench-store trace <trace.json> [plain | mark <out.json>]");
        return ExitCode::FAILURE;
    };
    let word = args.get(1).map(String::as_str);
    let mark = match word {
        Some("mark") => args.get(2).map(String::as_str),
        _ => None,
    };
    match replay(path, word == Some("plain"), mark) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("trace: {error}");
            ExitCode::FAILURE
        }
    }
}
