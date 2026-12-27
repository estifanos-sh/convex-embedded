use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use ::pack::{Lease, Pack};
use rustc_hash::FxHashMap;

use crate::ScriptError;
use crate::budget;
use crate::built::Builder;
use crate::disclosure::{self, Disclosure};
use crate::modules;
use crate::native::{self, Call, Entry, Fault, Natives, entry};
use crate::port::{self, Answered, Effect, Kind, Now, Outcome, Port, Rejected, Run, RunId};
use crate::region;
use crate::spelling::Speller;
use crate::value::{
    Args, Context, Data, Held, Job, Leaked, Module, PromiseState, Slot, Text, Thrown, Vm, pinned,
};

/// docs/spec/runtime/engine.yaml, Settled
const NEVER: &str = "Returned promise will never resolve";

/// docs/spec/runtime/engine.yaml, Warm, Port, Clock
pub struct Engine {
    ctx: &'static Context,
    /// docs/spec/runtime/engine.yaml, Freed
    vm: Vm,
    state: Leaked<State>,
    /// docs/spec/storage/arenas.md, Regions; docs/spec/runtime/engine.yaml, Memory
    heap: Rc<region::Heap>,
}

/// docs/spec/runtime/engine.yaml, Entered
pub(crate) struct State {
    pub(crate) port: Slot,
    pub(crate) random: Random,
    now: Now,
    /// docs/spec/runtime/modules.yaml, Import
    import: (Now, [u8; 16]),
    /// docs/spec/runtime/engine.yaml, Warm
    read: FxHashMap<Box<str>, Module>,
    /// docs/spec/runtime/modules.yaml, Failed
    pub(crate) failed: FxHashMap<Box<str>, Failed>,
    /// docs/spec/runtime/pack/manifest.yaml, Absent
    pub(crate) unlinked: Option<Abort>,
    pub(crate) segment: Segment,
    pub(crate) builder: Builder,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) disclosure: Disclosure,
    /// docs/spec/runtime/engine.yaml, Encoded
    out: Vec<u8>,
    /// docs/spec/runtime/engine.yaml, Returned
    spelling: Option<Speller>,
    /// docs/spec/runtime/engine.yaml, Clock
    date: Option<Held<'static>>,
    script: Option<Script>,
    names: FxHashMap<Box<str>, Held<'static>>,
    /// docs/spec/runtime/engine.yaml, Settled
    runs: BTreeMap<RunId, Record>,
    /// docs/spec/runtime/engine.yaml, Batched
    deferred: Vec<Deferred>,
    /// docs/spec/runtime/engine.yaml, Settled
    awaiting: FxHashMap<Effect, RunId>,
    next_effect: u64,
    /// docs/spec/runtime/engine.yaml, Settled
    ready: BTreeSet<RunId>,
    /// docs/spec/runtime/engine.yaml, Unhandled
    unhandled: FxHashMap<usize, RunId>,
    pub(crate) natives: Natives,
    /// docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
    leases: FxHashMap<Box<str>, Lease>,
    /// docs/spec/runtime/modules.yaml, Bodies
    #[expect(
        dead_code,
        reason = "held for its bytes, which QuickJS reads through the runtime"
    )]
    atoms: Lease,
    /// docs/spec/runtime/engine.yaml, Warm
    pack: Box<dyn Pack>,
    /// docs/spec/runtime/engine.yaml, Memory
    heap: Rc<region::Heap>,
}

/// docs/spec/runtime/engine.yaml, Warm
struct Script {
    run: Held<'static>,
    /// docs/spec/runtime/engine.yaml, Returned
    decoded: Held<'static>,
    /// docs/spec/runtime/shim.yaml, Spelled
    spelled: Held<'static>,
    /// docs/spec/errors/names.yaml, Embedded
    refused: Held<'static>,
    /// docs/spec/runtime/engine.yaml, Registered
    #[cfg(feature = "compile")]
    describe: Held<'static>,
    placeholder: Held<'static>,
}

/// docs/spec/runtime/engine.yaml, Settled
#[derive(Default)]
struct Record {
    /// docs/spec/runtime/engine.yaml, Port
    awaited: FxHashMap<Effect, [Held<'static>; 2]>,
    pending: Option<Unsettled>,
    /// docs/spec/runtime/engine.yaml, Unhandled
    rejected: Vec<Unhandled>,
    /// docs/spec/errors/codes.yaml, Forged
    coded: Vec<Coded>,
    /// docs/spec/runtime/shim.yaml, Timed
    timers: FxHashMap<u64, Held<'static>>,
}

impl Record {
    fn empty(&self) -> bool {
        let Self {
            awaited,
            pending,
            rejected,
            coded,
            timers,
        } = self;
        awaited.is_empty()
            && pending.is_none()
            && rejected.is_empty()
            && coded.is_empty()
            && timers.is_empty()
    }
}

/// docs/spec/runtime/engine.yaml, Settled
struct Unsettled {
    kind: Kind,
    promise: Held<'static>,
    spent: u64,
    budget: Option<u64>,
}

/// docs/spec/runtime/engine.yaml, Batched
struct Deferred {
    settle: Held<'static>,
    value: Held<'static>,
}

/// docs/spec/runtime/engine.yaml, Unhandled
struct Unhandled {
    body: Body,
    promise: Held<'static>,
    reason: Held<'static>,
}

/// docs/spec/errors/codes.yaml, Forged
struct Coded {
    error: Held<'static>,
    /// docs/spec/errors/codes.yaml, Rethrown
    message: Option<Held<'static>>,
    name: Box<str>,
    code: Box<str>,
    refusal: Option<Box<str>>,
}

impl Coded {
    /// docs/spec/errors/codes.yaml, Rethrown
    fn carried_by(&self, message: &Held<'_>) -> bool {
        self.message
            .as_ref()
            .is_some_and(|own| own.is_flat_string() && own.identical(message))
    }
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

/// docs/spec/runtime/modules.yaml, Import
pub(crate) struct Caller {
    segment: Segment,
    now: Now,
    random: Random,
    /// docs/spec/runtime/engine.yaml, Polled
    unseen: u64,
}

/// docs/spec/runtime/modules.yaml, Kind
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Body {
    Handler,
    Import,
}

/// docs/spec/runtime/engine.yaml, Polled
pub(crate) struct Segment {
    pub(crate) run: RunId,
    pub(crate) kind: Kind,
    /// docs/spec/runtime/engine.yaml, Polled
    base: u64,
    /// docs/spec/runtime/engine.yaml, Polled
    budget: Option<u64>,
    /// docs/spec/runtime/engine.yaml, Polled
    calls: u64,
    /// docs/spec/runtime/engine.yaml, Polled
    start: std::ffi::c_int,
    /// docs/spec/mutations/nested.yaml, Serial
    ended: Option<Failed>,
    /// docs/spec/runtime/modules.yaml, Kind
    pub(crate) body: Body,
}

impl Segment {
    /// docs/spec/runtime/engine.yaml, Ended
    pub(crate) fn ended(&self) -> bool {
        self.ended.is_some()
    }

    /// docs/spec/runtime/engine.yaml, Ended
    pub(crate) fn end(&mut self, how: Failed) {
        self.ended.get_or_insert(how);
    }

    /// docs/spec/runtime/engine.yaml, Polled
    fn spent(&self) -> u64 {
        self.base + self.calls
    }

    /// docs/spec/runtime/engine.yaml, Polled
    fn unseen(&self, ctx: &Context) -> u64 {
        let counter = ctx.interrupt_counter();
        0u64.saturating_add_signed(i64::from(self.start) - i64::from(counter))
    }
}

/// docs/spec/runtime/globals.yaml, Drawn
pub(crate) struct Random {
    pub(crate) state: u32,
}

impl Random {
    fn seeded(bytes: [u8; 16]) -> Self {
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

impl State {
    /// docs/spec/runtime/engine.yaml, Polled, Memory
    pub(crate) fn interrupted(&mut self) -> bool {
        self.segment.calls += 1;
        if self.ended() {
            return true;
        }
        let segment = &mut self.segment;
        if segment
            .budget
            .is_some_and(|budget| segment.spent() > budget)
        {
            segment.end(Failed::Exceeded(budget::MESSAGE));
            return true;
        }
        false
    }

    /// docs/spec/runtime/modules.yaml, Bodies
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn unreadable(&mut self, reason: &str) {
        let message = format!("a function body the engine cannot read: {reason}");
        let code = ScriptError::pack(&message).code();
        self.segment.end(Failed::Ended(Abort {
            code: Some(code),
            message,
        }));
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(crate) fn tracked(&mut self, promise: &Held<'_>, reason: &Held<'_>, handled: bool) {
        if handled {
            self.handled(promise);
            return;
        }
        let run = self.segment.run;
        self.unhandled.insert(promise.address(), run);
        self.runs.entry(run).or_default().rejected.push(Unhandled {
            body: self.segment.body,
            promise: promise.dup().keep(),
            reason: reason.dup().keep(),
        });
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(crate) fn handled(&mut self, promise: &Held<'_>) {
        let address = promise.address();
        let Some(run) = self.unhandled.remove(&address) else {
            return;
        };
        if let Some(record) = self.runs.get_mut(&run) {
            record
                .rejected
                .retain(|held| held.promise.address() != address);
        }
        self.prune(run);
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    fn take_rejection(&mut self, run: RunId) -> Option<Held<'static>> {
        let record = self.runs.get_mut(&run)?;
        let mut first = None;
        for Unhandled {
            promise, reason, ..
        } in std::mem::take(&mut record.rejected)
        {
            self.unhandled.remove(&promise.address());
            first.get_or_insert(reason);
        }
        first
    }

    /// docs/spec/mutations/nested.yaml, Serial
    fn checkpoint(&mut self) {
        let run = self.segment.run;
        // docs/spec/runtime/engine.yaml, Memory
        if run == RunId(0) || self.segment.body == Body::Import || self.ended() {
            return;
        }
        if !self.runs.get(&run).is_some_and(|record| {
            record
                .rejected
                .iter()
                .any(|held| held.body == Body::Handler)
        }) {
            return;
        }
        if let Some(reason) = self.take_rejection(run) {
            self.segment.end(Failed::Rejected(reason));
        }
    }

    /// docs/spec/errors/codes.yaml, Forged; docs/spec/runtime/shim.yaml, Timed
    fn forget(&mut self, run: RunId) {
        if let Some(record) = self.runs.get_mut(&run) {
            record.coded.clear();
            record.timers.clear();
        }
    }

    fn prune(&mut self, run: RunId) {
        if self.runs.get(&run).is_some_and(Record::empty) {
            self.runs.remove(&run);
        }
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn hold(&mut self, id: f64, task: &Held<'_>) {
        self.runs
            .entry(self.segment.run)
            .or_default()
            .timers
            .insert(id.to_bits(), task.dup().keep());
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn held<'c>(&self, ctx: &'c Context, id: f64) -> Held<'c> {
        match self
            .runs
            .get(&self.segment.run)
            .and_then(|record| record.timers.get(&id.to_bits()))
        {
            Some(task) => task.dup(),
            None => ctx.undefined(),
        }
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn release(&mut self, id: f64) {
        let run = self.segment.run;
        if let Some(record) = self.runs.get_mut(&run) {
            record.timers.remove(&id.to_bits());
        }
        self.prune(run);
    }

    /// docs/spec/runtime/engine.yaml, Memory
    fn refusal(&mut self) {
        if self.heap.refused() {
            self.segment.end(Failed::Exceeded(region::MESSAGE));
        }
    }

    /// docs/spec/runtime/engine.yaml, Ended, Memory
    pub(crate) fn ended(&mut self) -> bool {
        self.refusal();
        self.segment.ended()
    }

    /// docs/spec/runtime/modules.yaml, Import, Kind
    pub(crate) fn import(&mut self, ctx: &Context) -> Caller {
        self.refusal();
        let (now, seed) = self.import;
        let start = ctx.interrupt_counter();
        let segment = Segment {
            run: self.segment.run,
            kind: self.segment.kind,
            base: 0,
            budget: self.segment.budget.map(|_| budget::CALLS),
            calls: 0,
            start,
            ended: None,
            body: Body::Import,
        };
        let unseen = self.segment.unseen(ctx);
        Caller {
            segment: std::mem::replace(&mut self.segment, segment),
            now: std::mem::replace(&mut self.now, now),
            random: std::mem::replace(&mut self.random, Random::seeded(seed)),
            unseen,
        }
    }

    /// docs/spec/runtime/modules.yaml, Import, Failed
    pub(crate) fn resume(&mut self, ctx: &Context, mut caller: Caller) -> Option<Failed> {
        self.refusal();
        let counter = ctx.interrupt_counter();
        caller.segment.start = counter.saturating_add(
            std::ffi::c_int::try_from(caller.unseen).unwrap_or(std::ffi::c_int::MAX),
        );
        let mut import = std::mem::replace(&mut self.segment, caller.segment);
        self.now = caller.now;
        self.random = caller.random;
        if let Some(record) = self.runs.get_mut(&import.run) {
            for Unhandled {
                promise, reason, ..
            } in record
                .rejected
                .extract_if(.., |held| held.body == Body::Import)
            {
                self.unhandled.remove(&promise.address());
                if import.ended.is_none() {
                    import.ended = Some(Failed::Rejected(reason));
                }
            }
        }
        import.ended
    }

    /// docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
    pub(crate) fn leased(
        &mut self,
        name: &str,
        read: impl FnOnce(&mut Self) -> Option<Lease>,
    ) -> Option<&'static [u8]> {
        if let Some(lease) = self.leases.get(name) {
            return Some(pinned(lease));
        }
        let lease = read(self)?;
        Some(pinned(self.leases.entry(name.into()).or_insert(lease)))
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) fn wall(&self) -> f64 {
        self.now.wall_ms.trunc()
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) fn monotonic(&self, ctx: &Context) -> f64 {
        let (opened, _) = self.import;
        let started = (self.now.wall_ms - opened.wall_ms).max(0.0);
        if self.segment.kind == Kind::Query {
            return started;
        }
        let segment = &self.segment;
        let polls = segment.calls * budget::POLLS_PER_CALL + segment.unseen(ctx);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a run's polls stay far below 2^53"
        )]
        let spent = polls as f64 * budget::MS_PER_POLL;
        started + spent
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) const fn origin(&self) -> f64 {
        self.import.0.wall_ms
    }

    /// docs/spec/runtime/engine.yaml, Freed
    fn close(&mut self) {
        let Self {
            port: _,
            random: _,
            now: _,
            import: _,
            read: _,
            failed,
            unlinked: _,
            segment,
            builder,
            disclosure,
            out: _,
            spelling,
            date,
            script,
            names,
            runs,
            deferred,
            awaiting: _,
            next_effect: _,
            ready: _,
            unhandled: _,
            natives,
            leases: _,
            atoms: _,
            pack: _,
            heap: _,
        } = self;
        failed.clear();
        segment.ended = None;
        *builder = Builder::default();
        disclosure.close();
        *spelling = None;
        *date = None;
        *script = None;
        names.clear();
        runs.clear();
        deferred.clear();
        natives.close();
    }
}

impl Engine {
    /// docs/spec/runtime/engine.yaml, Warm
    pub fn open(
        mut pack: ::pack::Installed,
        now: Now,
        seed: [u8; 16],
    ) -> Result<Self, ScriptError> {
        Self::verify(&mut pack)?;
        let entries: Box<dyn Pack> = Box::new(pack.fork());
        let chunks: Box<dyn Pack> = Box::new(pack.fork());
        let mut pack: Box<dyn Pack> = Box::new(pack);
        let entry = modules::entry(&mut *pack)?;
        let heap = Rc::new(region::Heap::new());
        let mut vm = Vm::open(&heap).ok_or_else(|| ScriptError::engine("no runtime"))?;
        // docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
        let Some(atoms) =
            modules::atoms(&mut *pack).filter(|atoms| vm.install_atoms(pinned(atoms)))
        else {
            return Err(ScriptError::pack(
                "a pack whose atoms the engine cannot install",
            ));
        };
        let state = Leaked::new(State {
            port: Slot::default(),
            random: Random::seeded(seed),
            now,
            import: (now, seed),
            read: FxHashMap::default(),
            failed: FxHashMap::default(),
            unlinked: None,
            segment: Segment {
                run: RunId(0),
                kind: Kind::Query,
                base: 0,
                budget: Some(budget::CALLS),
                calls: 0,
                start: 0,
                ended: None,
                body: Body::Handler,
            },
            builder: Builder::default(),
            disclosure: Disclosure::default(),
            out: Vec::new(),
            spelling: None,
            date: None,
            script: None,
            names: FxHashMap::default(),
            runs: BTreeMap::new(),
            deferred: Vec::new(),
            awaiting: FxHashMap::default(),
            next_effect: 0,
            ready: BTreeSet::new(),
            unhandled: FxHashMap::default(),
            natives: Natives::open(entries, chunks),
            leases: FxHashMap::default(),
            atoms,
            pack,
            heap: Rc::clone(&heap),
        });
        let Some(ctx) = vm.context(state.pointer()) else {
            drop(vm);
            return Err(ScriptError::engine("no context"));
        };
        let mut engine = Self {
            ctx,
            vm,
            state,
            heap,
        };
        engine
            .install()
            .map_err(|Thrown| ScriptError::engine(&engine.exception()))?;
        engine.load(&entry)?;
        Ok(engine)
    }

    /// docs/spec/runtime/engine.yaml, Sections
    pub fn verify(pack: &mut ::pack::Installed) -> Result<(), ScriptError> {
        if pack.manifest().section("icu").map(|section| section.digest) != Some(icu::DATA) {
            return Err(ScriptError::pack("a pack whose ICU data is not Convex's"));
        }
        modules::entry(pack).map(drop)
    }

    /// docs/spec/runtime/engine.yaml, Clock, Natives
    fn install(&self) -> Result<(), Thrown> {
        let ctx = self.ctx;
        let global = ctx.global();
        // docs/spec/runtime/engine.yaml, Port
        global.define(c"__port", native::object(ctx, c"port")?);
        native::install(ctx, &global)?;
        // docs/spec/runtime/engine.yaml, Clock
        let random = native::object(ctx, c"math")?.property(c"random");
        global.property(c"Math").set(c"random", random);
        ctx.state().spelling = Some(Speller::open(ctx, &global));
        let original = global.property(c"Date");
        let frozen = ctx.date_function()?;
        let prototype = original.property(c"prototype");
        prototype.define(c"constructor", frozen.dup());
        frozen.fix(c"prototype", prototype);
        for name in [c"parse", c"UTC"] {
            frozen.define(name, original.property(name));
        }
        frozen.define(c"now", native::object(ctx, c"date")?.property(c"now"));
        global.set(c"Date", frozen);
        ctx.state().date = Some(original);
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Warm; docs/spec/errors/codes.yaml, Forged
    fn load(&mut self, entry: &str) -> Result<(), ScriptError> {
        let loaded = self.warm(entry);
        let state = self.ctx.state();
        drop(state.take_rejection(RunId(0)));
        state.forget(RunId(0));
        state.prune(RunId(0));
        loaded
    }

    /// docs/spec/runtime/engine.yaml, Warm
    fn warm(&mut self, entry: &str) -> Result<(), ScriptError> {
        let ctx = self.ctx;
        self.begin(RunId(0), Kind::Query, 0, Some(budget::CALLS));
        let code = ctx
            .state()
            .leased(entry, |state| modules::module(&mut *state.pack, entry))
            .ok_or_else(|| ScriptError::pack("a pack without its entry module"))?;
        let evaluated = ctx
            .read_bytecode(code)
            .and_then(|module| {
                ctx.resolve(&module)?;
                ctx.evaluate(module)
            })
            .map_err(|Thrown| ScriptError::load(self.exception()))?;
        self.drain()?;
        if evaluated.is_promise() && evaluated.promise_state() != PromiseState::Fulfilled {
            let reason = evaluated.promise_result();
            drop(evaluated);
            return Err(ScriptError::load(describe(&reason)));
        }
        drop(evaluated);
        // docs/spec/runtime/engine.yaml, Warm
        let global = ctx.global();
        let script = global.property(c"__script");
        global.delete("__script");
        let run = script.property(c"run");
        let callable = run.is_function();
        ctx.state().script = Some(Script {
            run,
            decoded: script.property(c"decoded"),
            spelled: script.property(c"spelled"),
            refused: script.property(c"refused"),
            #[cfg(feature = "compile")]
            describe: script.property(c"describe"),
            placeholder: script.property(c"commitTs"),
        });
        if !callable {
            return Err(ScriptError::load(
                "the pack defines no __script.run".to_owned(),
            ));
        }
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Polled
    fn begin(&mut self, run: RunId, kind: Kind, base: u64, budget: Option<u64>) {
        let ctx = self.ctx;
        // docs/spec/runtime/engine.yaml, Memory
        self.heap.refused();
        // docs/spec/runtime/engine.yaml, Entered
        self.vm.update_stack_top();
        let start = ctx.interrupt_counter();
        // docs/spec/runtime/engine.yaml, Settled
        ctx.set_continuation(&ctx.undefined());
        let state = ctx.state();
        state.segment = Segment {
            run,
            kind,
            base,
            budget,
            calls: 0,
            start,
            ended: None,
            body: Body::Handler,
        };
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub fn run(&mut self, port: &mut dyn Port, run: Run<'_>) -> Result<(), ScriptError> {
        let ctx = self.ctx;
        self.begin(
            run.id,
            run.kind,
            0,
            (run.bounded && run.kind != Kind::Action).then_some(budget::CALLS),
        );
        Disclosure::open(ctx, run.kind);
        let state = ctx.state();
        state.random = Random::seeded(run.seed);
        state.now = run.now;
        let name = self.name(run.function)?;
        let placeholder = scripted(ctx, |script| &script.placeholder);
        let Ok(args) = ctx.state().builder.build(ctx, run.args, &placeholder) else {
            return Err(ScriptError::engine("arguments that are not a value"));
        };
        let entry = scripted(ctx, |script| &script.run);
        ctx.lend(port, move || {
            let result = entry.call(&ctx.undefined(), [&name, &args]);
            drop((name, args));
            let drained = self.drain();
            self.conclude(run.id, run.kind, result);
            self.settle_pending(run.id);
            ctx.state().prune(run.id);
            drained
        })
    }

    /// docs/spec/runtime/engine.yaml, Port, Settled
    pub fn complete(
        &mut self,
        port: &mut dyn Port,
        now: Now,
        effect: Effect,
        answer: Result<&[u8], Rejected<'_>>,
    ) -> Result<(), ScriptError> {
        let ctx = self.ctx;
        let state = ctx.state();
        let Some((run, [resolve, reject])) = state.awaiting.remove(&effect).and_then(|run| {
            let settle = state.runs.get_mut(&run)?.awaited.remove(&effect)?;
            Some((run, settle))
        }) else {
            return Err(ScriptError::engine("an effect the engine is not awaiting"));
        };
        let (kind, base, budget) = state
            .runs
            .get(&run)
            .and_then(|record| record.pending.as_ref())
            .map_or((Kind::Action, 0, None), |held| {
                (held.kind, held.spent, held.budget)
            });
        self.begin(run, kind, base, budget);
        ctx.state().now = now;
        let (settle, value) = match answer {
            Ok(bytes) => {
                let placeholder = scripted(ctx, |script| &script.placeholder);
                match ctx.state().builder.build(ctx, bytes, &placeholder) {
                    Ok(value) => (resolve, value),
                    Err(_) => (
                        reject,
                        made(
                            ctx,
                            ctx.error("the effect answered bytes that are not a value"),
                        ),
                    ),
                }
            }
            Err(rejected) => (reject, refused(ctx, &rejected)),
        };
        ctx.lend(port, move || {
            drop(settle.call(&ctx.undefined(), [&value]));
            drop((settle, value));
            let drained = self.drain();
            let state = ctx.state();
            let ended = state.ended();
            let spent = state.segment.spent();
            if let Some(record) = state.runs.get_mut(&run) {
                if ended {
                    record.pending = None;
                } else if let Some(held) = &mut record.pending {
                    held.spent = spent;
                }
            }
            if ended {
                self.exceeded(run);
            }
            self.settle_pending(run);
            ctx.state().prune(run);
            drained
        })
    }

    /// docs/spec/storage/arenas.md, Regions
    pub fn release(&self) {
        self.heap.region.release();
    }

    /// docs/spec/storage/arenas.md, Regions
    #[must_use]
    pub fn held(&self) -> ::value::region::Held {
        self.heap.region.held()
    }

    /// docs/spec/runtime/engine.yaml, Registered
    #[cfg(feature = "compile")]
    pub(crate) fn functions(&mut self) -> Result<Vec<u8>, ScriptError> {
        let ctx = self.ctx;
        self.begin(RunId(0), Kind::Query, 0, Some(budget::CALLS));
        let describe = scripted(ctx, |script| &script.describe);
        let Ok(answer) = describe.call(&ctx.undefined(), []) else {
            return Err(ScriptError::load(self.exception()));
        };
        let mut out = Vec::new();
        let written = texted(&answer, &mut out);
        written
            .map(|()| out)
            .map_err(|_| ScriptError::engine("the manifest is no Convex JSON"))
    }

    /// docs/spec/runtime/engine.yaml, Warm
    fn name(&mut self, function: &str) -> Result<Held<'static>, ScriptError> {
        let ctx = self.ctx;
        if let Some(name) = ctx.state().names.get(function) {
            return Ok(name.dup());
        }
        let name = ctx
            .string(function)
            .map_err(|Thrown| ScriptError::engine("no memory for a function's name"))?;
        ctx.state().names.insert(function.into(), name.dup());
        Ok(name)
    }

    /// docs/spec/runtime/engine.yaml, Polled, Settled
    fn drain(&mut self) -> Result<(), ScriptError> {
        let ctx = self.ctx;
        loop {
            match self.vm.run_job() {
                Job::Idle => {
                    let state = ctx.state();
                    state.checkpoint();
                    if state.deferred.is_empty() {
                        return Ok(());
                    }
                    self.settle_deferred();
                }
                Job::Ran => {}
                Job::Threw if ctx.state().ended() => ctx.swallow(),
                Job::Threw => return Err(ScriptError::engine(&self.exception())),
            }
        }
    }

    /// docs/spec/runtime/engine.yaml, Batched
    fn settle_deferred(&mut self) {
        let ctx = self.ctx;
        let mut batch = std::mem::take(&mut ctx.state().deferred);
        for Deferred { settle, value } in &batch {
            if settle.call(&ctx.undefined(), [value]).is_err() {
                ctx.swallow();
            }
        }
        batch.clear();
        let deferred = &mut ctx.state().deferred;
        if deferred.is_empty() {
            *deferred = batch;
        }
    }

    /// docs/spec/runtime/engine.yaml, Settled
    fn conclude(&mut self, run: RunId, kind: Kind, result: Result<Held<'static>, Thrown>) {
        let ctx = self.ctx;
        if ctx.state().ended() {
            if result.is_err() {
                ctx.swallow();
            }
            drop(result);
            self.exceeded(run);
            return;
        }
        let Ok(result) = result else {
            let thrown = ctx.exception();
            drop(ctx.state().take_rejection(run));
            self.threw(run, &thrown);
            return;
        };
        if result.is_promise() && result.promise_state() == PromiseState::Unsettled {
            let state = ctx.state();
            let spent = state.segment.spent();
            let budget = state.segment.budget;
            report(ctx, run, &result);
            ctx.state().runs.entry(run).or_default().pending = Some(Unsettled {
                kind,
                promise: result,
                spent,
                budget,
            });
            return;
        }
        self.settle(run, result);
    }

    /// docs/spec/runtime/engine.yaml, Settled
    fn settle(&mut self, run: RunId, result: Held<'static>) {
        let ctx = self.ctx;
        let (fulfilled, value) = if result.is_promise() {
            let fulfilled = result.promise_state() == PromiseState::Fulfilled;
            let value = result.promise_result();
            ctx.state().handled(&result);
            drop(result);
            (fulfilled, value)
        } else {
            (true, result)
        };
        if !fulfilled {
            drop(ctx.state().take_rejection(run));
            self.threw(run, &value);
            return;
        }
        self.returned(run, value);
    }

    /// docs/spec/runtime/engine.yaml, Settled
    fn settle_pending(&mut self, again: RunId) {
        let ctx = self.ctx;
        let state = ctx.state();
        state.ready.insert(again);
        let ready: Vec<RunId> = std::mem::take(&mut state.ready)
            .into_iter()
            .filter(|run| {
                state.runs.get(run).is_some_and(|record| {
                    record.pending.as_ref().is_some_and(|held| {
                        held.promise.promise_state() != PromiseState::Unsettled
                            || record.awaited.is_empty()
                    })
                })
            })
            .collect();
        for run in ready {
            let Some(Unsettled { promise, .. }) = ctx
                .state()
                .runs
                .get_mut(&run)
                .and_then(|record| record.pending.take())
            else {
                continue;
            };
            if promise.promise_state() == PromiseState::Unsettled {
                drop(promise);
                drop(ctx.state().take_rejection(run));
                self.finish(run, unstacked(None, "Error", NEVER));
            } else {
                self.settle(run, promise);
            }
            ctx.state().prune(run);
        }
    }

    /// docs/spec/errors/codes.yaml, Forged; docs/spec/runtime/shim.yaml, Timed
    fn finish(&mut self, run: RunId, outcome: Outcome<'_>) {
        let state = self.ctx.state();
        state.forget(run);
        if let Some(port) = state.port.port() {
            port.finish(run, outcome);
        }
    }

    /// docs/spec/runtime/engine.yaml, Ended
    fn exceeded(&mut self, run: RunId) {
        let state = self.ctx.state();
        let ended = match state.segment.ended {
            Some(Failed::Exceeded(message)) => Some(Failed::Exceeded(message)),
            None => None,
            Some(Failed::Ended(_) | Failed::Rejected(_)) => state.segment.ended.take(),
        };
        drop(state.take_rejection(run));
        match ended {
            Some(Failed::Rejected(reason)) => self.threw(run, &reason),
            Some(Failed::Ended(Abort { code, message })) => {
                let name = if code.is_some() {
                    "ConvexEmbeddedError"
                } else {
                    ""
                };
                self.finish(run, unstacked(code, name, &message));
            }
            Some(Failed::Exceeded(message)) => self.finish(run, Outcome::Exceeded(message)),
            None => self.finish(run, Outcome::Exceeded(budget::MESSAGE)),
        }
        // docs/spec/runtime/engine.yaml, Memory
        self.vm.run_gc();
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn returned(&mut self, run: RunId, value: Held<'static>) {
        let ctx = self.ctx;
        let mut out = std::mem::take(&mut ctx.state().out);
        let written = texted(&value, &mut out);
        drop(value);
        self.finish(
            run,
            match written {
                Ok(()) => Outcome::Returned(&out),
                Err(Unspelled::Deep) => Outcome::Nested,
                Err(unspelled @ Unspelled::Unread) => unstacked(None, "Error", unspelled.message()),
            },
        );
        ctx.state().out = out;
    }

    fn threw(&mut self, run: RunId, thrown: &Held<'static>) {
        let ctx = self.ctx;
        // docs/spec/errors/codes.yaml, Forged
        let built = ctx.state().runs.get(&run).is_some_and(|record| {
            record
                .coded
                .iter()
                .any(|coded| coded.error.strict_equals(thrown))
        });
        let decoded = scripted(ctx, |script| &script.decoded);
        let spelling = ctx.state().spelling.take();
        let extracted = spelling
            .as_ref()
            .and_then(|spelling| spelling.extracted(ctx, thrown, &decoded, built));
        let described = match (&spelling, &extracted) {
            (Some(spelling), None) => Some(spelling.described(ctx, thrown)),
            _ => None,
        };
        ctx.state().spelling = spelling;
        let held = match &extracted {
            Some(read) if !read.data.is_undefined() => read.data.dup(),
            _ => ctx.undefined(),
        };
        // docs/spec/errors/codes.yaml, Typed
        let code = held.property(c"code");
        let current = code.is_string().then(|| code.text()).flatten();
        // docs/spec/errors/codes.yaml, Rethrown
        let carrier = extracted.as_ref().map(|read| &read.message);
        // docs/spec/errors/codes.yaml, Forged
        let coded = ctx.state().runs.get_mut(&run).and_then(|record| {
            let at = record.coded.iter().position(|coded| {
                let same = |current: &Text<'_>| current.str() == &*coded.code;
                carrier.is_some_and(|carrier| coded.carried_by(carrier))
                    && current.as_ref().is_none_or(same)
                    || current.as_ref().is_some_and(same) && coded.error.strict_equals(thrown)
            })?;
            Some(record.coded.swap_remove(at))
        });
        let forged = coded.is_none()
            && current
                .as_ref()
                .is_some_and(|current| current.str().starts_with("EMBEDDED_"));
        let kept = if coded.is_some() {
            held.property(c"data")
        } else if forged {
            ctx.undefined()
        } else {
            held.dup()
        };
        let data = if kept.is_undefined() {
            None
        } else {
            spelled(ctx, &kept)
        };
        self.finish(
            run,
            Outcome::Threw(port::Thrown {
                code: coded.as_ref().map(|coded| &*coded.code),
                refusal: coded.as_ref().and_then(|coded| coded.refusal.as_deref()),
                name: match &coded {
                    Some(coded) => &coded.name,
                    None if forged => "Error",
                    None => extracted.as_ref().map_or_default(|read| read.name.as_str()),
                },
                message: described
                    .as_deref()
                    .or_else(|| extracted.as_ref().map(|read| read.text.as_str()))
                    .unwrap_or_default(),
                stack: extracted
                    .as_ref()
                    .map_or_default(|read| read.stack.as_str()),
                data: data.as_deref(),
            }),
        );
    }

    /// docs/spec/runtime/engine.yaml, Failures
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn exception(&self) -> String {
        describe(&self.ctx.exception())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // docs/spec/runtime/engine.yaml, Freed
        self.state.as_mut().close();
    }
}

/// docs/spec/runtime/engine.yaml, Failures
#[cold]
#[optimize(size)]
#[inline(never)]
fn describe(thrown: &Held<'_>) -> String {
    let message = (!thrown.is_undefined()).then(|| thrown.text()).flatten();
    let stack = thrown.property(c"stack");
    let stack = (!stack.is_undefined()).then(|| stack.text()).flatten();
    let mut out = message.map_or_else(String::new, |text| text.str().to_owned());
    if let Some(stack) = stack
        && !stack.str().is_empty()
    {
        out.push('\n');
        out.push_str(stack.str());
    }
    out
}

const fn unstacked<'a>(code: Option<&'a str>, name: &'a str, message: &'a str) -> Outcome<'a> {
    Outcome::Threw(port::Thrown {
        code,
        refusal: None,
        name,
        message,
        stack: "",
        data: None,
    })
}

fn scripted(ctx: &Context, pick: fn(&Script) -> &Held<'static>) -> Held<'_> {
    match &ctx.state().script {
        Some(script) => pick(script).dup(),
        None => ctx.undefined(),
    }
}

fn made<'c>(ctx: &'c Context, value: Result<Held<'c>, Thrown>) -> Held<'c> {
    value.unwrap_or_else(|Thrown| ctx.exception())
}

/// docs/spec/runtime/engine.yaml, Port
fn raise(ctx: &Context, message: &str) -> Thrown {
    match ctx.error(message) {
        Ok(error) => ctx.throw(error),
        Err(thrown) => thrown,
    }
}

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unspelled {
    /// docs/spec/runtime/engine.yaml, Encoded
    Deep,
    /// docs/spec/runtime/engine.yaml, Encoded
    Unread,
}

impl Unspelled {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Deep => "a value nested deeper than Convex admits",
            Self::Unread => "",
        }
    }
}

/// docs/spec/runtime/engine.yaml, Encoded
pub(crate) fn texted(text: &Held<'_>, out: &mut Vec<u8>) -> Result<(), Unspelled> {
    if !text.is_string() {
        return Err(Unspelled::Unread);
    }
    let Some(text) = text.text() else {
        return Err(Unspelled::Unread);
    };
    let read = std::str::from_utf8(text.bytes())
        .map_err(|_| Unspelled::Unread)
        .and_then(|text| {
            storage::json::encode_into(text, out).map_err(|error| match error {
                storage::StorageError::Decode { got, .. }
                    if got.starts_with(storage::json::NESTED) =>
                {
                    Unspelled::Deep
                }
                _ => Unspelled::Unread,
            })
        });
    #[cfg(feature = "tally")]
    crate::tally::encoded(out.len());
    read
}

/// docs/spec/runtime/shim.yaml, Spelled
fn spelled(ctx: &Context, value: &Held<'_>) -> Option<Vec<u8>> {
    let spell = scripted(ctx, |script| &script.spelled);
    let Ok(text) = spell.call(&ctx.undefined(), [value]) else {
        ctx.swallow();
        return None;
    };
    let mut out = Vec::new();
    let written = texted(&text, &mut out);
    written.ok().map(|()| out)
}

/// docs/spec/runtime/engine.yaml, Port
pub(crate) fn refused<'c>(ctx: &'c Context, rejected: &Rejected<'_>) -> Held<'c> {
    let string = |text: &str| made(ctx, ctx.string(text));
    let kept = rejected.data.and_then(|data| {
        let placeholder = scripted(ctx, |script| &script.placeholder);
        ctx.state().builder.build(ctx, data, &placeholder).ok()
    });
    let name = rejected.name.unwrap_or("Error");
    // docs/spec/errors/names.yaml, Embedded, Convex
    let value = if let Some(code) = rejected.code.filter(|_| name != "Error") {
        let data = made(ctx, ctx.object());
        data.set(c"code", string(code));
        if let Some(refusal) = rejected.refusal {
            data.set(c"refusal", string(refusal));
        }
        if let Some(kept) = kept {
            data.set(c"data", kept);
        }
        let message = string(rejected.message);
        let refused = scripted(ctx, |script| &script.refused);
        let Ok(built) = refused.call(&ctx.undefined(), [&message, &data]) else {
            return ctx.exception();
        };
        built
    } else {
        let value = made(ctx, ctx.error(rejected.message));
        value.define(c"name", string(name));
        if let Some(kept) = kept {
            value.define(c"data", kept);
        }
        value
    };
    if let Some(code) = rejected.code {
        // docs/spec/errors/codes.yaml, Rethrown
        let message = (!rejected.message.is_empty()).then(|| value.property(c"message"));
        let state = ctx.state();
        state
            .runs
            .entry(state.segment.run)
            .or_default()
            .coded
            .push(Coded {
                error: value.dup().keep(),
                message: message.map(Held::keep),
                name: name.into(),
                code: code.into(),
                refusal: rejected
                    .refusal
                    .filter(|refusal| !refusal.is_empty())
                    .map(Into::into),
            });
    }
    value
}

/// docs/spec/runtime/engine.yaml, Port, Ended
fn live<'p>(ctx: &Context) -> Option<&'p mut dyn Port> {
    let state = ctx.state();
    state.port.port().filter(|_| !state.ended())
}

/// docs/spec/runtime/engine.yaml, Port
pub(crate) const PORT: &[Entry] = &[
    entry(c"read", 2, read),
    entry(c"write", 2, write),
    entry(c"effect", 2, effect),
    entry(c"sync", 2, sync),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Read,
    Write,
    Sync,
}

/// docs/spec/runtime/engine.yaml, Port
type Ported<'p> = (u32, &'p mut dyn Port, Vec<u8>);

/// docs/spec/runtime/engine.yaml, Port
fn ported<'p>(call: &Call<'_>) -> Result<Ported<'p>, Fault> {
    let ctx = call.ctx;
    let op = call.arg(0).to_int32()?;
    let Some(port) = live(ctx) else {
        return Err(raise(ctx, "the port is called outside a run").into());
    };
    let mut out = std::mem::take(&mut ctx.state().out);
    if let Err(unspelled) = texted(&call.arg(1), &mut out) {
        ctx.state().out = out;
        return Err(raise(ctx, unspelled.message()).into());
    }
    Ok((op.cast_unsigned(), port, out))
}

/// docs/spec/runtime/engine.yaml, Port, Batched
fn exchange<'c>(call: &mut Call<'c>, verb: Verb) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let (op, port, out) = ported(call)?;
    let answer = match verb {
        Verb::Read | Verb::Sync => port.read(op, &out),
        Verb::Write => port.write(op, &out),
    };
    let (rejected, value) = match answer {
        Ok(answered) => match built(ctx, &answered) {
            Some(value) => (false, value),
            None => (
                true,
                made(
                    ctx,
                    ctx.error("the port answered bytes that are not a value"),
                ),
            ),
        },
        Err(rejected) => (true, refused(ctx, &rejected)),
    };
    ctx.state().out = out;
    if verb == Verb::Sync {
        return if rejected {
            Err(ctx.throw(value).into())
        } else {
            Ok(value)
        };
    }
    let (promise, [resolve, reject]) = ctx.promise()?;
    let settle = if rejected { reject } else { resolve };
    ctx.state().deferred.push(Deferred {
        settle: settle.keep(),
        value: value.keep(),
    });
    Ok(promise)
}

/// docs/spec/runtime/engine.yaml, Port, Built; docs/spec/fields/disclosure.yaml, Accessors
fn built<'c>(ctx: &'c Context, answered: &Answered<'_>) -> Option<Held<'c>> {
    let placeholder = scripted(ctx, |script| &script.placeholder);
    let build = |bytes: &[u8]| ctx.state().builder.build(ctx, bytes, &placeholder).ok();
    let value = build(answered.value)?;
    if let Some(row) = answered.row {
        value.set(c"row", build(row)?);
    }
    if let Some((handed, under)) = answered.handed
        && Disclosure::hand(ctx, &value, handed, under).is_err()
    {
        return None;
    }
    Some(value)
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
pub(crate) fn asked<'c>(ctx: &'c Context, op: u32, args: &[u8]) -> Result<Held<'c>, Thrown> {
    let Some(port) = live(ctx) else {
        return Err(raise(ctx, "the port is called outside a run"));
    };
    match port.read(op, args) {
        Ok(answered) => {
            let placeholder = scripted(ctx, |script| &script.placeholder);
            ctx.state()
                .builder
                .build(ctx, answered.value, &placeholder)
                .map_err(|_| raise(ctx, "the port answered bytes that are not a value"))
        }
        Err(rejected) => Err(ctx.throw(refused(ctx, &rejected))),
    }
}

fn read<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    exchange(call, Verb::Read)
}

fn write<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    exchange(call, Verb::Write)
}

fn sync<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    exchange(call, Verb::Sync)
}

/// docs/spec/runtime/engine.yaml, Port
fn effect<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let (op, port, out) = ported(call)?;
    ctx.state().out = out;
    let (promise, settle) = ctx.promise()?;
    let state = ctx.state();
    let id = Effect(state.next_effect);
    state.next_effect += 1;
    match port.effect(op, &state.out, id) {
        Ok(()) => {
            let run = state.segment.run;
            state.awaiting.insert(id, run);
            state
                .runs
                .entry(run)
                .or_default()
                .awaited
                .insert(id, settle.map(Held::keep));
            Ok(promise)
        }
        Err(rejected) => {
            drop((promise, settle));
            Err(ctx.throw(refused(ctx, &rejected)).into())
        }
    }
}

/// docs/spec/mutations/nested.yaml, Random
pub(crate) fn draw(ctx: &Context, work: &mut dyn FnMut(&mut Random)) {
    if ctx.state().segment.body == Body::Import {
        return work(&mut ctx.state().random);
    }
    let mut kept = false;
    native::context::part(ctx, 1).with_bytes_mut(&mut |bytes| {
        if let Ok(bytes) = <&mut [u8; 4]>::try_from(bytes) {
            let mut random = Random {
                state: u32::from_le_bytes(*bytes),
            };
            work(&mut random);
            *bytes = random.state.to_le_bytes();
            kept = true;
        }
    });
    if !kept {
        work(&mut ctx.state().random);
    }
}

/// docs/spec/runtime/engine.yaml, Settled
fn report(ctx: &Context, run: RunId, promise: &Held<'_>) {
    let half = |bits: u64| ctx.number(f64::from(u32::try_from(bits).unwrap_or(0).cast_signed()));
    let (low, high) = (half(run.0 & 0xffff_ffff), half(run.0 >> 32));
    if let Ok(ready) = ctx.closure(1, Data::Settled, [&low, &high]) {
        drop(promise.then(&ready, &ready));
    }
}

/// docs/spec/runtime/engine.yaml, Settled; docs/spec/fields/disclosure.yaml, Accessors
pub(crate) fn called<'c>(
    ctx: &'c Context,
    magic: Data,
    this: &Held<'c>,
    args: Args<'c>,
    data: Args<'c>,
) -> Result<Held<'c>, Thrown> {
    match magic {
        Data::Get => disclosure::access(ctx, false, this, args, data),
        Data::Set => disclosure::access(ctx, true, this, args, data),
        Data::Settled => {
            let half = |at| data.get(at).to_int32().unwrap_or_default().cast_unsigned();
            let run = u64::from(half(1)) << 32 | u64::from(half(0));
            ctx.state().ready.insert(RunId(run));
            Ok(ctx.undefined())
        }
    }
}

/// docs/spec/runtime/engine.yaml, Clock; docs/spec/runtime/globals.yaml, Drawn
pub(crate) fn date<'c>(
    ctx: &'c Context,
    new_target: &Held<'_>,
    args: Args<'c>,
) -> Result<Held<'c>, Thrown> {
    let state = ctx.state();
    let now = ctx.number(state.wall());
    let Some(original) = state.date.as_ref().map(Held::dup) else {
        return Ok(ctx.undefined());
    };
    if new_target.is_undefined() {
        let printed = original.construct_with(&original, [&now])?;
        let to_string = printed
            .get(c"toString")
            .unwrap_or_else(|Thrown| ctx.undefined());
        return to_string.call(&printed, []);
    }
    if args.len() == 0 {
        return original.construct_with(new_target, [&now]);
    }
    original.construct(new_target, args.raw())
}

/// docs/spec/runtime/engine.yaml, Warm; docs/spec/runtime/modules.yaml, Lazy
pub(crate) fn load(ctx: &Context, name: &[u8]) -> Option<Module> {
    let Ok(name) = std::str::from_utf8(name) else {
        raise(ctx, "an import names a module the pack does not hold");
        return None;
    };
    module(ctx, name)
}

/// docs/spec/runtime/engine.yaml, Warm
pub(crate) fn module(ctx: &Context, name: &str) -> Option<Module> {
    if let Some(module) = ctx.state().read.get(name) {
        return Some(*module);
    }
    let Some(code) = ctx
        .state()
        .leased(name, |state| modules::module(&mut *state.pack, name))
    else {
        raise(ctx, "an import names a module the pack does not hold");
        return None;
    };
    let value = ctx.read_bytecode(code).ok()?;
    let Some(module) = value.module() else {
        drop(value);
        raise(ctx, "a pack's module that is not a module");
        return None;
    };
    // docs/spec/runtime/engine.yaml, Entered
    ctx.state().read.insert(name.into(), module);
    Some(module)
}
