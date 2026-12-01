use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{self, NonNull};

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

use crate::ScriptError;
use crate::budget;
use crate::modules;
use crate::native::{self, Natives, Text};
use crate::port::{Answered, Effect, Kind, Now, Outcome, Port, Rejected, Run, RunId, Thrown};
use crate::region;
use crate::sys::{self, JSContext, JSMallocFunctions, JSModuleDef, JSRuntime, JSValue};
use crate::walk::{Builder, Encoder, Realm, Unencodable};
use value::region::Region;

/// The global object an application's pack defines for the engine to enter it through: its `run`
/// is called with a function's name and its arguments and answers the handler's result or its
/// promise, and its `commitTs`, when defined, is the object a pending commit timestamp is built
/// as.
const ENTRY: &CStr = c"__script";
/// The global object the engine defines for the pack's shim: the port's `read`, `write` and
/// `effect`, each taking an operation's number and its argument.
const PORT: &CStr = c"__port";
/// Convex's text for a handler whose promise nothing can settle any more.
const NEVER: &str = "Returned promise will never resolve";

/// QuickJS-ng with one application's pack loaded, the engine half of the handler port: the core
/// starts a run with [`Engine::run`], answers its reads and writes through [`Port`] while it runs,
/// completes what it awaits with [`Engine::complete`], and takes its outcome in
/// [`Port::finish`].
///
/// One runtime and one context, warm for the engine's life: [`Engine::open`] evaluates the shim, and
/// an application module evaluates once, at the first call of one of its functions, as Convex
/// loads only the called function's module, and keeps its state for every call after
/// (`module`). A run reads only the clock and the seed the core hands it: `Date`,
/// `Math.random`, `performance.now` and `crypto.getRandomValues` are the engine's own.
pub struct Engine {
    runtime: NonNull<JSRuntime>,
    context: NonNull<JSContext>,
    state: NonNull<State>,
    pack: NonNull<Box<dyn ::pack::Pack>>,
    /// Every block the runtime allocates, returned whole when the engine drops, after the runtime
    /// (docs/spec/storage/arenas.md, Regions).
    region: Box<Region>,
}

// SAFETY: QuickJS keeps no thread-local state; the runtime records the stack it runs on, which
// every entry refreshes (`JS_UpdateStackTop`), and the engine is reached through `&mut` alone.
unsafe impl Send for Engine {}

/// What the context holds for the engine's host functions, reached through its opaque pointer.
pub(crate) struct State {
    port: Option<NonNull<dyn Port>>,
    /// The engine's pack, which the module loader and [`module`] read.
    pack: NonNull<Box<dyn ::pack::Pack>>,
    pub(crate) random: Random,
    now: Now,
    /// The clock and seed a module's top level reads as it evaluates: the engine's opening ones,
    /// as Convex's import phase reads its push's, whatever call first reaches the module.
    import: (Now, [u8; 16]),
    /// Every module read from the pack, by name, so a module evaluated by name after an import
    /// read it is that same module.
    read: FxHashMap<Box<str>, NonNull<JSModuleDef>>,
    /// The bytes of every module read, by name, which its functions use in place
    /// (docs/spec/runtime/modules.yaml, Bodies): each read once, dropped with the state, after
    /// the runtime.
    leases: FxHashMap<Box<str>, ::pack::Lease>,
    /// The pack's atom table, from which the runtime interns an atom the first time a lookup, a
    /// read or a body names it (docs/spec/runtime/modules.yaml, Bodies): dropped with the state,
    /// after the runtime.
    #[expect(
        dead_code,
        reason = "held for its bytes, which QuickJS reads through the runtime"
    )]
    atoms: ::pack::Lease,
    /// Each module whose import ended in what QuickJS does not keep as its evaluation's error, by
    /// name: every later evaluation of it ends the same way.
    pub(crate) failed: FxHashMap<Box<str>, Failed>,
    /// The failure of the first module graph that did not link, which every later evaluation
    /// answers.
    pub(crate) unlinked: Option<Ending>,
    /// `performance.timeOrigin`: the wall clock when the pack loaded.
    pub(crate) origin: f64,
    pub(crate) segment: Segment,
    pub(crate) builder: Builder,
    encoder: Encoder,
    placeholder: JSValue,
    object_prototype: JSValue,
    date: JSValue,
    entry: JSValue,
    /// `__script.invalid`: Convex's text for a returned value that is no Convex value.
    invalid: JSValue,
    /// `__script.describe`: the registered functions' metadata, which the pack compiler records.
    #[cfg(feature = "compile")]
    describe: JSValue,
    names: FxHashMap<Box<str>, JSValue>,
    effects: FxHashMap<u64, Waiting>,
    /// The effects each run awaits, by run, so a held run's wait is read without a scan.
    outstanding: FxHashMap<u64, u32>,
    next_effect: u64,
    /// Effect entries examined by a lookup, which the scale gate counts.
    #[cfg(feature = "counters")]
    visits: u64,
    /// Held runs a settle examined, which the scale gate counts.
    #[cfg(feature = "counters")]
    examined: u64,
    pending: BTreeMap<u64, Held>,
    /// Held runs whose promise settled since the last settle: a held promise reports itself, so a
    /// settle examines the runs that changed and not every run held.
    ready: BTreeSet<u64>,
    /// Port answers whose promises settle once the job queue drains, in the order they were made.
    deferred: Vec<Deferred>,
    /// Promises rejected with no handler yet, as QuickJS reports them.
    rejected: Vec<Unhandled>,
    pub(crate) natives: Natives,
}

/// A promise rejected with no handler yet, with its reason and the run whose JavaScript rejected
/// it: only that run fails for it, or, rejected by a module's top level, that module.
struct Unhandled {
    run: RunId,
    importing: bool,
    promise: JSValue,
    reason: JSValue,
}

/// What ended a run past every catch but its budget: Convex's uncatchable developer error, its
/// text the failure's whole message, or a failure of the device itself under its lexicon code.
#[derive(Clone, Debug)]
pub(crate) struct Ending {
    pub(crate) code: Option<&'static str>,
    pub(crate) message: String,
}

/// How a module's import ended where QuickJS keeps no error of its own: a module whose top level
/// ran past its budget or met an uncatchable error is left errored with the interrupt's own
/// error, and one whose top level left a promise rejected is left evaluated.
pub(crate) enum Failed {
    Exceeded,
    /// What ended its import past every catch, the whole failure of every run that reaches it.
    Ended(Ending),
    /// The reason of the first promise its top level rejected with no handler, which every later
    /// evaluation throws.
    Rejected(JSValue),
}

/// What a run held while a module's top level ran in its place, which [`State::resume`] restores.
pub(crate) struct Caller {
    segment: Segment,
    now: Now,
    random: Random,
    /// Polls the run had spent in this engine call that its interrupt handler had not yet seen.
    unseen: u64,
}

/// How a module's top level ended, beside what its evaluation answered.
pub(crate) struct Imported {
    pub(crate) exceeded: bool,
    pub(crate) failed: Option<Ending>,
    /// The reason of the first promise the top level left rejected with no handler.
    pub(crate) rejected: Option<JSValue>,
}

/// An effect a run awaits: the run, and the resolving functions of the promise it awaits.
struct Waiting {
    run: RunId,
    settle: [JSValue; 2],
}

/// A run whose promise is pending across engine calls: an action awaiting its effects.
struct Held {
    kind: Kind,
    promise: JSValue,
    spent: u64,
    budget: Option<u64>,
}

/// The run whose JavaScript is on the stack in the engine's current call: what its budget has
/// spent before this call and in it, and the clock it reads.
pub(crate) struct Segment {
    pub(crate) run: RunId,
    pub(crate) kind: Kind,
    /// Interrupt handler calls the run spent in earlier engine calls.
    base: u64,
    /// Interrupt handler calls the run may spend, when Convex's execution limit holds it.
    budget: Option<u64>,
    /// Interrupt handler calls in this engine call.
    calls: u64,
    /// The interrupt counter when this call began, from which the polls in it are counted.
    start: c_int,
    pub(crate) exceeded: bool,
    /// What ended the run past every catch (`run.fail`, a failure of the device).
    pub(crate) failed: Option<Ending>,
    /// docs/spec/mutations/nested.yaml, Dangling
    rejection: Option<JSValue>,
    /// Whether a module's top level is on the stack: Convex's import phase, where an action's
    /// async operations are refused (`require_executing`).
    pub(crate) importing: bool,
}

impl Segment {
    /// Whether the run has ended past every catch: its budget spent, or a developer error.
    pub(crate) fn ended(&self) -> bool {
        self.exceeded || self.failed.is_some() || self.rejection.is_some()
    }

    /// Interrupt handler calls the run has spent.
    fn spent(&self) -> u64 {
        self.base + self.calls
    }

    /// Polls spent in this engine call by the interpreter, which the handler has not yet seen.
    fn unseen(&self, ctx: *mut JSContext) -> u64 {
        // SAFETY: the context is live.
        let counter = unsafe { sys::JS_GetInterruptCounter(ctx) };
        0u64.saturating_add_signed(i64::from(self.start) - i64::from(counter))
    }
}

/// `Math.random`'s and `crypto.getRandomValues`' generator: the deployment's `seedEntropy`
/// (`packages/embedded/src/lib/entropy.ts`), a 32-bit counter hashed to a word a draw, so the
/// deployment's replay of a replicated mutation draws what the device drew. A run's seed is that
/// generator's state, in its first four bytes.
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

    /// The next draw, a float in [0, 1).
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

pub(crate) fn state<'a>(ctx: *mut JSContext) -> &'a mut State {
    // SAFETY: every context the engine makes holds its `State` as its opaque pointer from before
    // any JavaScript runs until the engine drops, and a host function is called only while the
    // engine's own call is on the stack, which reaches the state through this pointer alone.
    unsafe { &mut *sys::JS_GetContextOpaque(ctx).cast::<State>() }
}

impl State {
    /// Marks `promise` handled: one the engine reads itself, whose rejection fails no run.
    pub(crate) fn handled(&mut self, ctx: *mut JSContext, promise: JSValue) {
        if let Some(at) = self
            .rejected
            .iter()
            .position(|held| held.promise.ptr() == promise.ptr())
        {
            let held = self.rejected.remove(at);
            // SAFETY: both are references the tracker took.
            unsafe {
                sys::JS_FreeValue(ctx, held.promise);
                sys::JS_FreeValue(ctx, held.reason);
            }
        }
    }

    /// Puts a module's import in place of the run on the stack, as Convex's import phase runs
    /// before its request: the engine's import clock and seed, the seed's generator fresh, and a
    /// budget of its own, Convex's per-request limit where the run is held to one, so an import
    /// costs the same whichever run first reaches it and however much that run has spent. The
    /// run's kind stays, which decides what the top level may do as Convex's environment of that
    /// kind decides it.
    pub(crate) fn import(&mut self, ctx: *mut JSContext) -> Caller {
        let (now, seed) = self.import;
        // SAFETY: the context is live.
        let start = unsafe { sys::JS_GetInterruptCounter(ctx) };
        let segment = Segment {
            run: self.segment.run,
            kind: self.segment.kind,
            base: 0,
            budget: self.segment.budget.map(|_| budget::CALLS),
            calls: 0,
            start,
            exceeded: false,
            failed: None,
            rejection: None,
            importing: true,
        };
        let unseen = self.segment.unseen(ctx);
        Caller {
            segment: std::mem::replace(&mut self.segment, segment),
            now: std::mem::replace(&mut self.now, now),
            random: std::mem::replace(&mut self.random, Random::seeded(seed)),
            unseen,
        }
    }

    /// Restores the run [`State::import`] stood aside, its clock, draws and spent work as they
    /// were, and answers how the import ended.
    pub(crate) fn resume(&mut self, ctx: *mut JSContext, mut caller: Caller) -> Imported {
        // SAFETY: the context is live.
        let counter = unsafe { sys::JS_GetInterruptCounter(ctx) };
        caller.segment.start =
            counter.saturating_add(c_int::try_from(caller.unseen).unwrap_or(c_int::MAX));
        let import = std::mem::replace(&mut self.segment, caller.segment);
        self.now = caller.now;
        self.random = caller.random;
        let mut rejected = None;
        for Unhandled {
            promise, reason, ..
        } in self.rejected.extract_if(.., |held| held.importing)
        {
            // SAFETY: both are references the tracker took; the first reason is handed on.
            unsafe {
                sys::JS_FreeValue(ctx, promise);
                if rejected.is_none() {
                    rejected = Some(reason);
                } else {
                    sys::JS_FreeValue(ctx, reason);
                }
            }
        }
        Imported {
            exceeded: import.exceeded,
            failed: import.failed,
            rejected,
        }
    }

    pub(crate) fn realm(&self, ctx: *mut JSContext) -> Realm {
        Realm {
            ctx,
            placeholder: self.placeholder,
            object_prototype: self.object_prototype,
        }
    }

    /// `Date.now()` for the code on the stack.
    pub(crate) fn wall(&self) -> f64 {
        self.now.wall_ms
    }

    /// `performance.now()` for the code on the stack: a query's stays at its start; a mutation's
    /// and an action's advance by the work it has done since, as Convex's advance with the time
    /// it runs.
    pub(crate) fn monotonic(&self, ctx: *mut JSContext) -> f64 {
        if self.segment.kind == Kind::Query {
            return self.now.mono_ms;
        }
        let segment = &self.segment;
        let polls = segment.calls * budget::POLLS_PER_CALL + segment.unseen(ctx);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a run's polls stay far below 2^53"
        )]
        let spent = polls as f64 * budget::MS_PER_POLL;
        self.now.mono_ms + spent
    }
}

impl Engine {
    /// Creates the runtime and its context and evaluates the entry module of the application
    /// `pack` holds as its [`APP`](crate::APP) section, which defines `__script`, at `now` and
    /// drawing from `seed`: the clock and seed every module's top level reads as it evaluates,
    /// kept in its state for every run, as Convex keeps it. `Intl` reads ICU's data from the
    /// same pack's `icu` section, an item at its first use.
    pub fn open(
        mut pack: ::pack::Installed,
        now: Now,
        seed: [u8; 16],
    ) -> Result<Self, ScriptError> {
        Self::verify(&mut pack)?;
        let entries: Box<dyn ::pack::Pack> = Box::new(pack.fork());
        let chunks: Box<dyn ::pack::Pack> = Box::new(pack.fork());
        let mut pack: Box<dyn ::pack::Pack> = Box::new(pack);
        let entry = modules::entry(&mut *pack)?;
        let region = Box::new(Region::new());
        let runtime =
            NonNull::new(runtime(&region)).ok_or_else(|| ScriptError::engine("no runtime"))?;
        // SAFETY: the runtime was just made and has interned no atom of its own; the table's bytes
        // are the lease the state keeps until after the runtime is freed.
        let installed = modules::atoms(&mut *pack).filter(|atoms| unsafe {
            sys::JS_InstallPackAtoms(runtime.as_ptr(), atoms.as_ptr(), atoms.len()) == 0
        });
        let Some(atoms) = installed else {
            // SAFETY: nothing else holds the runtime.
            unsafe { sys::JS_FreeRuntime(runtime.as_ptr()) };
            return Err(ScriptError::pack(
                "a pack whose atoms the engine cannot install",
            ));
        };
        let pack = NonNull::from(Box::leak(Box::new(pack)));
        let state = NonNull::from(Box::leak(Box::new(State {
            port: None,
            pack,
            random: Random::seeded(seed),
            now,
            import: (now, seed),
            read: FxHashMap::default(),
            leases: FxHashMap::default(),
            atoms,
            failed: FxHashMap::default(),
            unlinked: None,
            origin: now.wall_ms,
            segment: Segment {
                run: RunId(0),
                kind: Kind::Query,
                base: 0,
                budget: Some(budget::CALLS),
                calls: 0,
                start: 0,
                exceeded: false,
                failed: None,
                rejection: None,
                importing: false,
            },
            builder: Builder::default(),
            encoder: Encoder::default(),
            placeholder: JSValue::UNDEFINED,
            object_prototype: JSValue::UNDEFINED,
            date: JSValue::UNDEFINED,
            entry: JSValue::UNDEFINED,
            invalid: JSValue::UNDEFINED,
            #[cfg(feature = "compile")]
            describe: JSValue::UNDEFINED,
            names: FxHashMap::default(),
            effects: FxHashMap::default(),
            outstanding: FxHashMap::default(),
            next_effect: 0,
            #[cfg(feature = "counters")]
            visits: 0,
            #[cfg(feature = "counters")]
            examined: 0,
            pending: BTreeMap::new(),
            ready: BTreeSet::new(),
            deferred: Vec::new(),
            rejected: Vec::new(),
            natives: Natives::open(entries, chunks),
        })));
        // SAFETY: `runtime` is live; a context that fails to create is freed with it below.
        let context = unsafe { context(runtime.as_ptr()) };
        let Some(context) = NonNull::new(context) else {
            // SAFETY: the runtime, state and pack were created above and nothing else holds them.
            unsafe {
                sys::JS_FreeRuntime(runtime.as_ptr());
                drop(Box::from_raw(state.as_ptr()));
                drop(Box::from_raw(pack.as_ptr()));
            }
            return Err(ScriptError::engine("no context"));
        };
        let mut engine = Self {
            runtime,
            context,
            state,
            pack,
            region,
        };
        engine.install();
        engine.load(&entry)?;
        Ok(engine)
    }

    /// Refuses a `pack` this engine cannot open: one whose ICU data is not Convex's, or that
    /// names no entry module. Nothing is made.
    ///
    /// # Errors
    /// [`ScriptError`] naming what the pack lacks.
    pub fn verify(pack: &mut ::pack::Installed) -> Result<(), ScriptError> {
        if pack.manifest().section("icu").map(|section| section.digest) != Some(icu::DATA) {
            return Err(ScriptError::pack("a pack whose ICU data is not Convex's"));
        }
        modules::entry(pack).map(drop)
    }

    fn ctx(&self) -> *mut JSContext {
        self.context.as_ptr()
    }

    fn rt(&self) -> *mut JSRuntime {
        self.runtime.as_ptr()
    }

    /// The host functions and the clock and seed a run reads, over the context's own.
    fn install(&mut self) {
        let ctx = self.ctx();
        let opaque: *mut c_void = self.state.as_ptr().cast();
        // SAFETY: the context is live and its opaque is the engine's state; every value made here
        // is either handed to a define (which takes it) or freed.
        unsafe {
            sys::JS_SetContextOpaque(ctx, opaque);
            sys::JS_SetModuleLoaderFunc(self.rt(), None, Some(load), ptr::null_mut());
            sys::JS_SetInterruptHandler(self.rt(), Some(interrupt), opaque);
            sys::JS_SetPackRefusal(self.rt(), Some(unreadable));
            sys::JS_SetHostPromiseRejectionTracker(self.rt(), Some(track), opaque);
            let global = sys::JS_GetGlobalObject(ctx);
            let port = sys::JS_NewObject(ctx);
            define(ctx, port, c"read", function(ctx, read, c"read", 2));
            define(ctx, port, c"write", function(ctx, write, c"write", 2));
            define(ctx, port, c"effect", function(ctx, effect, c"effect", 2));
            define(ctx, port, c"sync", function(ctx, sync, c"sync", 2));
            define(ctx, global, PORT, port);
            native::install(ctx, global);

            let math = sys::JS_GetPropertyStr(ctx, global, c"Math".as_ptr());
            // Convex deletes `Math.random` and `Date` and assigns its own, which leaves each an
            // enumerable property (`udf-runtime/src/setup.ts`, `00_date.ts`).
            enumerable(ctx, math, c"random", function(ctx, random, c"random", 0));
            sys::JS_FreeValue(ctx, math);

            let object = sys::JS_GetPropertyStr(ctx, global, c"Object".as_ptr());
            let state = state(ctx);
            state.object_prototype = sys::JS_GetPropertyStr(ctx, object, c"prototype".as_ptr());
            sys::JS_FreeValue(ctx, object);

            let original = sys::JS_GetPropertyStr(ctx, global, c"Date".as_ptr());
            let frozen = sys::JS_NewCFunction2(
                ctx,
                date,
                c"Date".as_ptr(),
                0,
                sys::JS_CFUNC_CONSTRUCTOR_OR_FUNC,
                0,
            );
            let prototype = sys::JS_GetPropertyStr(ctx, original, c"prototype".as_ptr());
            sys::JS_DefinePropertyValueStr(
                ctx,
                prototype,
                c"constructor".as_ptr(),
                sys::JS_DupValue(ctx, frozen),
                sys::JS_PROP_CONFIGURABLE_WRITABLE,
            );
            sys::JS_DefinePropertyValueStr(ctx, frozen, c"prototype".as_ptr(), prototype, 0);
            for name in [c"parse", c"UTC"] {
                let method = sys::JS_GetPropertyStr(ctx, original, name.as_ptr());
                define(ctx, frozen, name, method);
            }
            define(ctx, frozen, c"now", function(ctx, wall, c"now", 0));
            enumerable(ctx, global, c"Date", frozen);
            state.date = original;
            sys::JS_FreeValue(ctx, global);
        }
    }

    /// Evaluates the pack's entry module and takes `__script` from what it defined.
    fn load(&mut self, entry: &str) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        self.begin(RunId(0), Kind::Query, 0, Some(budget::CALLS));
        let code = leased(ctx, entry, |held| {
            // SAFETY: the pack lives as long as the engine and nothing else reads it now.
            modules::module(unsafe { &mut **held.pack.as_ptr() }, entry)
        })
        .ok_or_else(|| ScriptError::pack("a pack without its entry module"))?;
        // SAFETY: the context is live and `code` is the bytes the state keeps until after the
        // runtime is freed, which the module's functions use in place.
        let module = unsafe {
            sys::JS_ReadObject(ctx, code.as_ptr(), code.len(), sys::JS_READ_OBJ_BYTECODE)
        };
        if module.is_exception() {
            return Err(ScriptError::load(self.exception()));
        }
        // SAFETY: `module` is the module value read above, which `JS_EvalFunction` takes.
        let evaluated = unsafe {
            if sys::JS_ResolveModule(ctx, module) < 0 {
                sys::JS_FreeValue(ctx, module);
                return Err(ScriptError::load(self.exception()));
            }
            sys::JS_EvalFunction(ctx, module)
        };
        if evaluated.is_exception() {
            return Err(ScriptError::load(self.exception()));
        }
        self.drain()?;
        self.forget_rejections(RunId(0));
        // SAFETY: `evaluated` is the promise a module's evaluation answers, freed once.
        let failed = unsafe {
            let failed = sys::JS_IsPromise(evaluated)
                && sys::JS_PromiseState(ctx, evaluated) != sys::JS_PROMISE_FULFILLED;
            let reason = if failed {
                sys::JS_PromiseResult(ctx, evaluated)
            } else {
                JSValue::UNDEFINED
            };
            sys::JS_FreeValue(ctx, evaluated);
            failed.then_some(reason)
        };
        if let Some(reason) = failed {
            return Err(ScriptError::load(self.describe(reason)));
        }
        // SAFETY: the context is live; the global and `__script` references are freed here and
        // `run`, `invalid` and `commitTs` are kept, owned by the state. `__script` leaves the
        // global object, so no application module reaches it.
        unsafe {
            let global = sys::JS_GetGlobalObject(ctx);
            let entry = sys::JS_GetPropertyStr(ctx, global, ENTRY.as_ptr());
            let atom = sys::JS_NewAtom(ctx, ENTRY.as_ptr());
            sys::JS_DeleteProperty(ctx, global, atom, 0);
            sys::JS_FreeAtom(ctx, atom);
            sys::JS_FreeValue(ctx, global);
            let run = sys::JS_GetPropertyStr(ctx, entry, c"run".as_ptr());
            let invalid = sys::JS_GetPropertyStr(ctx, entry, c"invalid".as_ptr());
            #[cfg(feature = "compile")]
            let describe = sys::JS_GetPropertyStr(ctx, entry, c"describe".as_ptr());
            let placeholder = sys::JS_GetPropertyStr(ctx, entry, c"commitTs".as_ptr());
            sys::JS_FreeValue(ctx, entry);
            let state = state(ctx);
            state.placeholder = placeholder;
            state.entry = run;
            state.invalid = invalid;
            #[cfg(feature = "compile")]
            {
                state.describe = describe;
            }
            if !sys::JS_IsFunction(ctx, run) {
                return Err(ScriptError::load(
                    "the pack defines no __script.run".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Starts counting `run`'s work in this engine call over the `base` it spent before, against
    /// its `budget`.
    fn begin(&mut self, run: RunId, kind: Kind, base: u64, budget: Option<u64>) {
        let ctx = self.ctx();
        // SAFETY: the runtime is live and its stack is now this thread's.
        unsafe { sys::JS_UpdateStackTop(self.rt()) };
        // SAFETY: the context is live.
        let start = unsafe { sys::JS_GetInterruptCounter(ctx) };
        // SAFETY: the context is live; the slot takes its own reference to `undefined`. A run
        // starts with no continuation data, as each Convex function starts with an empty
        // async context.
        unsafe { sys::JS_SetContinuationData(ctx, JSValue::UNDEFINED) };
        let ended = std::mem::replace(
            &mut state(ctx).segment,
            Segment {
                run,
                kind,
                base,
                budget,
                calls: 0,
                start,
                exceeded: false,
                failed: None,
                rejection: None,
                importing: false,
            },
        );
        if let Some(reason) = ended.rejection {
            // SAFETY: the reason is a reference the tracker took, which the segment held.
            unsafe { sys::JS_FreeValue(ctx, reason) };
        }
    }

    /// Runs `run`'s handler until it settles or awaits an effect, draining every job it queued.
    /// A settled run is handed to `port.finish` before this returns; one awaiting an effect is
    /// finished by the [`Engine::complete`] that settles it.
    pub fn run(&mut self, port: &mut dyn Port, run: Run<'_>) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        self.begin(
            run.id,
            run.kind,
            0,
            (run.bounded && run.kind != Kind::Action).then_some(budget::CALLS),
        );
        let held = state(ctx);
        held.random = Random::seeded(run.seed);
        held.now = run.now;
        let name = self.name(run.function)?;
        let state = state(ctx);
        let Ok(args) = state.builder.build(ctx, run.args, state.placeholder) else {
            // SAFETY: `name` is the reference `name` answered.
            unsafe { sys::JS_FreeValue(ctx, name) };
            return Err(ScriptError::engine("arguments that are not a value"));
        };
        let _bound = Bound::new(ctx, port);
        let call = [name, args];
        // SAFETY: `entry` is the pack's live `__script.run`; the arguments are owned here and
        // freed after the call.
        let result = unsafe {
            let result = sys::JS_Call(ctx, state.entry, JSValue::UNDEFINED, 2, call.as_ptr());
            sys::JS_FreeValue(ctx, name);
            sys::JS_FreeValue(ctx, args);
            result
        };
        let drained = self.drain();
        self.conclude(run.id, run.kind, result);
        self.settle_pending(run.id.0);
        drained
    }

    /// Completes the effect a handler awaits with its answer, or rejects it with an `Error` of the
    /// message, carrying the data of a `ConvexError`, and runs every job that queued; each run that settles is handed to
    /// `port.finish`.
    pub fn complete(
        &mut self,
        port: &mut dyn Port,
        now: Now,
        effect: Effect,
        answer: Result<&[u8], Rejected<'_>>,
    ) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        let state = state(ctx);
        #[cfg(feature = "counters")]
        {
            state.visits += 1;
        }
        let Some(Waiting {
            run,
            settle: [resolve, reject],
            ..
        }) = state.effects.remove(&effect.0)
        else {
            return Err(ScriptError::engine("an effect the engine is not awaiting"));
        };
        if let Some(count) = state.outstanding.get_mut(&run.0) {
            *count -= 1;
            if *count == 0 {
                state.outstanding.remove(&run.0);
            }
        }
        let (kind, base, budget) = state
            .pending
            .get(&run.0)
            .map_or((Kind::Action, 0, None), |held| {
                (held.kind, held.spent, held.budget)
            });
        self.begin(run, kind, base, budget);
        let state = self::state(ctx);
        state.now = now;
        let (settle, value) = match answer {
            Ok(bytes) => match state.builder.build(ctx, bytes, state.placeholder) {
                Ok(value) => (resolve, value),
                Err(_) => (
                    reject,
                    error(ctx, "the effect answered bytes that are not a value"),
                ),
            },
            Err(rejected) => (reject, refused(ctx, &rejected)),
        };
        let _bound = Bound::new(ctx, port);
        // SAFETY: the resolving functions are the ones `JS_NewPromiseCapability` answered for
        // this effect, owned by it and freed once, with the value they settle it with.
        unsafe {
            let result = sys::JS_Call(ctx, settle, JSValue::UNDEFINED, 1, &raw const value);
            sys::JS_FreeValue(ctx, result);
            sys::JS_FreeValue(ctx, value);
            sys::JS_FreeValue(ctx, resolve);
            sys::JS_FreeValue(ctx, reject);
        }
        let drained = self.drain();
        let segment = &self::state(ctx).segment;
        let spent = segment.spent();
        if segment.ended() {
            if let Some(held) = self::state(ctx).pending.remove(&run.0) {
                // SAFETY: the pending promise is a live value the state owned.
                unsafe { sys::JS_FreeValue(ctx, held.promise) };
            }
            self.exceeded(run);
        } else if let Some(held) = self::state(ctx).pending.get_mut(&run.0) {
            held.spent = spent;
        }
        self.settle_pending(run.0);
        drained
    }

    /// Returns to the system the region's spans nothing is lent from.
    pub fn release(&self) {
        self.region.release();
    }

    /// What the runtime's region maps and lends.
    #[must_use]
    pub fn held(&self) -> value::region::Held {
        self.region.held()
    }

    /// What the engine's runtime holds, as QuickJS counts it.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn memory(&self) -> crate::sys::Memory {
        let mut memory = crate::sys::Memory::default();
        // SAFETY: the runtime is live and `memory` has `JSMemoryUsage`'s layout.
        unsafe { crate::sys::JS_ComputeMemoryUsage(self.rt(), &raw mut memory) };
        memory
    }

    /// Effect entries the engine's lookups have examined.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn visits(&self) -> u64 {
        state(self.ctx()).visits
    }

    /// Held runs the engine's settles have examined.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn examined(&self) -> u64 {
        state(self.ctx()).examined
    }

    /// What the pack's `__script.describe` answers: every registered function's metadata, as the
    /// value encoding of the array it returns.
    #[cfg(feature = "compile")]
    pub(crate) fn functions(&mut self) -> Result<Vec<u8>, ScriptError> {
        let ctx = self.ctx();
        self.begin(RunId(0), Kind::Query, 0, Some(budget::CALLS));
        let describe = state(ctx).describe;
        // SAFETY: `describe` is the pack's live `__script.describe`, which takes no argument.
        let answer = unsafe { sys::JS_Call(ctx, describe, JSValue::UNDEFINED, 0, ptr::null()) };
        if answer.is_exception() {
            return Err(ScriptError::load(self.exception()));
        }
        let (encoder, written) = encode(ctx, answer);
        // SAFETY: `answer` is owned here.
        unsafe { sys::JS_FreeValue(ctx, answer) };
        let bytes = written
            .map(|()| encoder.out.clone())
            .map_err(|unencodable| ScriptError::engine(unencodable.message()));
        state(ctx).encoder = encoder;
        bytes
    }

    /// The JavaScript string of a function's name, interned once for the engine's life.
    fn name(&mut self, function: &str) -> Result<JSValue, ScriptError> {
        let ctx = self.ctx();
        let state = state(ctx);
        let name = if let Some(name) = state.names.get(function) {
            *name
        } else {
            // SAFETY: `function` is live UTF-8 of `len` bytes, which QuickJS copies.
            let name =
                unsafe { sys::JS_NewStringLen(ctx, function.as_ptr().cast(), function.len()) };
            if name.is_exception() {
                return Err(ScriptError::engine("no memory for a function's name"));
            }
            state.names.insert(function.into(), name);
            name
        };
        // SAFETY: `name` is a string the state holds.
        Ok(unsafe { sys::JS_DupValue(ctx, name) })
    }

    /// Runs every queued job. A job throws past its own promise only from QuickJS's allocation
    /// failures, and from the interrupt that ends a run past its budget, after which every job
    /// still queued is interrupted at its first poll and dropped with it.
    fn drain(&mut self) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        let mut job = ptr::null_mut();
        loop {
            // SAFETY: the runtime is live.
            match unsafe { sys::JS_ExecutePendingJob(self.rt(), &raw mut job) } {
                0 => {
                    self.checkpoint();
                    if state(ctx).deferred.is_empty() {
                        return Ok(());
                    }
                    self.settle_deferred();
                }
                1 => {}
                _ if state(ctx).segment.ended() => {
                    // SAFETY: the context holds the interrupt's exception, dropped here.
                    unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
                }
                _ => return Err(ScriptError::engine(&self.exception())),
            }
        }
    }

    /// Settles every deferred port answer, in the order the run asked for them: the batch the
    /// jobs queued before them made. The batch's buffer is the next batch's, unless a settle
    /// deferred another answer.
    fn settle_deferred(&mut self) {
        let ctx = self.ctx();
        let mut batch = std::mem::take(&mut state(ctx).deferred);
        for &Deferred {
            settle,
            other,
            value,
        } in &batch
        {
            // SAFETY: the resolving functions and the value are owned by the deferred answer and
            // freed once; the call's result is dropped.
            unsafe {
                let result = sys::JS_Call(ctx, settle, JSValue::UNDEFINED, 1, &raw const value);
                if result.is_exception() {
                    sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                }
                sys::JS_FreeValue(ctx, result);
                sys::JS_FreeValue(ctx, value);
                sys::JS_FreeValue(ctx, settle);
                sys::JS_FreeValue(ctx, other);
            }
        }
        batch.clear();
        let held = &mut state(ctx).deferred;
        if held.is_empty() {
            *held = batch;
        }
    }

    /// Hands `run`'s outcome to the port, or keeps its promise while an effect it awaits can
    /// still settle it: `result` is what its entry call answered, after the jobs it queued ran.
    fn conclude(&mut self, run: RunId, kind: Kind, result: JSValue) {
        let ctx = self.ctx();
        if state(ctx).segment.ended() {
            // SAFETY: `result` is the call's answer, owned here; an exception it marks is the
            // interrupt's or the developer error's, dropped.
            unsafe {
                if result.is_exception() {
                    sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                }
                sys::JS_FreeValue(ctx, result);
            }
            self.exceeded(run);
            return;
        }
        if result.is_exception() {
            // SAFETY: the context holds the exception the call threw.
            let thrown = unsafe { sys::JS_GetException(ctx) };
            self.forget_rejections(run);
            self.threw(run, thrown);
            return;
        }
        // SAFETY: `result` is a live value owned here.
        let pending = unsafe {
            sys::JS_IsPromise(result)
                && sys::JS_PromiseState(ctx, result) == sys::JS_PROMISE_PENDING
        };
        if pending {
            let held = state(ctx);
            let spent = held.segment.spent();
            let budget = held.segment.budget;
            held.pending.insert(
                run.0,
                Held {
                    kind,
                    promise: result,
                    spent,
                    budget,
                },
            );
            // SAFETY: `result` is the live pending promise just filed.
            unsafe { report(ctx, run.0, result) };
            return;
        }
        self.settle(run, result);
    }

    /// Hands `result`, a settled promise or a value, to the port as the run's outcome.
    fn settle(&mut self, run: RunId, result: JSValue) {
        let ctx = self.ctx();
        // SAFETY: `result` is a live value owned here.
        let (fulfilled, value) = unsafe {
            if sys::JS_IsPromise(result) {
                let fulfilled = sys::JS_PromiseState(ctx, result) == sys::JS_PROMISE_FULFILLED;
                let value = sys::JS_PromiseResult(ctx, result);
                self.handled(result);
                sys::JS_FreeValue(ctx, result);
                (fulfilled, value)
            } else {
                (true, result)
            }
        };
        if !fulfilled {
            self.forget_rejections(run);
            self.threw(run, value);
            return;
        }
        self.returned(run, value);
    }

    /// Settles each held run whose promise settled since the last settle, and `again`, the run
    /// this call ran or completed an effect of, and fails each whose promise nothing can settle:
    /// one that awaits no effect. Only these can have changed: a held run's promise reports its
    /// settling ([`report`]), and a run's effects are awaited or not as its own calls make them.
    fn settle_pending(&mut self, again: u64) {
        let ctx = self.ctx();
        let engine = state(ctx);
        engine.ready.insert(again);
        let candidates = std::mem::take(&mut engine.ready);
        #[cfg(feature = "counters")]
        {
            engine.examined += candidates.len() as u64;
        }
        let ready: Vec<u64> = candidates
            .into_iter()
            .filter(|run| {
                engine.pending.get(run).is_some_and(|held| {
                    // SAFETY: each pending promise is a live value the state owns.
                    let pending = unsafe { sys::JS_PromiseState(ctx, held.promise) }
                        == sys::JS_PROMISE_PENDING;
                    !pending || !engine.outstanding.contains_key(run)
                })
            })
            .collect();
        for run in ready {
            let Some(Held { promise, .. }) = state(ctx).pending.remove(&run) else {
                continue;
            };
            // SAFETY: the promise is a live value the state owned.
            let pending = unsafe { sys::JS_PromiseState(ctx, promise) } == sys::JS_PROMISE_PENDING;
            if pending {
                // SAFETY: the promise is owned here once removed from the state.
                unsafe { sys::JS_FreeValue(ctx, promise) };
                self.forget_rejections(RunId(run));
                self.failed(RunId(run), NEVER);
            } else {
                self.settle(RunId(run), promise);
            }
        }
    }

    fn port(&mut self) -> Option<&mut dyn Port> {
        state(self.ctx()).port.map(|port| {
            // SAFETY: the port is bound for the engine's call that is on the stack (`Bound`).
            unsafe { &mut *port.as_ptr() }
        })
    }

    /// Finishes a run that ended past every catch: its budget spent, or Convex's uncatchable
    /// developer error, whose text is its failure's whole message.
    fn exceeded(&mut self, run: RunId) {
        if let Some(reason) = state(self.ctx()).segment.rejection.take() {
            self.forget_rejections(run);
            self.threw(run, reason);
            return;
        }
        self.forget_rejections(run);
        let failed = state(self.ctx()).segment.failed.take();
        if let Some(port) = self.port() {
            match &failed {
                Some(Ending { code, message }) => port.finish(
                    run,
                    Outcome::Threw(Thrown {
                        code: *code,
                        refusal: None,
                        name: if code.is_some() {
                            "ConvexEmbeddedError"
                        } else {
                            ""
                        },
                        message,
                        stack: "",
                        data: None,
                    }),
                ),
                None => port.finish(run, Outcome::Exceeded(budget::MESSAGE)),
            }
        }
    }

    fn failed(&mut self, run: RunId, message: &str) {
        if let Some(port) = self.port() {
            port.finish(
                run,
                Outcome::Threw(Thrown {
                    code: None,
                    refusal: None,
                    name: "Error",
                    message,
                    stack: "",
                    data: None,
                }),
            );
        }
    }

    /// Hands the port what `run` returned, encoded: a getter the encode reads (a row's
    /// collaborative field built on first read) runs there, and what it throws is the run's
    /// failure, as Convex's serialization of the result throws it.
    fn returned(&mut self, run: RunId, value: JSValue) {
        let ctx = self.ctx();
        let (encoder, written) = encode(ctx, value);
        if written == Err(Unencodable::Thrown) {
            state(ctx).encoder = encoder;
            // SAFETY: `value` is owned here; the encode left the exception a getter threw.
            let thrown = unsafe {
                sys::JS_FreeValue(ctx, value);
                sys::JS_GetException(ctx)
            };
            if state(ctx).segment.ended() {
                // SAFETY: the interrupt's or the developer error's exception, dropped.
                unsafe { sys::JS_FreeValue(ctx, thrown) };
                self.exceeded(run);
            } else {
                self.forget_rejections(run);
                self.threw(run, thrown);
            }
            return;
        }
        let refused = written
            .err()
            .map(|unencodable| self.invalid(value, unencodable));
        // SAFETY: `value` is owned here.
        unsafe { sys::JS_FreeValue(ctx, value) };
        if let Some(port) = self.port() {
            match &refused {
                None => port.finish(run, Outcome::Returned(&encoder.out)),
                Some(message) => port.finish(
                    run,
                    Outcome::Threw(Thrown {
                        code: None,
                        refusal: None,
                        name: "Error",
                        message,
                        stack: "",
                        data: None,
                    }),
                ),
            }
        }
        state(ctx).encoder = encoder;
    }

    /// Convex's text for a returned `value` that is no Convex value, which the shim's
    /// `__script.invalid` words as Convex's `convexToJson` does; the encoder's own otherwise.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn invalid(&mut self, value: JSValue, unencodable: Unencodable) -> String {
        let ctx = self.ctx();
        let invalid = state(ctx).invalid;
        // SAFETY: `invalid` is the shim's live function, `value` a live value it reads; the
        // answer and any exception it threw are freed once.
        unsafe {
            if !sys::JS_IsFunction(ctx, invalid) {
                return unencodable.message().to_owned();
            }
            let answer = sys::JS_Call(ctx, invalid, JSValue::UNDEFINED, 1, &raw const value);
            if answer.is_exception() {
                sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                return unencodable.message().to_owned();
            }
            let text = Text::of(ctx, answer);
            sys::JS_FreeValue(ctx, answer);
            if text.str().is_empty() {
                unencodable.message().to_owned()
            } else {
                text.str().to_owned()
            }
        }
    }

    fn threw(&mut self, run: RunId, thrown: JSValue) {
        let ctx = self.ctx();
        let text = |field: &CStr| -> Text {
            // SAFETY: `thrown` is live; the property's reference is freed once its text is read.
            unsafe {
                let value = sys::JS_GetPropertyStr(ctx, thrown, field.as_ptr());
                let value = if value.is_exception() {
                    sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                    JSValue::UNDEFINED
                } else {
                    value
                };
                let text = Text::of(ctx, value);
                sys::JS_FreeValue(ctx, value);
                text
            }
        };
        // SAFETY: `thrown` is a live value.
        let error = unsafe { sys::JS_IsError(thrown) };
        let described = (!error && thrown.is_object()).then(|| described(ctx, thrown));
        let (name, message, stack) = if error {
            (text(c"name"), text(c"message"), text(c"stack"))
        } else if thrown.is_object() {
            (Text::empty(ctx), Text::empty(ctx), Text::empty(ctx))
        } else {
            (Text::empty(ctx), Text::of(ctx, thrown), Text::empty(ctx))
        };
        let data = if thrown.is_object() {
            // SAFETY: `thrown` is a live object; the property's reference is freed here.
            unsafe {
                let data = sys::JS_GetPropertyStr(ctx, thrown, c"data".as_ptr());
                let encoded =
                    (!data.is_undefined() && !data.is_exception()).then(|| encode(ctx, data));
                sys::JS_FreeValue(ctx, data);
                encoded
            }
        } else {
            None
        };
        let code = error
            .then(|| text(c"code"))
            .filter(|code| code.str().starts_with("EMBEDDED_"));
        let refusal = code.as_ref().map(|_| text(c"refusal"));
        // SAFETY: `thrown` is owned here.
        unsafe { sys::JS_FreeValue(ctx, thrown) };
        let data = data.and_then(|(encoder, written)| written.is_ok().then_some(encoder));
        if let Some(port) = self.port() {
            port.finish(
                run,
                Outcome::Threw(Thrown {
                    code: code.as_ref().map(Text::str),
                    refusal: refusal
                        .as_ref()
                        .map(Text::str)
                        .filter(|refusal| !refusal.is_empty()),
                    name: name.str(),
                    message: described.as_deref().unwrap_or_else(|| message.str()),
                    stack: stack.str(),
                    data: data.as_ref().map(|encoder| encoder.out.as_slice()),
                }),
            );
        }
        if let Some(encoder) = data {
            state(ctx).encoder = encoder;
        }
    }

    /// docs/spec/mutations/nested.yaml, Dangling
    fn checkpoint(&mut self) {
        let ctx = self.ctx();
        let held = state(ctx);
        let run = held.segment.run;
        if run == RunId(0) || held.segment.importing || held.segment.ended() {
            return;
        }
        if !held
            .rejected
            .iter()
            .any(|held| held.run == run && !held.importing)
        {
            return;
        }
        let reason = self.take_rejection(run);
        state(ctx).segment.rejection = reason;
    }

    /// Marks `promise` handled: a run's own promise, which the engine reads.
    fn handled(&mut self, promise: JSValue) {
        let ctx = self.ctx();
        state(ctx).handled(ctx, promise);
    }

    /// The reason of the first promise `run` rejected with no handler, which fails it; its other
    /// such promises are dropped, and another run's stay with it.
    fn take_rejection(&mut self, run: RunId) -> Option<JSValue> {
        let ctx = self.ctx();
        let mut first = None;
        for Unhandled {
            promise, reason, ..
        } in state(ctx).rejected.extract_if(.., |held| held.run == run)
        {
            // SAFETY: both are references the tracker took; the first reason is handed on.
            unsafe {
                sys::JS_FreeValue(ctx, promise);
                if first.is_none() {
                    first = Some(reason);
                } else {
                    sys::JS_FreeValue(ctx, reason);
                }
            }
        }
        first
    }

    fn forget_rejections(&mut self, run: RunId) {
        if let Some(reason) = self.take_rejection(run) {
            // SAFETY: the reason is owned here.
            unsafe { sys::JS_FreeValue(self.ctx(), reason) };
        }
    }

    /// The pending exception's message and stack, which the context no longer holds after.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn exception(&self) -> String {
        // SAFETY: the context is live; the exception is owned by `describe`.
        let thrown = unsafe { sys::JS_GetException(self.ctx()) };
        self.describe(thrown)
    }

    /// A thrown value's message and stack, as a load failure reports it; the value is freed.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn describe(&self, thrown: JSValue) -> String {
        let ctx = self.ctx();
        let message = Text::of(ctx, thrown);
        // SAFETY: `thrown` is live; the stack's reference is freed once its text is read.
        let stack = unsafe {
            let stack = if thrown.is_object() {
                sys::JS_GetPropertyStr(ctx, thrown, c"stack".as_ptr())
            } else {
                JSValue::UNDEFINED
            };
            let stack = if stack.is_exception() {
                sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                JSValue::UNDEFINED
            } else {
                stack
            };
            let text = Text::of(ctx, stack);
            sys::JS_FreeValue(ctx, stack);
            sys::JS_FreeValue(ctx, thrown);
            text
        };
        let mut out = message.str().to_owned();
        if !stack.str().is_empty() {
            out.push('\n');
            out.push_str(stack.str());
        }
        out
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let ctx = self.ctx();
        // SAFETY: every value the state holds is a reference it owns, freed once before the
        // context and the runtime that made them; the state and the pack were leaked from boxes
        // in `open` and are reclaimed last.
        unsafe {
            let state = state(ctx);
            for value in [
                state.placeholder,
                state.object_prototype,
                state.date,
                state.entry,
                state.invalid,
            ] {
                sys::JS_FreeValue(ctx, value);
            }
            #[cfg(feature = "compile")]
            sys::JS_FreeValue(ctx, state.describe);
            for (_, name) in state.names.drain() {
                sys::JS_FreeValue(ctx, name);
            }
            for (
                _,
                Waiting {
                    settle: [resolve, reject],
                    ..
                },
            ) in state.effects.drain()
            {
                sys::JS_FreeValue(ctx, resolve);
                sys::JS_FreeValue(ctx, reject);
            }
            for held in std::mem::take(&mut state.pending).into_values() {
                sys::JS_FreeValue(ctx, held.promise);
            }
            for deferred in state.deferred.drain(..) {
                sys::JS_FreeValue(ctx, deferred.settle);
                sys::JS_FreeValue(ctx, deferred.other);
                sys::JS_FreeValue(ctx, deferred.value);
            }
            for held in state.rejected.drain(..) {
                sys::JS_FreeValue(ctx, held.promise);
                sys::JS_FreeValue(ctx, held.reason);
            }
            for (_, failed) in state.failed.drain() {
                if let Failed::Rejected(reason) = failed {
                    sys::JS_FreeValue(ctx, reason);
                }
            }
            state.natives.shim.close(ctx);
            sys::JS_FreeContext(ctx);
            sys::JS_FreeRuntime(self.rt());
            drop(Box::from_raw(self.state.as_ptr()));
            drop(Box::from_raw(self.pack.as_ptr()));
        }
    }
}

/// The port a host function reaches while one of the engine's calls is on the stack, unbound
/// when the call returns, so no host function reaches a port past the borrow it came from.
struct Bound {
    ctx: *mut JSContext,
}

impl Bound {
    fn new(ctx: *mut JSContext, port: &mut dyn Port) -> Self {
        let port = NonNull::from(port);
        // SAFETY: the lifetime is erased only for the duration of this guard, which lives inside
        // the call that borrowed `port` and clears it on drop.
        let port: NonNull<dyn Port> = unsafe { std::mem::transmute(port) };
        state(ctx).port = Some(port);
        Self { ctx }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        state(self.ctx).port = None;
    }
}

static HOOKS: JSMallocFunctions = JSMallocFunctions {
    calloc: Some(region::calloc),
    malloc: Some(region::malloc),
    free: Some(region::free),
    realloc: Some(region::realloc),
    usable: Some(region::usable),
};

/// A runtime allocating from `region` alone (docs/spec/storage/arenas.md, Regions).
fn runtime(region: &Region) -> *mut JSRuntime {
    // SAFETY: the hooks live for the program; the region outlives the runtime, which the engine
    // frees before it.
    unsafe { sys::JS_NewRuntime2(&raw const HOOKS, ptr::from_ref(region).cast_mut().cast()) }
}

/// A context with every intrinsic `JS_NewContext` adds but `performance`, the native `WeakRef` and
/// `FinalizationRegistry` (the shim installs Convex's, which never let go of their targets) and
/// eval, whose absence makes `eval` and the `Function` constructors throw the `EvalError` V8's
/// `--disallow-code-generation-from-strings` does; with `DOMException`.
unsafe fn context(rt: *mut JSRuntime) -> *mut JSContext {
    // SAFETY: `rt` is live; each intrinsic is added to the context just made.
    unsafe {
        let ctx = sys::JS_NewContextRaw(rt);
        if ctx.is_null() {
            return ctx;
        }
        let failed = sys::JS_AddIntrinsicBaseObjects(ctx) != 0
            || sys::JS_AddIntrinsicDate(ctx) != 0
            || sys::JS_AddIntrinsicRegExp(ctx) != 0
            || sys::JS_AddIntrinsicJSON(ctx) != 0
            || sys::JS_AddIntrinsicProxy(ctx) != 0
            || sys::JS_AddIntrinsicMapSet(ctx) != 0
            || sys::JS_AddIntrinsicTypedArrays(ctx) != 0
            || sys::JS_AddIntrinsicPromise(ctx) != 0
            || sys::JS_AddIntrinsicDOMException(ctx) != 0
            || sys::JS_AddIntrinsicAToB(ctx) != 0;
        if failed {
            sys::JS_FreeContext(ctx);
            return ptr::null_mut();
        }
        ctx
    }
}

unsafe fn define(ctx: *mut JSContext, object: JSValue, name: &CStr, value: JSValue) {
    // SAFETY: the caller passes a live object of `ctx` and a value it hands over.
    unsafe {
        sys::JS_DefinePropertyValueStr(
            ctx,
            object,
            name.as_ptr(),
            value,
            sys::JS_PROP_CONFIGURABLE_WRITABLE,
        );
    }
}

unsafe fn enumerable(ctx: *mut JSContext, object: JSValue, name: &CStr, value: JSValue) {
    // SAFETY: the caller passes a live object of `ctx` and a value it hands over.
    unsafe {
        sys::JS_DefinePropertyValueStr(
            ctx,
            object,
            name.as_ptr(),
            value,
            sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
        );
    }
}

unsafe fn function(
    ctx: *mut JSContext,
    function: sys::JSCFunction,
    name: &CStr,
    length: c_int,
) -> JSValue {
    // SAFETY: the caller passes a live context; `name` outlives the call.
    unsafe {
        sys::JS_NewCFunction2(
            ctx,
            function,
            name.as_ptr(),
            length,
            sys::JS_CFUNC_GENERIC,
            0,
        )
    }
}

/// How V8 prints a thrown object that is no `Error`: `#<Object>`, `#<Point>`, its constructor's
/// name (`Object::NoSideEffectsToString`).
#[cold]
#[optimize(size)]
#[inline(never)]
fn described(ctx: *mut JSContext, thrown: JSValue) -> String {
    // SAFETY: `thrown` is a live object; each property's reference is freed once read.
    let name = unsafe {
        let constructor = sys::JS_GetPropertyStr(ctx, thrown, c"constructor".as_ptr());
        let name = if constructor.is_object() {
            sys::JS_GetPropertyStr(ctx, constructor, c"name".as_ptr())
        } else {
            JSValue::UNDEFINED
        };
        sys::JS_FreeValue(ctx, constructor);
        let text = if name.is_string() {
            Text::of(ctx, name).str().to_owned()
        } else {
            String::new()
        };
        sys::JS_FreeValue(ctx, name);
        text
    };
    format!("#<{}>", if name.is_empty() { "Object" } else { &name })
}

/// `value` encoded by the state's encoder taken out of it, which the caller puts back once it has
/// read the bytes: a getter the encode runs may call the port, which then encodes with an encoder
/// of its own and never writes into these bytes.
fn encode(ctx: *mut JSContext, value: JSValue) -> (Encoder, Result<(), Unencodable>) {
    let state = state(ctx);
    let realm = state.realm(ctx);
    let mut encoder = std::mem::take(&mut state.encoder);
    let written = encoder.encode(realm, value);
    (encoder, written)
}

/// A new `Error` of `message`.
fn error(ctx: *mut JSContext, message: &str) -> JSValue {
    // SAFETY: the context is live; the message string is handed to the error's define.
    unsafe {
        let error = sys::JS_NewError(ctx);
        let text = sys::JS_NewStringLen(ctx, message.as_ptr().cast(), message.len());
        define(ctx, error, c"message", text);
        error
    }
}

/// A new `Error` of what the port refused with: its message, `name`, `code` and `refusal`, and the
/// `data` of a `ConvexError`.
fn refused(ctx: *mut JSContext, rejected: &Rejected<'_>) -> JSValue {
    let value = error(ctx, rejected.message);
    for (name, text) in [
        (c"name", rejected.name),
        (c"code", rejected.code),
        (c"refusal", rejected.refusal),
    ] {
        if let Some(text) = text {
            // SAFETY: the error is a live object of `ctx`; `define` takes the string.
            unsafe {
                let text = sys::JS_NewStringLen(ctx, text.as_ptr().cast(), text.len());
                define(ctx, value, name, text);
            }
        }
    }
    if let Some(data) = rejected.data {
        let state = state(ctx);
        if let Ok(data) = state.builder.build(ctx, data, state.placeholder) {
            // SAFETY: the error is a live object of `ctx`; `define` takes the data.
            unsafe { define(ctx, value, c"data", data) };
        }
    }
    value
}

fn throw(ctx: *mut JSContext, message: &str) -> JSValue {
    // SAFETY: the context takes the error; the call answers the exception marker.
    unsafe { sys::JS_Throw(ctx, error(ctx, message)) }
}

fn argument(values: *mut JSValue, count: c_int, at: usize) -> JSValue {
    if usize::try_from(count).is_ok_and(|count| at < count) {
        // SAFETY: QuickJS passes `count` live arguments at `values`.
        unsafe { *values.add(at) }
    } else {
        JSValue::UNDEFINED
    }
}

/// QuickJS's interrupt handler, once per [`budget::POLLS_PER_CALL`] polls: it counts the run's
/// work, and interrupts the run once the work passes the run's budget, and every poll after.
unsafe extern "C" fn interrupt(_rt: *mut JSRuntime, opaque: *mut c_void) -> c_int {
    // SAFETY: the opaque is the engine's state, live as long as its runtime.
    let segment = unsafe { &mut (*opaque.cast::<State>()).segment };
    segment.calls += 1;
    if segment.failed.is_some() || segment.rejection.is_some() {
        return 1;
    }
    if segment.exceeded
        || segment
            .budget
            .is_some_and(|budget| segment.spent() > budget)
    {
        segment.exceeded = true;
        return 1;
    }
    0
}

/// QuickJS's refusal of a function body that fails its bounds at its first call: the run ends
/// past every catch, failed as a pack the engine refuses at open is
/// (docs/spec/runtime/modules.yaml, Bodies).
unsafe extern "C" fn unreadable(ctx: *mut JSContext, reason: *const c_char) {
    // SAFETY: QuickJS hands a NUL-terminated reason, live for this call.
    let reason = unsafe { CStr::from_ptr(reason) }.to_string_lossy();
    let message = format!("a function body the engine cannot read: {reason}");
    let code = ScriptError::pack(&message).code();
    let segment = &mut state(ctx).segment;
    if segment.failed.is_none() {
        segment.failed = Some(Ending {
            code: Some(code),
            message,
        });
    }
}

/// QuickJS's promise rejection tracker: a promise rejected with no handler is kept until one is
/// added, and fails its run if none is by the time the run settles.
unsafe extern "C" fn track(
    ctx: *mut JSContext,
    promise: JSValue,
    reason: JSValue,
    handled: bool,
    opaque: *mut c_void,
) {
    // SAFETY: the opaque is the engine's state, live as long as its runtime.
    let state = unsafe { &mut *opaque.cast::<State>() };
    let rejected = &mut state.rejected;
    if handled {
        if let Some(at) = rejected
            .iter()
            .position(|held| held.promise.ptr() == promise.ptr())
        {
            let held = rejected.remove(at);
            // SAFETY: both are references the tracker took.
            unsafe {
                sys::JS_FreeValue(ctx, held.promise);
                sys::JS_FreeValue(ctx, held.reason);
            }
        }
        return;
    }
    // SAFETY: both are live values of the context, kept by their own references.
    unsafe {
        rejected.push(Unhandled {
            run: state.segment.run,
            importing: state.segment.importing,
            promise: sys::JS_DupValue(ctx, promise),
            reason: sys::JS_DupValue(ctx, reason),
        });
    }
}

/// Files `run` as ready when `promise` settles, by a reaction on it.
///
/// # Safety
/// `promise` is a live promise of `ctx`.
unsafe fn report(ctx: *mut JSContext, run: u64, promise: JSValue) {
    let mut data = [
        JSValue::number(f64::from(
            u32::try_from(run & 0xffff_ffff).unwrap_or(0).cast_signed(),
        )),
        JSValue::number(f64::from(
            u32::try_from(run >> 32).unwrap_or(0).cast_signed(),
        )),
    ];
    // SAFETY: the context is live; `data` is copied into the function, and the function and the
    // promise the reaction derives are freed here.
    unsafe {
        let ready = sys::JS_NewCFunctionData(ctx, settled, 1, 0, 2, data.as_mut_ptr());
        let derived = sys::JS_PromiseThen(ctx, promise, ready, ready);
        sys::JS_FreeValue(ctx, derived);
        sys::JS_FreeValue(ctx, ready);
    }
}

/// The reaction of a held run's promise: files the run it carries as ready.
unsafe extern "C" fn settled(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
    _magic: c_int,
    data: *mut JSValue,
) -> JSValue {
    let mut parts = [0_i32; 2];
    for (at, part) in parts.iter_mut().enumerate() {
        // SAFETY: the function holds the two numbers `report` gave it.
        unsafe { sys::JS_ToInt32(ctx, part, *data.add(at)) };
    }
    let run = u64::from(parts[1].cast_unsigned()) << 32 | u64::from(parts[0].cast_unsigned());
    state(ctx).ready.insert(run);
    JSValue::UNDEFINED
}

/// The port while a run that has not spent its budget is on the stack: a run past it reaches the
/// core no more, whatever its remaining jobs do before their interrupt.
fn live(ctx: *mut JSContext) -> Option<NonNull<dyn Port>> {
    let state = state(ctx);
    state.port.filter(|_| !state.segment.ended())
}

/// A port answer whose promise the engine settles once the jobs queued before it have run.
struct Deferred {
    settle: JSValue,
    other: JSValue,
    value: JSValue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Read,
    Write,
    Sync,
}

/// `__port.read(op, argument)`, `__port.write(op, argument)` and `__port.sync(op, argument)`:
/// the argument encoded and the port called, which answers at once from the run's version. A
/// read's or a write's promise settles only once every job queued before it has run, as Convex
/// settles each async syscall a run made in one batch after its microtasks drain; `sync`
/// answers the value itself, as Convex's synchronous syscalls do.
fn call(ctx: *mut JSContext, count: c_int, values: *mut JSValue, verb: Verb) -> JSValue {
    let mut op = 0;
    // SAFETY: the argument is a live value of the context.
    if unsafe { sys::JS_ToInt32(ctx, &raw mut op, argument(values, count, 0)) } < 0 {
        return JSValue::EXCEPTION;
    }
    let Some(port) = live(ctx) else {
        return throw(ctx, "the port is called outside a run");
    };
    let (encoder, written) = encode(ctx, argument(values, count, 1));
    if let Err(unencodable) = written {
        state(ctx).encoder = encoder;
        return throw(ctx, unencodable.message());
    }
    // SAFETY: the port is bound for the engine's call that is on the stack (`Bound`).
    let port = unsafe { &mut *port.as_ptr() };
    let op = op.cast_unsigned();
    let answer = match verb {
        Verb::Read | Verb::Sync => port.read(op, &encoder.out),
        Verb::Write => port.write(op, &encoder.out),
    };
    let state = state(ctx);
    let (reject, value) = match answer {
        Ok(answered) => match built(ctx, state, &answered) {
            Ok(value) => (false, value),
            Err(_) => (
                true,
                error(ctx, "the port answered bytes that are not a value"),
            ),
        },
        Err(rejected) => (true, refused(ctx, &rejected)),
    };
    state.encoder = encoder;
    if verb == Verb::Sync {
        if reject {
            // SAFETY: the context takes the thrown value.
            return unsafe { sys::JS_Throw(ctx, value) };
        }
        return value;
    }
    let mut funcs = [JSValue::UNDEFINED; 2];
    // SAFETY: the context is live; `funcs` receives the promise's two resolving functions.
    let promise = unsafe { sys::JS_NewPromiseCapability(ctx, funcs.as_mut_ptr()) };
    if promise.is_exception() {
        // SAFETY: `value` is owned here.
        unsafe { sys::JS_FreeValue(ctx, value) };
        return promise;
    }
    let [resolve, rejecting] = funcs;
    state.deferred.push(if reject {
        Deferred {
            settle: rejecting,
            other: resolve,
            value,
        }
    } else {
        Deferred {
            settle: resolve,
            other: rejecting,
            value,
        }
    });
    promise
}

/// The value `answered` encodes, its row set on it as `row`.
fn built(
    ctx: *mut JSContext,
    state: &mut State,
    answered: &Answered<'_>,
) -> Result<JSValue, value::Refusal> {
    let value = state
        .builder
        .build(ctx, answered.value, state.placeholder)?;
    let Some(row) = answered.row else {
        return Ok(value);
    };
    match state.builder.build(ctx, row, state.placeholder) {
        Ok(row) => {
            // SAFETY: `value` is the object this build created; the property takes `row`.
            unsafe {
                sys::JS_DefinePropertyValueStr(
                    ctx,
                    value,
                    c"row".as_ptr(),
                    row,
                    sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
                );
            }
            Ok(value)
        }
        Err(refusal) => {
            // SAFETY: `value` is a value this build created and owns.
            unsafe { sys::JS_FreeValue(ctx, value) };
            Err(refusal)
        }
    }
}

unsafe extern "C" fn read(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    call(ctx, count, values, Verb::Read)
}

unsafe extern "C" fn write(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    call(ctx, count, values, Verb::Write)
}

unsafe extern "C" fn sync(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    call(ctx, count, values, Verb::Sync)
}

/// `__port.effect(op, argument)`: a promise the core settles through [`Engine::complete`].
unsafe extern "C" fn effect(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    let mut op = 0;
    // SAFETY: the argument is a live value of the context.
    if unsafe { sys::JS_ToInt32(ctx, &raw mut op, argument(values, count, 0)) } < 0 {
        return JSValue::EXCEPTION;
    }
    let Some(port) = live(ctx) else {
        return throw(ctx, "the port is called outside a run");
    };
    let (encoder, written) = encode(ctx, argument(values, count, 1));
    if let Err(unencodable) = written {
        state(ctx).encoder = encoder;
        return throw(ctx, unencodable.message());
    }
    let state = state(ctx);
    state.encoder = encoder;
    let mut funcs = [JSValue::UNDEFINED; 2];
    // SAFETY: the context is live; `funcs` receives the promise's two resolving functions.
    let promise = unsafe { sys::JS_NewPromiseCapability(ctx, funcs.as_mut_ptr()) };
    if promise.is_exception() {
        return promise;
    }
    let id = Effect(state.next_effect);
    state.next_effect += 1;
    // SAFETY: the port is bound for the engine's call that is on the stack (`Bound`).
    let port = unsafe { &mut *port.as_ptr() };
    match port.effect(op.cast_unsigned(), &state.encoder.out, id) {
        Ok(()) => {
            let run = state.segment.run;
            state.effects.insert(id.0, Waiting { run, settle: funcs });
            *state.outstanding.entry(run.0).or_default() += 1;
            promise
        }
        Err(rejected) => {
            // SAFETY: the promise and its functions were made above and are freed once.
            unsafe {
                sys::JS_FreeValue(ctx, promise);
                sys::JS_FreeValue(ctx, funcs[0]);
                sys::JS_FreeValue(ctx, funcs[1]);
                sys::JS_Throw(ctx, refused(ctx, &rejected))
            }
        }
    }
}

/// `Math.random()`: 53 bits of the run's generator, a float in [0, 1).
unsafe extern "C" fn random(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
) -> JSValue {
    let mut unit = 0.0;
    draw(ctx, &mut |random| unit = random.unit());
    JSValue::number(unit)
}

/// docs/spec/mutations/nested.yaml, Random
pub(crate) fn draw(ctx: *mut JSContext, work: &mut dyn FnMut(&mut Random)) {
    let held = state(ctx);
    if held.segment.importing {
        return work(&mut held.random);
    }
    let generator = native::context::part(ctx, 1);
    let mut size = 0;
    // SAFETY: `generator` is a live value; an `ArrayBuffer`'s bytes stay at the pointer while no
    // JavaScript runs, which a draw does not, and the slot keeps the buffer alive past the free.
    unsafe {
        let bytes = if sys::JS_IsArrayBuffer(generator) {
            sys::JS_GetArrayBuffer(ctx, &raw mut size, generator)
        } else {
            ptr::null_mut()
        };
        sys::JS_FreeValue(ctx, generator);
        if bytes.is_null() || size != 4 {
            return work(&mut held.random);
        }
        let kept = std::slice::from_raw_parts_mut(bytes, 4);
        let mut random = Random {
            state: u32::from_le_bytes([kept[0], kept[1], kept[2], kept[3]]),
        };
        work(&mut random);
        kept.copy_from_slice(&random.state.to_le_bytes());
    }
}

/// `Date.now()`: the run's wall clock.
unsafe extern "C" fn wall(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
) -> JSValue {
    JSValue::number(state(ctx).wall())
}

/// `Date`: QuickJS's own, except that it reads the run's wall clock where it would read the
/// system's (constructed without arguments, or called as a function), and that it constructs
/// QuickJS's own `Date` whatever `new.target` is, as Convex's (`udf-runtime/src/00_date.ts`)
/// returns the original's instance: a subclass's instance is a `Date`, not the subclass's.
unsafe extern "C" fn date(
    ctx: *mut JSContext,
    new_target: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    let state = state(ctx);
    let now = JSValue::number(state.wall());
    // SAFETY: `state.date` is QuickJS's own live `Date`; the arguments are live values of the
    // context, and the date made to print is freed once.
    unsafe {
        if new_target.is_undefined() {
            let printed = sys::JS_CallConstructor2(ctx, state.date, state.date, 1, &raw const now);
            if printed.is_exception() {
                return printed;
            }
            let to_string = sys::JS_GetPropertyStr(ctx, printed, c"toString".as_ptr());
            let text = sys::JS_Call(ctx, to_string, printed, 0, ptr::null());
            sys::JS_FreeValue(ctx, to_string);
            sys::JS_FreeValue(ctx, printed);
            return text;
        }
        if count == 0 {
            return sys::JS_CallConstructor2(ctx, state.date, state.date, 1, &raw const now);
        }
        sys::JS_CallConstructor2(ctx, state.date, state.date, count, values)
    }
}

/// The module loader: a module named by an import is read from the pack on its first import.
unsafe extern "C" fn load(
    ctx: *mut JSContext,
    name: *const c_char,
    _opaque: *mut c_void,
) -> *mut JSModuleDef {
    // SAFETY: QuickJS passes a NUL-terminated name.
    let name = unsafe { CStr::from_ptr(name) };
    let Ok(name) = name.to_str() else {
        throw(ctx, "an import names a module the pack does not hold");
        return ptr::null_mut();
    };
    module(ctx, name).map_or(ptr::null_mut(), NonNull::as_ptr)
}

/// The bytes of the module `name`, which `read` reads from its pack once however often a read
/// of the module is tried: the state keeps them until after the runtime is freed.
pub(crate) fn leased(
    ctx: *mut JSContext,
    name: &str,
    read: impl FnOnce(&mut State) -> Option<::pack::Lease>,
) -> Option<&'static [u8]> {
    if !state(ctx).leases.contains_key(name) {
        let code = read(state(ctx))?;
        state(ctx).leases.insert(name.into(), code);
    }
    let code: &[u8] = state(ctx).leases.get(name)?;
    // SAFETY: a lease's bytes never move while it lives, and the state drops its leases only
    // after the runtime, the last reader of the bytes, is freed.
    Some(unsafe { std::slice::from_raw_parts(code.as_ptr(), code.len()) })
}

/// The module `name`, read from the pack the first time an import or a run names it and the same
/// module after; `None` with the context's exception pending.
pub(crate) fn module(ctx: *mut JSContext, name: &str) -> Option<NonNull<JSModuleDef>> {
    let held = state(ctx);
    if let Some(definition) = held.read.get(name) {
        return Some(*definition);
    }
    let Some(code) = leased(ctx, name, |held| {
        // SAFETY: the pack lives as long as the engine and is read by no one else while a module
        // loads.
        modules::module(unsafe { &mut **held.pack.as_ptr() }, name)
    }) else {
        throw(ctx, "an import names a module the pack does not hold");
        return None;
    };
    // SAFETY: `code` is the bytes the state keeps until after the runtime is freed, which the
    // module's functions use in place. The module value is released once its definition, which
    // the context keeps, is taken.
    let definition = unsafe {
        let module = sys::JS_ReadObject(ctx, code.as_ptr(), code.len(), sys::JS_READ_OBJ_BYTECODE);
        if module.is_exception() {
            return None;
        }
        if module.tag() != sys::JS_TAG_MODULE {
            sys::JS_FreeValue(ctx, module);
            throw(ctx, "a pack's module that is not a module");
            return None;
        }
        let definition = NonNull::new(module.ptr().cast::<JSModuleDef>());
        sys::JS_FreeValue(ctx, module);
        definition?
    };
    // Reading a module may load its static imports, which reenter here: the state is reached
    // again after it.
    state(ctx).read.insert(name.into(), definition);
    Some(definition)
}
