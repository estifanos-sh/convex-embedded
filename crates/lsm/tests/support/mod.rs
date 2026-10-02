#![allow(
    dead_code,
    reason = "shared by several test crates, each using a subset"
)]
//! Drawn engine histories for the laws: commits of writes, deletes and range deletions, fences,
//! checkpoints, bounded steps, ingests and reopens, over drawn options and files, with the model
//! each law states its reads against.
//!
//! The lane pass is derandomized; `HEGEL_SOAK` (set by `tool laws --long`) draws from
//! `HEGEL_SEED` with `HEGEL_CASES` cases and keeps failures in `HEGEL_DB`.

pub(crate) mod clock;
pub(crate) mod meter;

use std::collections::BTreeMap;
use std::env;
use std::ops::Bound;
use std::sync::Arc;

use hegel::generators as gs;
use hegel::{tuples, HealthCheck, Settings, TestCase};
use lsm::{Batch, Engine, FsIo, Io, MemoryIo, Options, Order, PoolIo, Row};

pub(crate) type Model = BTreeMap<Vec<u8>, Vec<u8>>;

/// The keys a history names: few enough that writes, deletes and ranges collide.
pub(crate) const KEYS: u8 = 48;

fn setting(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

pub(crate) fn settings(cases: u64) -> Settings {
    let settings = Settings::new().suppress_health_check([
        HealthCheck::FilterTooMuch,
        HealthCheck::TooSlow,
        HealthCheck::TestCasesTooLarge,
        HealthCheck::LargeInitialTestCase,
    ]);
    if env::var_os("HEGEL_SOAK").is_some() {
        settings
            .test_cases(setting("HEGEL_CASES", 10_000))
            .seed(
                env::var("HEGEL_SEED")
                    .ok()
                    .and_then(|seed| seed.parse().ok()),
            )
            .derandomize(false)
            .database(env::var("HEGEL_DB").ok())
    } else {
        settings
            .test_cases(setting("HEGEL_CASES", cases))
            .derandomize(true)
            .database(None)
    }
}

pub(crate) fn key(index: u8) -> Vec<u8> {
    format!("k{:02}", index % KEYS).into_bytes()
}

#[derive(Clone, Debug)]
pub(crate) enum Op {
    Write(Vec<u8>, Vec<u8>),
    Delete(Vec<u8>),
    Range(Vec<u8>, Vec<u8>),
}

impl Op {
    fn decode((kind, a, b): (u8, u8, u8)) -> Self {
        match kind % 8 {
            0..=4 => Self::Write(key(a), vec![a ^ b; usize::from(b) * 4]),
            5 | 6 => Self::Delete(key(a)),
            _ => Self::Range(key(a), key(b)),
        }
    }

    pub(crate) fn apply(&self, model: &mut Model) {
        match self {
            Self::Write(key, value) => {
                model.insert(key.clone(), value.clone());
            }
            Self::Delete(key) => {
                model.remove(key);
            }
            Self::Range(lower, upper) => model.retain(|key, _| key < lower || key >= upper),
        }
    }

    pub(crate) fn stage(&self, batch: &mut Batch) {
        match self {
            Self::Write(key, value) => batch.write(key.clone(), value.clone()),
            Self::Delete(key) => batch.delete(key.clone()),
            Self::Range(lower, upper) => batch.delete_range(lower.clone(), upper.clone()),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Step {
    Commit { ops: Vec<Op>, durable: bool },
    Flush,
    Checkpoint,
    Slice(usize),
    Ingest(Vec<Row>),
    Reopen { close: bool },
}

impl Step {
    fn decode((kind, a, ops): (u8, u8, Vec<(u8, u8, u8)>)) -> Self {
        match kind % 16 {
            0..=8 => Self::Commit {
                ops: ops.into_iter().map(Op::decode).collect(),
                durable: false,
            },
            9 | 10 => Self::Commit {
                ops: ops.into_iter().map(Op::decode).collect(),
                durable: true,
            },
            11 => Self::Flush,
            12 => Self::Checkpoint,
            13 => Self::Slice(256 << (a % 8)),
            14 => Self::Ingest(
                ops.into_iter()
                    .map(|(_, at, size)| (key(at), vec![at; usize::from(size) * 2]))
                    .collect::<Model>()
                    .into_iter()
                    .collect(),
            ),
            _ => Self::Reopen { close: a % 2 == 0 },
        }
    }

    /// Whether the step makes every commit before it durable once it returns.
    pub(crate) fn fences(&self) -> bool {
        match self {
            Self::Commit { durable, .. } => *durable,
            Self::Flush | Self::Checkpoint | Self::Ingest(_) => true,
            Self::Reopen { close } => *close,
            Self::Slice(_) => false,
        }
    }

    /// Whether the step changes what the store holds.
    pub(crate) fn changes(&self) -> bool {
        matches!(self, Self::Commit { .. } | Self::Ingest(_))
    }

    pub(crate) fn apply(&self, model: &mut Model) {
        match self {
            Self::Commit { ops, .. } => {
                for op in ops {
                    op.apply(model);
                }
            }
            Self::Ingest(rows) => model.extend(rows.iter().cloned()),
            _ => {}
        }
    }
}

/// Where a history's files live.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Files {
    Memory,
    /// Twelve slots over the memory files, as the browser keeps its OPFS handles.
    Pool,
    Directory,
}

/// A drawn history: the engine's options, its files, and its steps.
#[derive(Debug)]
pub(crate) struct History {
    pub(crate) options: Options,
    pub(crate) files: Files,
    pub(crate) steps: Vec<Step>,
}

impl History {
    /// `directory` admits a real directory among the files; a power cut needs memory.
    pub(crate) fn draw(tc: &TestCase, least: usize, most: usize, directory: bool) -> Self {
        let backlog = tc.draw(gs::sampled_from(vec![256u64, 4 * 1024, 8 * 1024 * 1024]));
        let cache = tc.draw(gs::sampled_from(vec![4 * 1024usize, 32 * 1024 * 1024]));
        let bound = tc.draw(gs::sampled_from(vec![4usize, 12]));
        let kinds = if directory { 3 } else { 2 };
        let files = match tc.draw(gs::integers::<u8>().max_value(kinds - 1)) {
            0 => Files::Memory,
            1 => Files::Pool,
            _ => Files::Directory,
        };
        let steps = tc
            .draw(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::vecs(tuples!(
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                    ))
                    .min_size(1)
                    .max_size(12),
                ))
                .min_size(least)
                .max_size(most),
            )
            .into_iter()
            .map(Step::decode)
            .collect();
        Self {
            options: Options {
                backlog,
                cache,
                files: bound,
            },
            files,
            steps,
        }
    }
}

/// The engine's files over `memory`: the memory files themselves, or a pool of twelve over them.
pub(crate) fn files(memory: &Arc<MemoryIo>, pooled: bool) -> Arc<dyn Io> {
    if !pooled {
        return Arc::clone(memory) as _;
    }
    let slots = (0..12)
        .map(|slot| memory.open(&format!("pool-{slot}")).expect("slot"))
        .collect();
    Arc::new(PoolIo::open(slots).expect("pool"))
}

/// A directory the test owns, removed when it drops.
pub(crate) struct Dir(pub std::path::PathBuf);

impl Dir {
    pub(crate) fn new() -> Self {
        let stamp = std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 0u8);
        Self(std::env::temp_dir().join(format!("lsm-{stamp:016x}")))
    }

    pub(crate) fn io(&self) -> Arc<dyn Io> {
        Arc::new(FsIo::open(&self.0).expect("dir"))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Runs `step` on `engine`, reopening it over `open` when the step says so.
pub(crate) fn run(engine: Arc<Engine>, step: &Step, open: &dyn Fn() -> Engine) -> Arc<Engine> {
    match step {
        Step::Commit { ops, durable } => {
            let mut batch = Batch::new();
            for op in ops {
                op.stage(&mut batch);
            }
            engine.commit(batch, *durable).expect("commit");
        }
        Step::Flush => engine.flush().expect("flush"),
        Step::Checkpoint => engine.checkpoint().expect("checkpoint"),
        Step::Slice(budget) => {
            engine.step(*budget).expect("step");
        }
        Step::Ingest(rows) => engine.ingest(rows.iter().cloned()).expect("ingest"),
        Step::Reopen { close } => {
            if *close {
                engine.close().expect("close");
            }
            drop(engine);
            return Arc::new(open());
        }
    }
    engine
}

pub(crate) fn content(engine: &Engine) -> Model {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .into_iter()
        .collect()
}
