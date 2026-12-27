use std::ffi::c_int;
use std::rc::Rc;

use ::pack::{Lease, Pack};
use rustc_hash::FxHashMap;

use super::runs::Runs;
use crate::ScriptError;
use crate::budget;
use crate::built::Builder;
use crate::disclosure::Disclosure;
use crate::native::Natives;
use crate::port::{Kind, Now, RunId};
use crate::region;
use crate::spelling::Speller;
use crate::value::{Context, Held, Module, Slot, pinned};

/// docs/spec/runtime/engine.yaml, Entered
pub(crate) struct State {
    pub(crate) port: Slot,
    pub(super) segment: Segment,
    pub(super) world: World,
    /// docs/spec/runtime/modules.yaml, Import
    opened: World,
    pub(super) runs: Runs,
    pub(super) modules: Loaded,
    pub(super) realm: Realm,
    /// docs/spec/runtime/engine.yaml, Encoded
    pub(super) out: Vec<u8>,
    pub(super) builder: Builder,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) disclosure: Disclosure,
    pub(crate) natives: Natives,
    /// docs/spec/runtime/engine.yaml, Memory
    heap: Rc<region::Heap>,
}

/// docs/spec/runtime/engine.yaml, Clock; docs/spec/runtime/globals.yaml, Drawn
#[derive(Clone, Copy)]
pub(super) struct World {
    pub(super) now: Now,
    pub(super) random: Random,
}

/// docs/spec/runtime/globals.yaml, Drawn
#[derive(Clone, Copy)]
pub(crate) struct Random {
    pub(super) state: u32,
}

/// docs/spec/runtime/engine.yaml, Polled
pub(super) struct Segment {
    pub(super) run: RunId,
    pub(super) kind: Kind,
    /// docs/spec/runtime/modules.yaml, Kind
    pub(super) body: Body,
    pub(super) meter: Meter,
}

/// docs/spec/runtime/engine.yaml, Polled
pub(super) struct Meter {
    pub(super) base: u64,
    pub(super) budget: Option<u64>,
    pub(super) calls: u64,
    pub(super) start: c_int,
    /// docs/spec/mutations/nested.yaml, Serial
    pub(super) ended: Option<Failed>,
}

/// docs/spec/runtime/modules.yaml, Kind; docs/spec/runtime/engine.yaml, Warm
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Body {
    Load,
    Handler,
    Import,
}

/// docs/spec/runtime/modules.yaml, Import
pub(crate) struct Caller {
    segment: Segment,
    world: World,
    /// docs/spec/runtime/engine.yaml, Polled
    unseen: u64,
}

/// docs/spec/runtime/engine.yaml, Ended
#[derive(Clone, Debug)]
pub(crate) struct Abort {
    pub(crate) code: Option<&'static str>,
    pub(crate) message: String,
}

/// docs/spec/runtime/modules.yaml, Failed; docs/spec/runtime/engine.yaml, Ended
pub(crate) enum Failed {
    /// docs/spec/runtime/engine.yaml, Polled, Memory
    Exceeded(&'static str),
    /// docs/spec/runtime/modules.yaml, Failed
    Ended(Abort),
    /// docs/spec/runtime/modules.yaml, Failed; docs/spec/runtime/engine.yaml, Unhandled
    Rejected(Held<'static>),
}

/// docs/spec/runtime/modules.yaml, Bodies, Lazy, Failed
pub(super) struct Loaded {
    /// docs/spec/runtime/engine.yaml, Warm
    pub(super) read: FxHashMap<Box<str>, Module>,
    /// docs/spec/runtime/modules.yaml, Failed
    failed: FxHashMap<Box<str>, Failed>,
    /// docs/spec/runtime/pack/manifest.yaml, Absent
    unlinked: Option<Abort>,
    /// docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
    leases: FxHashMap<Box<str>, Lease>,
    /// docs/spec/runtime/modules.yaml, Bodies
    #[expect(dead_code, reason = "docs/spec/runtime/modules.yaml, Bodies")]
    atoms: Lease,
    /// docs/spec/runtime/engine.yaml, Warm
    pub(super) pack: Box<dyn Pack>,
}

/// docs/spec/runtime/engine.yaml, Warm, Clock, Returned
pub(super) struct Realm {
    pub(super) intrinsics: Option<Rc<Intrinsics>>,
    pub(super) script: Option<Script>,
    pub(super) names: FxHashMap<Box<str>, Held<'static>>,
}

/// docs/spec/runtime/engine.yaml, Clock, Returned
pub(super) struct Intrinsics {
    pub(super) speller: Speller,
    pub(super) date: Held<'static>,
}

/// docs/spec/runtime/engine.yaml, Warm
pub(super) struct Script {
    pub(super) run: Held<'static>,
    /// docs/spec/runtime/engine.yaml, Returned
    pub(super) decoded: Held<'static>,
    /// docs/spec/runtime/shim.yaml, Spelled
    pub(super) spelled: Held<'static>,
    /// docs/spec/errors/names.yaml, Embedded
    pub(super) refused: Held<'static>,
    /// docs/spec/runtime/engine.yaml, Registered
    #[cfg(feature = "compile")]
    pub(super) describe: Held<'static>,
    pub(super) placeholder: Held<'static>,
}

impl Random {
    pub(super) fn seeded(bytes: [u8; 16]) -> Self {
        Self {
            state: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        }
    }

    pub(crate) fn word(&mut self) -> u32 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut value = self.state;
        value = (value ^ (value >> 15)).wrapping_mul(value | 1);
        value ^= value.wrapping_add((value ^ (value >> 7)).wrapping_mul(value | 0x3d));
        value ^ (value >> 14)
    }

    /// docs/spec/runtime/globals.yaml, Drawn
    pub(crate) fn unit(&mut self) -> f64 {
        f64::from(self.word()) / 4_294_967_296.0
    }

    pub(crate) fn fill(&mut self, out: &mut [u8]) {
        for chunk in out.chunks_mut(4) {
            let draw = self.word().to_le_bytes();
            chunk.copy_from_slice(&draw[..chunk.len()]);
        }
    }
}

impl Segment {
    /// docs/spec/runtime/engine.yaml, Polled
    pub(super) fn spent(&self) -> u64 {
        self.meter.base + self.meter.calls
    }

    /// docs/spec/runtime/engine.yaml, Polled
    fn unseen(&self, ctx: &Context) -> u64 {
        let counter = ctx.interrupt_counter();
        0u64.saturating_add_signed(i64::from(self.meter.start) - i64::from(counter))
    }
}

impl State {
    pub(super) fn new(
        now: Now,
        seed: [u8; 16],
        atoms: Lease,
        pack: Box<dyn Pack>,
        natives: Natives,
        heap: Rc<region::Heap>,
    ) -> Self {
        let opened = World {
            now,
            random: Random::seeded(seed),
        };
        Self {
            port: Slot::default(),
            segment: Segment {
                run: RunId(0),
                kind: Kind::Query,
                body: Body::Load,
                meter: Meter {
                    base: 0,
                    budget: Some(budget::CALLS),
                    calls: 0,
                    start: 0,
                    ended: None,
                },
            },
            world: opened,
            opened,
            runs: Runs::default(),
            modules: Loaded {
                read: FxHashMap::default(),
                failed: FxHashMap::default(),
                unlinked: None,
                leases: FxHashMap::default(),
                atoms,
                pack,
            },
            realm: Realm {
                intrinsics: None,
                script: None,
                names: FxHashMap::default(),
            },
            out: Vec::new(),
            builder: Builder::default(),
            disclosure: Disclosure::default(),
            natives,
            heap,
        }
    }

    /// docs/spec/runtime/engine.yaml, Polled, Memory
    pub(crate) fn interrupted(&mut self) -> bool {
        self.segment.meter.calls += 1;
        self.refusal();
        let spent = self.segment.spent();
        if self
            .segment
            .meter
            .budget
            .is_some_and(|budget| spent > budget)
        {
            self.end(Failed::Exceeded(budget::MESSAGE));
        }
        self.segment.meter.ended.is_some()
    }

    /// docs/spec/runtime/modules.yaml, Bodies
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn unreadable(&mut self, reason: &str) {
        let message = format!("a function body the engine cannot read: {reason}");
        let code = ScriptError::pack(&message).code();
        self.end(Failed::Ended(Abort {
            code: Some(code),
            message,
        }));
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(crate) fn tracked(&mut self, promise: &Held<'_>, reason: &Held<'_>, handled: bool) {
        if handled {
            self.runs.handled(promise);
        } else {
            self.runs
                .reject(self.segment.run, self.segment.body, promise, reason);
        }
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(crate) fn handled(&mut self, promise: &Held<'_>) {
        self.runs.handled(promise);
    }

    /// docs/spec/mutations/nested.yaml, Serial
    pub(super) fn checkpoint(&mut self) {
        // docs/spec/runtime/engine.yaml, Memory
        if self.segment.body != Body::Handler || self.ended() {
            return;
        }
        if let Some(reason) = self.runs.take_rejection(self.segment.run, |_| true) {
            self.end(Failed::Rejected(reason));
        }
    }

    /// docs/spec/runtime/engine.yaml, Ended
    pub(crate) fn end(&mut self, how: Failed) {
        self.segment.meter.ended.get_or_insert(how);
    }

    /// docs/spec/runtime/engine.yaml, Ended
    pub(super) fn cut(&mut self) -> Failed {
        match self.segment.meter.ended {
            Some(Failed::Exceeded(message)) => Failed::Exceeded(message),
            _ => self
                .segment
                .meter
                .ended
                .take()
                .unwrap_or(Failed::Exceeded(budget::MESSAGE)),
        }
    }

    /// docs/spec/runtime/engine.yaml, Memory
    fn refusal(&mut self) {
        if self.heap.refused() {
            self.end(Failed::Exceeded(region::MESSAGE));
        }
    }

    /// docs/spec/runtime/engine.yaml, Ended, Memory
    pub(crate) fn ended(&mut self) -> bool {
        self.refusal();
        self.segment.meter.ended.is_some()
    }

    pub(crate) const fn kind(&self) -> Kind {
        self.segment.kind
    }

    /// docs/spec/runtime/modules.yaml, Kind
    pub(crate) fn body(&self) -> Body {
        self.segment.body
    }

    /// docs/spec/runtime/modules.yaml, Import, Kind
    pub(crate) fn import(&mut self, ctx: &Context) -> Caller {
        self.refusal();
        let start = ctx.interrupt_counter();
        let segment = Segment {
            run: self.segment.run,
            kind: self.segment.kind,
            body: Body::Import,
            meter: Meter {
                base: 0,
                budget: self.segment.meter.budget.map(|_| budget::CALLS),
                calls: 0,
                start,
                ended: None,
            },
        };
        let unseen = self.segment.unseen(ctx);
        Caller {
            segment: std::mem::replace(&mut self.segment, segment),
            world: std::mem::replace(&mut self.world, self.opened),
            unseen,
        }
    }

    /// docs/spec/runtime/modules.yaml, Import, Failed
    pub(crate) fn resume(&mut self, ctx: &Context, mut caller: Caller) -> Option<Failed> {
        self.refusal();
        let counter = ctx.interrupt_counter();
        caller.segment.meter.start = counter.saturating_add(
            std::ffi::c_int::try_from(caller.unseen).unwrap_or(std::ffi::c_int::MAX),
        );
        let import = std::mem::replace(&mut self.segment, caller.segment);
        self.world = caller.world;
        let rejected = self
            .runs
            .take_rejection(import.run, |body| body == Body::Import);
        import
            .meter
            .ended
            .or_else(|| rejected.map(Failed::Rejected))
    }

    /// docs/spec/runtime/modules.yaml, Failed
    pub(crate) fn failed(&self, name: &str) -> Option<&Failed> {
        self.modules.failed.get(name)
    }

    /// docs/spec/runtime/modules.yaml, Failed
    pub(crate) fn fail(&mut self, name: &str, failed: Failed) {
        self.modules.failed.insert(name.into(), failed);
    }

    /// docs/spec/runtime/pack/manifest.yaml, Absent
    pub(crate) fn unlinked(&self) -> Option<&Abort> {
        self.modules.unlinked.as_ref()
    }

    /// docs/spec/runtime/pack/manifest.yaml, Absent
    pub(crate) fn unlink(&mut self, ending: Abort) {
        self.modules.unlinked = Some(ending);
    }

    /// docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
    pub(crate) fn leased(
        &mut self,
        name: &str,
        read: impl FnOnce(&mut Self) -> Option<Lease>,
    ) -> Option<&'static [u8]> {
        if let Some(lease) = self.modules.leases.get(name) {
            return Some(pinned(lease));
        }
        let lease = read(self)?;
        Some(pinned(
            self.modules.leases.entry(name.into()).or_insert(lease),
        ))
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) fn wall(&self) -> f64 {
        self.world.now.wall_ms.trunc()
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) fn monotonic(&self, ctx: &Context) -> f64 {
        let started = (self.world.now.wall_ms - self.opened.now.wall_ms).max(0.0);
        if self.segment.kind == Kind::Query {
            return started;
        }
        let polls = self.segment.meter.calls * budget::POLLS_PER_CALL + self.segment.unseen(ctx);
        #[expect(
            clippy::cast_precision_loss,
            reason = "docs/spec/runtime/engine.yaml, Clock"
        )]
        let spent = polls as f64 * budget::MS_PER_POLL;
        started + spent
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) const fn origin(&self) -> f64 {
        self.opened.now.wall_ms
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn hold(&mut self, id: f64, task: &Held<'_>) {
        self.runs.hold(self.segment.run, id, task);
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn held<'c>(&self, ctx: &'c Context, id: f64) -> Held<'c> {
        match self.runs.timer(self.segment.run, id) {
            Some(task) => task.dup(),
            None => ctx.undefined(),
        }
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn release(&mut self, id: f64) {
        self.runs.release(self.segment.run, id);
    }

    /// docs/spec/runtime/engine.yaml, Freed
    pub(super) fn close(&mut self) {
        let Self {
            port: _,
            segment,
            world: _,
            opened: _,
            runs,
            modules,
            realm,
            out: _,
            builder,
            disclosure,
            natives,
            heap: _,
        } = self;
        modules.failed.clear();
        segment.meter.ended = None;
        *builder = Builder::default();
        disclosure.close();
        realm.intrinsics = None;
        realm.script = None;
        realm.names.clear();
        runs.close();
        natives.close();
    }
}
