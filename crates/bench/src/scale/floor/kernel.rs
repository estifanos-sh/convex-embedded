//! The core driven in process as a host drives it, each `Core::run` timed and its allocations,
//! store operations and reply bytes counted; the played deployment's own work between turns is
//! not.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use binding::{CoreAnswer, CoreEffect, CoreInput, Reply};
use kernel::Core;
use value::Writer;

use super::played::Played;
use super::trace::{self, Hop};
use super::{Device, Sample, Until};
use crate::HEAP;

use super::super::device::{entropy, now};

pub(super) struct Driver {
    core: Core,
    store: PathBuf,
    step: u32,
    call: u32,
    settled: HashMap<u32, CoreAnswer>,
    published: HashMap<u32, Vec<u8>>,
    wire: Vec<CoreEffect>,
    seen: Seen,
}

/// What a run handed the host so far.
#[derive(Default)]
pub(super) struct Seen {
    pub(super) settled: Vec<u32>,
    pub(super) landed: Vec<u32>,
    pub(super) publishes: u64,
}

impl Seen {
    pub(super) fn holds(&self, until: &[Until]) -> bool {
        until.iter().all(|until| match until {
            Until::Settled(call) => self.settled.contains(call),
            Until::Landed(watch) => self.landed.contains(watch),
        })
    }
}

/// The bytes the files under `dir` hold.
pub(super) fn size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map_or_default(|entries| {
        entries
            .flatten()
            .map(|entry| match entry.metadata() {
                Ok(meta) if meta.is_dir() => size(&entry.path()),
                Ok(meta) => meta.len(),
                Err(_) => 0,
            })
            .sum()
    })
}

/// The bytes `inputs` take encoded, as a host hands them across.
pub(super) fn encoded(inputs: &[CoreInput]) -> u64 {
    let mut out = Writer::new();
    for input in inputs {
        input.encode(&mut out);
    }
    out.finish().len() as u64
}

impl Driver {
    /// Opens the core over the store under `store`, timing the open.
    pub(super) fn open(store: &Path) -> Result<(Self, Sample), String> {
        std::fs::create_dir_all(store).map_err(|error| error.to_string())?;
        let db = store.join("device.db").to_string_lossy().into_owned();
        let before = size(store);
        let files = storage::FILES.read();
        let started = Instant::now();
        let (usage, core) = HEAP.measure(|| {
            Core::open(&db, "", super::IDENTITY, entropy(), crate::KEY, now(1))
                .map_err(|error| error.to_string())
        });
        let spent = started.elapsed();
        let driver = Self {
            core: core?,
            store: store.to_owned(),
            step: 1,
            call: 0,
            settled: HashMap::new(),
            published: HashMap::new(),
            wire: Vec::new(),
            seen: Seen::default(),
        };
        let sample = Sample {
            latency: spent,
            total: spent,
            blocks: usage.blocks,
            allocated: usage.allocated,
            written: size(store).saturating_sub(before),
            files: super::files_since(&files),
            turns: 1,
            ..Sample::default()
        };
        Ok((driver, sample))
    }

    /// The watch runs the core took so far.
    pub(super) const fn runs(&self) -> u64 {
        self.core.watch_runs()
    }

    pub(super) fn store_held(&self) -> i64 {
        i64::try_from(self.core.store_held()).unwrap_or(i64::MAX)
    }

    pub(super) fn shed(&mut self, part: kernel::Part) -> i64 {
        let kept = HEAP.thread().live;
        self.core.shed(part);
        kept - HEAP.thread().live
    }

    pub(super) fn end(mut self) -> i64 {
        self.settled.clear();
        self.published.clear();
        self.wire.clear();
        let kept = HEAP.thread().live;
        drop(self.core);
        kept - HEAP.thread().live
    }

    /// Whether the core is busy after `reply`, keeping what it settled, published and sent.
    fn read(&mut self, reply: &[u8]) -> Result<bool, String> {
        let settled = &mut self.settled;
        let published = &mut self.published;
        let wire = &mut self.wire;
        let seen = &mut self.seen;
        Reply::decode(reply, &mut |input| {
            let busy = input.bool()?;
            if input.bool()? {
                input.f64()?;
            }
            while !input.rest().is_empty() {
                match CoreEffect::decode(input)? {
                    CoreEffect::Settle { call, answer } => {
                        seen.settled.push(call);
                        settled.insert(call, answer);
                    }
                    effect @ (CoreEffect::Connect { .. } | CoreEffect::Send { .. }) => {
                        wire.push(effect);
                    }
                    CoreEffect::Publish {
                        subscribers,
                        answer,
                        edits,
                        puts,
                        ..
                    } => {
                        seen.publishes += 1;
                        for watch in subscribers {
                            let value = match (&answer, &edits) {
                                (Some(CoreAnswer::Returned { value }), _) => value.clone(),
                                (None, Some(edits)) => {
                                    let held = published.get(&watch).map_or(&[][..], Vec::as_slice);
                                    crate::scale::edited::apply(
                                        held,
                                        edits,
                                        puts.as_deref().unwrap_or_default(),
                                    )?
                                }
                                _ => continue,
                            };
                            seen.landed.push(watch);
                            published.insert(watch, value);
                        }
                    }
                    _ => {}
                }
            }
            Ok(busy)
        })
        .map_err(|failure| failure.message)
    }
}

impl Device for Driver {
    fn next(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    fn run(
        &mut self,
        played: &mut Played,
        mut inputs: Vec<CoreInput<'static>>,
        until: &[Until],
    ) -> Result<Sample, String> {
        self.seen = Seen::default();
        let mut sample = Sample::default();
        let operations = self.core.store_operations();
        let written = size(&self.store);
        let files = storage::FILES.read();
        let mut latency = None;
        for _ in 0..100_000 {
            sample.into += encoded(&inputs);
            self.step += 1;
            let step = now(self.step);
            let started = Instant::now();
            trace::counted(Hop::RunIn, 0);
            let (usage, reply) = HEAP.measure(|| self.core.run(step, std::mem::take(&mut inputs)));
            sample.total += started.elapsed();
            trace::counted(Hop::RunOut, u32::try_from(reply.len()).unwrap_or(u32::MAX));
            if trace::enabled() {
                let turn = host::Turn::read(reply.clone()).map_err(|failure| failure.message)?;
                let (performed, app) = turn.split();
                trace::mark(
                    Hop::Split,
                    u32::from(performed.is_some()) + 2 * u32::from(app.is_some()),
                );
            }
            sample.blocks += usage.blocks;
            sample.allocated += usage.allocated;
            sample.out += reply.len() as u64;
            sample.turns += 1;
            let busy = self.read(&reply)?;
            trace::mark(Hop::Read, u32::from(busy));
            if latency.is_none() && self.seen.holds(until) {
                latency = Some(sample.total);
                trace::mark(Hop::Event, 0);
            }
            if busy {
                continue;
            }
            inputs = played.replies(std::mem::take(&mut self.wire))?;
            trace::mark(Hop::Played, u32::try_from(inputs.len()).unwrap_or(u32::MAX));
            if inputs.is_empty() {
                sample.latency =
                    latency.ok_or_else(|| format!("the core idled before {until:?}"))?;
                sample.reads = self.core.store_operations() - operations;
                sample.written = size(&self.store).saturating_sub(written);
                sample.files = super::files_since(&files);
                sample.publishes = self.seen.publishes;
                return Ok(sample);
            }
        }
        Err("the core never idled".to_owned())
    }

    fn settled(&mut self, call: u32) -> Option<CoreAnswer> {
        self.settled.remove(&call)
    }

    fn published(&self, watch: u32) -> Option<&[u8]> {
        self.published.get(&watch).map(Vec::as_slice)
    }
}
