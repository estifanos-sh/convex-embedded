use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{self, NonNull};

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

use crate::ScriptError;
use crate::budget;
use crate::disclosure::Disclosure;
use crate::modules;
use crate::native::{self, Natives, Text};
use crate::port::{Answered, Effect, Kind, Now, Outcome, Port, Rejected, Run, RunId, Thrown};
use crate::region;
use crate::spelling::Speller;
use crate::sys::{self, JSAtom, JSContext, JSMallocFunctions, JSModuleDef, JSRuntime, JSValue};
use crate::walk::{Builder, Encoder, Pass, Realm, Unencodable};

/// docs/spec/runtime/engine.yaml, Warm
const ENTRY: &CStr = c"__script";
/// docs/spec/runtime/engine.yaml, Port
const PORT: &CStr = c"__port";
/// docs/spec/runtime/engine.yaml, Settled
const NEVER: &str = "Returned promise will never resolve";

/// docs/spec/runtime/engine.yaml, Warm, Port, Clock
pub struct Engine {
    runtime: NonNull<JSRuntime>,
    context: NonNull<JSContext>,
    state: NonNull<State>,
    pack: NonNull<Box<dyn ::pack::Pack>>,
    /// docs/spec/storage/arenas.md, Regions; docs/spec/runtime/engine.yaml, Memory
    heap: Box<region::Heap>,
}

// SAFETY: docs/spec/runtime/engine.yaml, Entered
unsafe impl Send for Engine {}

/// docs/spec/runtime/engine.yaml, Entered
pub(crate) struct State {
    port: Option<NonNull<dyn Port>>,
    /// docs/spec/runtime/engine.yaml, Warm
    pack: NonNull<Box<dyn ::pack::Pack>>,
    pub(crate) random: Random,
    now: Now,
    /// docs/spec/runtime/modules.yaml, Import
    import: (Now, [u8; 16]),
    /// docs/spec/runtime/engine.yaml, Warm
    read: FxHashMap<Box<str>, NonNull<JSModuleDef>>,
    /// docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
    leases: FxHashMap<Box<str>, ::pack::Lease>,
    /// docs/spec/runtime/modules.yaml, Bodies
    #[expect(
        dead_code,
        reason = "held for its bytes, which QuickJS reads through the runtime"
    )]
    atoms: ::pack::Lease,
    /// docs/spec/runtime/modules.yaml, Failed
    pub(crate) failed: FxHashMap<Box<str>, Failed>,
    /// docs/spec/runtime/pack/manifest.yaml, Absent
    pub(crate) unlinked: Option<Abort>,
    pub(crate) segment: Segment,
    pub(crate) builder: Builder,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) disclosure: Disclosure,
    encoder: Encoder,
    placeholder: JSValue,
    object_prototype: JSValue,
    /// docs/spec/runtime/engine.yaml, Encoded
    array_map: JSValue,
    /// docs/spec/runtime/engine.yaml, Encoded
    array: JSValue,
    /// docs/spec/runtime/engine.yaml, Encoded
    species: JSAtom,
    /// docs/spec/runtime/engine.yaml, Encoded
    array_species: JSValue,
    /// docs/spec/runtime/engine.yaml, Returned
    spelling: Speller,
    date: JSValue,
    entry: JSValue,
    /// docs/spec/runtime/engine.yaml, Returned
    invalid: JSValue,
    /// docs/spec/runtime/engine.yaml, Returned
    decoded: JSValue,
    /// docs/spec/errors/names.yaml, Embedded
    refused: JSValue,
    /// docs/spec/runtime/engine.yaml, Encoded
    pub(crate) mapped: JSValue,
    /// docs/spec/runtime/engine.yaml, Encoded
    pub(crate) joined: JSValue,
    /// docs/spec/runtime/engine.yaml, Registered
    #[cfg(feature = "compile")]
    describe: JSValue,
    names: FxHashMap<Box<str>, JSValue>,
    effects: FxHashMap<u64, Awaited>,
    /// docs/spec/runtime/engine.yaml, Settled
    outstanding: FxHashMap<u64, u32>,
    next_effect: u64,
    /// docs/spec/runtime/engine.yaml, Settled
    #[cfg(feature = "counters")]
    visits: u64,
    /// docs/spec/runtime/engine.yaml, Settled
    #[cfg(feature = "counters")]
    examined: u64,
    pending: BTreeMap<u64, Held>,
    /// docs/spec/runtime/engine.yaml, Settled
    ready: BTreeSet<u64>,
    /// docs/spec/runtime/engine.yaml, Batched
    deferred: Vec<Deferred>,
    /// docs/spec/runtime/engine.yaml, Unhandled
    rejected: Vec<Unhandled>,
    /// docs/spec/errors/codes.yaml, Forged
    coded: Vec<Coded>,
    /// docs/spec/runtime/shim.yaml, Timed
    timers: FxHashMap<RunId, FxHashMap<u64, JSValue>>,
    pub(crate) natives: Natives,
    /// docs/spec/runtime/engine.yaml, Memory
    heap: NonNull<region::Heap>,
}

/// docs/spec/errors/codes.yaml, Forged
struct Coded {
    run: RunId,
    error: JSValue,
    /// docs/spec/errors/codes.yaml, Rethrown
    message: Option<JSValue>,
    name: Box<str>,
    code: Box<str>,
    refusal: Option<Box<str>>,
}

impl Coded {
    /// docs/spec/runtime/engine.yaml, Freed
    unsafe fn free(&self, ctx: *mut JSContext) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_FreeValue(ctx, self.error);
            if let Some(message) = self.message {
                sys::JS_FreeValue(ctx, message);
            }
        }
    }

    /// docs/spec/errors/codes.yaml, Rethrown
    fn carried_by(&self, message: JSValue) -> bool {
        self.message.is_some_and(|own| {
            own.tag() == sys::JS_TAG_STRING
                && message.tag() == sys::JS_TAG_STRING
                && own.ptr() == message.ptr()
        })
    }
}

/// docs/spec/runtime/engine.yaml, Unhandled
struct Unhandled {
    run: RunId,
    importing: bool,
    promise: JSValue,
    reason: JSValue,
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
    Rejected(JSValue),
}

/// docs/spec/runtime/modules.yaml, Import
pub(crate) struct Caller {
    segment: Segment,
    now: Now,
    random: Random,
    /// docs/spec/runtime/engine.yaml, Polled
    unseen: u64,
}

/// docs/spec/runtime/engine.yaml, Port
struct Awaited {
    run: RunId,
    settle: [JSValue; 2],
}

/// docs/spec/runtime/engine.yaml, Settled
struct Held {
    kind: Kind,
    promise: JSValue,
    spent: u64,
    budget: Option<u64>,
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
    start: c_int,
    /// docs/spec/mutations/nested.yaml, Serial
    ended: Option<Failed>,
    /// docs/spec/runtime/modules.yaml, Kind
    pub(crate) importing: bool,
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
    fn unseen(&self, ctx: *mut JSContext) -> u64 {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let counter = unsafe { sys::JS_GetInterruptCounter(ctx) };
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

pub(crate) fn state<'a>(ctx: *mut JSContext) -> &'a mut State {
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    unsafe { &mut *sys::JS_GetContextOpaque(ctx).cast::<State>() }
}

impl State {
    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn hold(&mut self, ctx: *mut JSContext, id: f64, task: JSValue) {
        let run = self.segment.run;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let task = unsafe { sys::JS_DupValue(ctx, task) };
        if let Some(previous) = self
            .timers
            .entry(run)
            .or_default()
            .insert(id.to_bits(), task)
        {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, previous) };
        }
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn held(&self, ctx: *mut JSContext, id: f64) -> JSValue {
        self.timers
            .get(&self.segment.run)
            .and_then(|timers| timers.get(&id.to_bits()))
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            .map_or(JSValue::UNDEFINED, |task| unsafe {
                sys::JS_DupValue(ctx, *task)
            })
    }

    /// docs/spec/runtime/shim.yaml, Timed
    pub(crate) fn release(&mut self, ctx: *mut JSContext, id: f64) {
        let run = self.segment.run;
        let Some(timers) = self.timers.get_mut(&run) else {
            return;
        };
        if let Some(task) = timers.remove(&id.to_bits()) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, task) };
        }
        if timers.is_empty() {
            self.timers.remove(&run);
        }
    }

    /// docs/spec/runtime/engine.yaml, Memory
    fn refusal(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Memory, Freed
        if unsafe { self.heap.as_ref() }.refused() {
            self.segment.end(Failed::Exceeded(region::MESSAGE));
        }
    }

    /// docs/spec/runtime/engine.yaml, Ended, Memory
    pub(crate) fn ended(&mut self) -> bool {
        self.refusal();
        self.segment.ended()
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    pub(crate) fn handled(&mut self, ctx: *mut JSContext, promise: JSValue) {
        if let Some(at) = self
            .rejected
            .iter()
            .position(|held| held.promise.ptr() == promise.ptr())
        {
            let held = self.rejected.remove(at);
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, held.promise);
                sys::JS_FreeValue(ctx, held.reason);
            }
        }
    }

    /// docs/spec/runtime/modules.yaml, Import, Kind
    pub(crate) fn import(&mut self, ctx: *mut JSContext) -> Caller {
        self.refusal();
        let (now, seed) = self.import;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let start = unsafe { sys::JS_GetInterruptCounter(ctx) };
        let segment = Segment {
            run: self.segment.run,
            kind: self.segment.kind,
            base: 0,
            budget: self.segment.budget.map(|_| budget::CALLS),
            calls: 0,
            start,
            ended: None,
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

    /// docs/spec/runtime/modules.yaml, Import, Failed
    pub(crate) fn resume(&mut self, ctx: *mut JSContext, mut caller: Caller) -> Option<Failed> {
        self.refusal();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let counter = unsafe { sys::JS_GetInterruptCounter(ctx) };
        caller.segment.start =
            counter.saturating_add(c_int::try_from(caller.unseen).unwrap_or(c_int::MAX));
        let mut import = std::mem::replace(&mut self.segment, caller.segment);
        self.now = caller.now;
        self.random = caller.random;
        for Unhandled {
            promise, reason, ..
        } in self.rejected.extract_if(.., |held| held.importing)
        {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, promise);
                if import.ended.is_none() {
                    import.ended = Some(Failed::Rejected(reason));
                } else {
                    sys::JS_FreeValue(ctx, reason);
                }
            }
        }
        import.ended
    }

    pub(crate) fn realm(&self, ctx: *mut JSContext) -> Realm {
        Realm {
            ctx,
            placeholder: self.placeholder,
            object_prototype: self.object_prototype,
            array_map: self.array_map,
            array: self.array,
            species: self.species,
            array_species: self.array_species,
            pass: Pass::Handed,
        }
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) fn wall(&self) -> f64 {
        self.now.wall_ms.trunc()
    }

    /// docs/spec/runtime/engine.yaml, Clock
    pub(crate) fn monotonic(&self, ctx: *mut JSContext) -> f64 {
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
}

impl Engine {
    /// docs/spec/runtime/engine.yaml, Warm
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
        let heap = Box::new(region::Heap::new());
        let runtime =
            NonNull::new(runtime(&heap)).ok_or_else(|| ScriptError::engine("no runtime"))?;
        // SAFETY: docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
        let installed = modules::atoms(&mut *pack).filter(|atoms| unsafe {
            sys::JS_InstallPackAtoms(runtime.as_ptr(), atoms.as_ptr(), atoms.len()) == 0
        });
        let Some(atoms) = installed else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            segment: Segment {
                run: RunId(0),
                kind: Kind::Query,
                base: 0,
                budget: Some(budget::CALLS),
                calls: 0,
                start: 0,
                ended: None,
                importing: false,
            },
            builder: Builder::default(),
            disclosure: Disclosure::default(),
            encoder: Encoder::default(),
            placeholder: JSValue::UNDEFINED,
            object_prototype: JSValue::UNDEFINED,
            array_map: JSValue::UNDEFINED,
            array: JSValue::UNDEFINED,
            species: 0,
            array_species: JSValue::UNDEFINED,
            spelling: Speller::default(),
            date: JSValue::UNDEFINED,
            entry: JSValue::UNDEFINED,
            invalid: JSValue::UNDEFINED,
            decoded: JSValue::UNDEFINED,
            refused: JSValue::UNDEFINED,
            mapped: JSValue::UNDEFINED,
            joined: JSValue::UNDEFINED,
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
            coded: Vec::new(),
            timers: FxHashMap::default(),
            natives: Natives::open(entries, chunks),
            heap: NonNull::from(&*heap),
        })));
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let context = unsafe { context(runtime.as_ptr()) };
        let Some(context) = NonNull::new(context) else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            heap,
        };
        engine.install();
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

    fn ctx(&self) -> *mut JSContext {
        self.context.as_ptr()
    }

    fn rt(&self) -> *mut JSRuntime {
        self.runtime.as_ptr()
    }

    /// docs/spec/runtime/engine.yaml, Clock, Natives
    fn install(&mut self) {
        let ctx = self.ctx();
        let opaque: *mut c_void = self.state.as_ptr().cast();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            // docs/spec/runtime/engine.yaml, Clock
            enumerable(ctx, math, c"random", function(ctx, random, c"random", 0));
            sys::JS_FreeValue(ctx, math);

            let object = sys::JS_GetPropertyStr(ctx, global, c"Object".as_ptr());
            let state = state(ctx);
            state.object_prototype = sys::JS_GetPropertyStr(ctx, object, c"prototype".as_ptr());
            sys::JS_FreeValue(ctx, object);
            let array = sys::JS_GetPropertyStr(ctx, global, c"Array".as_ptr());
            let prototype = sys::JS_GetPropertyStr(ctx, array, c"prototype".as_ptr());
            state.array_map = sys::JS_GetPropertyStr(ctx, prototype, c"map".as_ptr());
            sys::JS_FreeValue(ctx, prototype);
            let symbol = sys::JS_GetPropertyStr(ctx, global, c"Symbol".as_ptr());
            let species = sys::JS_GetPropertyStr(ctx, symbol, c"species".as_ptr());
            state.species = sys::JS_ValueToAtom(ctx, species);
            sys::JS_FreeValue(ctx, species);
            sys::JS_FreeValue(ctx, symbol);
            let mut descriptor = std::mem::MaybeUninit::<sys::JSPropertyDescriptor>::uninit();
            state.array_species =
                if sys::JS_GetOwnProperty(ctx, descriptor.as_mut_ptr(), array, state.species) > 0 {
                    let descriptor = descriptor.assume_init();
                    sys::JS_FreeValue(ctx, descriptor.setter);
                    sys::JS_FreeValue(ctx, descriptor.value);
                    descriptor.getter
                } else {
                    JSValue::UNDEFINED
                };
            state.array = array;
            state.spelling = Speller::open(ctx, global);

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

    /// docs/spec/runtime/engine.yaml, Warm; docs/spec/errors/codes.yaml, Forged
    fn load(&mut self, entry: &str) -> Result<(), ScriptError> {
        let loaded = self.warm(entry);
        self.forget_rejections(RunId(0));
        self.forget(RunId(0));
        loaded
    }

    /// docs/spec/runtime/engine.yaml, Warm
    fn warm(&mut self, entry: &str) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        self.begin(RunId(0), Kind::Query, 0, Some(budget::CALLS));
        let code = leased(ctx, entry, |held| {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            modules::module(unsafe { &mut **held.pack.as_ptr() }, entry)
        })
        .ok_or_else(|| ScriptError::pack("a pack without its entry module"))?;
        // SAFETY: docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
        let module = unsafe {
            sys::JS_ReadObject(ctx, code.as_ptr(), code.len(), sys::JS_READ_OBJ_BYTECODE)
        };
        if module.is_exception() {
            return Err(ScriptError::load(self.exception()));
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed, Warm
        unsafe {
            let global = sys::JS_GetGlobalObject(ctx);
            let entry = sys::JS_GetPropertyStr(ctx, global, ENTRY.as_ptr());
            let atom = sys::JS_NewAtom(ctx, ENTRY.as_ptr());
            sys::JS_DeleteProperty(ctx, global, atom, 0);
            sys::JS_FreeAtom(ctx, atom);
            sys::JS_FreeValue(ctx, global);
            let run = sys::JS_GetPropertyStr(ctx, entry, c"run".as_ptr());
            let invalid = sys::JS_GetPropertyStr(ctx, entry, c"invalid".as_ptr());
            let decoded = sys::JS_GetPropertyStr(ctx, entry, c"decoded".as_ptr());
            let refused = sys::JS_GetPropertyStr(ctx, entry, c"refused".as_ptr());
            let mapped = sys::JS_GetPropertyStr(ctx, entry, c"mapped".as_ptr());
            let joined = sys::JS_GetPropertyStr(ctx, entry, c"joined".as_ptr());
            #[cfg(feature = "compile")]
            let describe = sys::JS_GetPropertyStr(ctx, entry, c"describe".as_ptr());
            let placeholder = sys::JS_GetPropertyStr(ctx, entry, c"commitTs".as_ptr());
            sys::JS_FreeValue(ctx, entry);
            let state = state(ctx);
            state.placeholder = placeholder;
            state.entry = run;
            state.invalid = invalid;
            state.decoded = decoded;
            state.refused = refused;
            state.mapped = mapped;
            state.joined = joined;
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

    /// docs/spec/runtime/engine.yaml, Polled
    fn begin(&mut self, run: RunId, kind: Kind, base: u64, budget: Option<u64>) {
        let ctx = self.ctx();
        // SAFETY: docs/spec/runtime/engine.yaml, Memory, Freed
        unsafe { state(ctx).heap.as_ref() }.refused();
        // SAFETY: docs/spec/runtime/engine.yaml, Entered
        unsafe { sys::JS_UpdateStackTop(self.rt()) };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let start = unsafe { sys::JS_GetInterruptCounter(ctx) };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed, Settled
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
                ended: None,
                importing: false,
            },
        );
        if let Some(Failed::Rejected(reason)) = ended.ended {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, reason) };
        }
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub fn run(&mut self, port: &mut dyn Port, run: Run<'_>) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        self.begin(
            run.id,
            run.kind,
            0,
            (run.bounded && run.kind != Kind::Action).then_some(budget::CALLS),
        );
        Disclosure::open(ctx, run.kind);
        let held = state(ctx);
        held.random = Random::seeded(run.seed);
        held.now = run.now;
        let name = self.name(run.function)?;
        let state = state(ctx);
        let Ok(args) = state.builder.build(ctx, run.args, state.placeholder) else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, name) };
            return Err(ScriptError::engine("arguments that are not a value"));
        };
        let _bound = Bound::new(ctx, port);
        let call = [name, args];
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

    /// docs/spec/runtime/engine.yaml, Port, Settled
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
        let Some(Awaited {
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let result = sys::JS_Call(ctx, settle, JSValue::UNDEFINED, 1, &raw const value);
            sys::JS_FreeValue(ctx, result);
            sys::JS_FreeValue(ctx, value);
            sys::JS_FreeValue(ctx, resolve);
            sys::JS_FreeValue(ctx, reject);
        }
        let drained = self.drain();
        let ended = self::state(ctx).ended();
        let spent = self::state(ctx).segment.spent();
        if ended {
            if let Some(held) = self::state(ctx).pending.remove(&run.0) {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, held.promise) };
            }
            self.exceeded(run);
        } else if let Some(held) = self::state(ctx).pending.get_mut(&run.0) {
            held.spent = spent;
        }
        self.settle_pending(run.0);
        drained
    }

    /// docs/spec/storage/arenas.md, Regions
    pub fn release(&self) {
        self.heap.region.release();
    }

    /// docs/spec/storage/arenas.md, Regions
    #[must_use]
    pub fn held(&self) -> value::region::Held {
        self.heap.region.held()
    }

    /// docs/spec/runtime/engine.yaml, Memory
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn allocated(&self) -> u64 {
        self.heap
            .allocated
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// docs/spec/runtime/engine.yaml, Declared
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn memory(&self) -> crate::sys::Memory {
        let mut memory = crate::sys::Memory::default();
        // SAFETY: docs/spec/runtime/engine.yaml, Declared, Freed
        unsafe { crate::sys::JS_ComputeMemoryUsage(self.rt(), &raw mut memory) };
        memory
    }

    /// docs/spec/runtime/engine.yaml, Settled
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn visits(&self) -> u64 {
        state(self.ctx()).visits
    }

    /// docs/spec/runtime/engine.yaml, Settled
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn examined(&self) -> u64 {
        state(self.ctx()).examined
    }

    /// docs/spec/runtime/engine.yaml, Registered
    #[cfg(feature = "compile")]
    pub(crate) fn functions(&mut self) -> Result<Vec<u8>, ScriptError> {
        let ctx = self.ctx();
        self.begin(RunId(0), Kind::Query, 0, Some(budget::CALLS));
        let describe = state(ctx).describe;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let answer = unsafe { sys::JS_Call(ctx, describe, JSValue::UNDEFINED, 0, ptr::null()) };
        if answer.is_exception() {
            return Err(ScriptError::load(self.exception()));
        }
        let (encoder, written) = encode(ctx, answer, Pass::Handed);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, answer) };
        let bytes = written
            .map(|()| encoder.out.clone())
            .map_err(|unencodable| ScriptError::engine(unencodable.message()));
        state(ctx).encoder = encoder;
        bytes
    }

    /// docs/spec/runtime/engine.yaml, Warm
    fn name(&mut self, function: &str) -> Result<JSValue, ScriptError> {
        let ctx = self.ctx();
        let state = state(ctx);
        let name = if let Some(name) = state.names.get(function) {
            *name
        } else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let name =
                unsafe { sys::JS_NewStringLen(ctx, function.as_ptr().cast(), function.len()) };
            if name.is_exception() {
                return Err(ScriptError::engine("no memory for a function's name"));
            }
            state.names.insert(function.into(), name);
            name
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        Ok(unsafe { sys::JS_DupValue(ctx, name) })
    }

    /// docs/spec/runtime/engine.yaml, Polled, Settled
    fn drain(&mut self) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        let mut job = ptr::null_mut();
        loop {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            match unsafe { sys::JS_ExecutePendingJob(self.rt(), &raw mut job) } {
                0 => {
                    self.checkpoint();
                    if state(ctx).deferred.is_empty() {
                        return Ok(());
                    }
                    self.settle_deferred();
                }
                1 => {}
                _ if state(ctx).ended() => {
                    // SAFETY: docs/spec/runtime/engine.yaml, Freed
                    unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
                }
                _ => return Err(ScriptError::engine(&self.exception())),
            }
        }
    }

    /// docs/spec/runtime/engine.yaml, Batched
    fn settle_deferred(&mut self) {
        let ctx = self.ctx();
        let mut batch = std::mem::take(&mut state(ctx).deferred);
        for &Deferred {
            settle,
            other,
            value,
        } in &batch
        {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

    /// docs/spec/runtime/engine.yaml, Settled
    fn conclude(&mut self, run: RunId, kind: Kind, result: JSValue) {
        let ctx = self.ctx();
        if state(ctx).ended() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let thrown = unsafe { sys::JS_GetException(ctx) };
            self.forget_rejections(run);
            self.threw(run, thrown);
            return;
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { report(ctx, run.0, result) };
            return;
        }
        self.settle(run, result);
    }

    /// docs/spec/runtime/engine.yaml, Settled
    fn settle(&mut self, run: RunId, result: JSValue) {
        let ctx = self.ctx();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

    /// docs/spec/runtime/engine.yaml, Settled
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
                    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let pending = unsafe { sys::JS_PromiseState(ctx, promise) } == sys::JS_PROMISE_PENDING;
            if pending {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            // SAFETY: docs/spec/runtime/engine.yaml, Entered
            unsafe { &mut *port.as_ptr() }
        })
    }

    /// docs/spec/runtime/engine.yaml, Ended
    fn exceeded(&mut self, run: RunId) {
        let segment = &mut state(self.ctx()).segment;
        let ended = match segment.ended {
            Some(Failed::Exceeded(message)) => Some(Failed::Exceeded(message)),
            None => None,
            Some(Failed::Ended(_) | Failed::Rejected(_)) => segment.ended.take(),
        };
        self.forget_rejections(run);
        match ended {
            Some(Failed::Rejected(reason)) => self.threw(run, reason),
            Some(Failed::Ended(Abort { code, message })) => {
                self.forget(run);
                if let Some(port) = self.port() {
                    port.finish(
                        run,
                        Outcome::Threw(Thrown {
                            code,
                            refusal: None,
                            name: if code.is_some() {
                                "ConvexEmbeddedError"
                            } else {
                                ""
                            },
                            message: &message,
                            stack: "",
                            data: None,
                        }),
                    );
                }
            }
            Some(Failed::Exceeded(message)) => {
                self.forget(run);
                if let Some(port) = self.port() {
                    port.finish(run, Outcome::Exceeded(message));
                }
            }
            None => {
                self.forget(run);
                if let Some(port) = self.port() {
                    port.finish(run, Outcome::Exceeded(budget::MESSAGE));
                }
            }
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Memory
        unsafe { sys::JS_RunGC(self.rt()) };
    }

    fn failed(&mut self, run: RunId, message: &str) {
        self.forget(run);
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

    /// docs/spec/runtime/engine.yaml, Returned
    fn returned(&mut self, run: RunId, value: JSValue) {
        let ctx = self.ctx();
        let (encoder, written) = encode(ctx, value, Pass::Handed);
        if written == Err(Unencodable::Thrown) {
            state(ctx).encoder = encoder;
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let thrown = unsafe {
                sys::JS_FreeValue(ctx, value);
                sys::JS_GetException(ctx)
            };
            if state(ctx).ended() {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
        self.forget(run);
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

    /// docs/spec/runtime/engine.yaml, Returned
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn invalid(&mut self, value: JSValue, unencodable: Unencodable) -> String {
        let ctx = self.ctx();
        let invalid = state(ctx).invalid;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // docs/spec/errors/codes.yaml, Forged
        let built = state(ctx).coded.iter().any(|coded| {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            coded.run == run && unsafe { sys::JS_IsStrictEqual(ctx, coded.error, thrown) }
        });
        let extracted = {
            let state = state(ctx);
            state.spelling.extracted(ctx, thrown, state.decoded, built)
        };
        let described = extracted
            .is_none()
            .then(|| state(ctx).spelling.described(ctx, thrown));
        let held = match &extracted {
            Some(read) if !read.data.is_undefined() => {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_DupValue(ctx, read.data) }
            }
            _ => JSValue::UNDEFINED,
        };
        // docs/spec/errors/codes.yaml, Typed
        let code = property(ctx, held, c"code");
        let current = code.is_string().then(|| Text::of(ctx, code));
        // docs/spec/errors/codes.yaml, Rethrown
        let carrier = extracted
            .as_ref()
            .map_or(JSValue::UNDEFINED, |read| read.message);
        // docs/spec/errors/codes.yaml, Forged
        let coded = state(ctx)
            .coded
            .iter()
            .position(|coded| {
                let same = |current: &Text| current.str() == &*coded.code;
                coded.run == run
                    && (coded.carried_by(carrier) && current.as_ref().is_none_or(same)
                        || current.as_ref().is_some_and(same)
                            // SAFETY: docs/spec/runtime/engine.yaml, Freed
                            && unsafe { sys::JS_IsStrictEqual(ctx, coded.error, thrown) })
            })
            .map(|at| state(ctx).coded.swap_remove(at));
        let forged = coded.is_none()
            && current
                .as_ref()
                .is_some_and(|current| current.str().starts_with("EMBEDDED_"));
        let kept = if coded.is_some() {
            property(ctx, held, c"data")
        } else if forged {
            JSValue::UNDEFINED
        } else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_DupValue(ctx, held) }
        };
        let data = (!kept.is_undefined()).then(|| encode(ctx, kept, Pass::Handed));
        self.forget(run);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_FreeValue(ctx, kept);
            sys::JS_FreeValue(ctx, code);
            sys::JS_FreeValue(ctx, held);
            sys::JS_FreeValue(ctx, thrown);
            if let Some(read) = &extracted {
                read.free(ctx);
            }
            if let Some(coded) = &coded {
                coded.free(ctx);
            }
        }
        let data = data.and_then(|(encoder, written)| written.is_ok().then_some(encoder));
        if let Some(port) = self.port() {
            port.finish(
                run,
                Outcome::Threw(Thrown {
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
                    data: data.as_ref().map(|encoder| encoder.out.as_slice()),
                }),
            );
        }
        if let Some(encoder) = data {
            state(ctx).encoder = encoder;
        }
    }

    /// docs/spec/mutations/nested.yaml, Serial
    fn checkpoint(&mut self) {
        let ctx = self.ctx();
        let held = state(ctx);
        let run = held.segment.run;
        // docs/spec/runtime/engine.yaml, Memory
        if run == RunId(0) || held.segment.importing || held.ended() {
            return;
        }
        if !held
            .rejected
            .iter()
            .any(|held| held.run == run && !held.importing)
        {
            return;
        }
        if let Some(reason) = self.take_rejection(run) {
            state(ctx).segment.end(Failed::Rejected(reason));
        }
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    fn handled(&mut self, promise: JSValue) {
        let ctx = self.ctx();
        state(ctx).handled(ctx, promise);
    }

    /// docs/spec/errors/codes.yaml, Forged; docs/spec/runtime/shim.yaml, Timed
    fn forget(&mut self, run: RunId) {
        let ctx = self.ctx();
        for coded in state(ctx).coded.extract_if(.., |coded| coded.run == run) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { coded.free(ctx) };
        }
        for (_, task) in state(ctx).timers.remove(&run).into_iter().flatten() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, task) };
        }
    }

    /// docs/spec/runtime/engine.yaml, Unhandled
    fn take_rejection(&mut self, run: RunId) -> Option<JSValue> {
        let ctx = self.ctx();
        let mut first = None;
        for Unhandled {
            promise, reason, ..
        } in state(ctx).rejected.extract_if(.., |held| held.run == run)
        {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(self.ctx(), reason) };
        }
    }

    /// docs/spec/runtime/engine.yaml, Failures
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn exception(&self) -> String {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let thrown = unsafe { sys::JS_GetException(self.ctx()) };
        self.describe(thrown)
    }

    /// docs/spec/runtime/engine.yaml, Failures
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn describe(&self, thrown: JSValue) -> String {
        let ctx = self.ctx();
        let message = Text::of(ctx, thrown);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let state = state(ctx);
            for value in [
                state.placeholder,
                state.object_prototype,
                state.array_map,
                state.array,
                state.array_species,
                state.date,
                state.entry,
                state.invalid,
                state.decoded,
                state.refused,
                state.mapped,
                state.joined,
            ] {
                sys::JS_FreeValue(ctx, value);
            }
            sys::JS_FreeAtom(ctx, state.species);
            state.spelling.free(ctx);
            #[cfg(feature = "compile")]
            sys::JS_FreeValue(ctx, state.describe);
            for (_, name) in state.names.drain() {
                sys::JS_FreeValue(ctx, name);
            }
            for (
                _,
                Awaited {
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
            for coded in state.coded.drain(..) {
                coded.free(ctx);
            }
            for (_, task) in state.timers.drain().flat_map(|(_, timers)| timers) {
                sys::JS_FreeValue(ctx, task);
            }
            for (_, failed) in state.failed.drain() {
                if let Failed::Rejected(reason) = failed {
                    sys::JS_FreeValue(ctx, reason);
                }
            }
            Disclosure::close(ctx);
            state.natives.shim.close(ctx);
            sys::JS_FreeContext(ctx);
            sys::JS_FreeRuntime(self.rt());
            drop(Box::from_raw(self.state.as_ptr()));
            drop(Box::from_raw(self.pack.as_ptr()));
        }
    }
}

/// docs/spec/runtime/engine.yaml, Entered
struct Bound {
    ctx: *mut JSContext,
}

impl Bound {
    fn new(ctx: *mut JSContext, port: &mut dyn Port) -> Self {
        let port = NonNull::from(port);
        // SAFETY: docs/spec/runtime/engine.yaml, Entered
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

/// docs/spec/storage/arenas.md, Regions
fn runtime(heap: &region::Heap) -> *mut JSRuntime {
    // SAFETY: docs/spec/storage/arenas.md, Regions
    unsafe { sys::JS_NewRuntime2(&raw const HOOKS, ptr::from_ref(heap).cast_mut().cast()) }
}

/// docs/spec/runtime/engine.yaml, Intrinsics
unsafe fn context(rt: *mut JSRuntime) -> *mut JSContext {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) fn copied(ctx: *mut JSContext, realm: Option<Realm>, value: JSValue) -> Box<[u8]> {
    let Some(realm) = realm else {
        return Box::default();
    };
    let mut encoder = Encoder::default();
    match encoder.encode(realm, value) {
        Ok(()) => encoder.out.into_boxed_slice(),
        Err(unencodable) => {
            if unencodable == Unencodable::Thrown {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
            }
            Box::default()
        }
    }
}

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) fn rebuilt(ctx: *mut JSContext, bytes: &[u8]) -> JSValue {
    let state = state(ctx);
    state
        .builder
        .build(ctx, bytes, state.placeholder)
        .unwrap_or(JSValue::UNDEFINED)
}

/// docs/spec/runtime/engine.yaml, Encoded
fn encode(ctx: *mut JSContext, value: JSValue, pass: Pass) -> (Encoder, Result<(), Unencodable>) {
    let state = state(ctx);
    let realm = Realm {
        pass,
        ..state.realm(ctx)
    };
    let mut encoder = std::mem::take(&mut state.encoder);
    let written = encoder.encode(realm, value);
    (encoder, written)
}

/// docs/spec/runtime/engine.yaml, Returned
fn property(ctx: *mut JSContext, object: JSValue, name: &CStr) -> JSValue {
    if !object.is_object() {
        return JSValue::UNDEFINED;
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let value = sys::JS_GetPropertyStr(ctx, object, name.as_ptr());
        if value.is_exception() {
            sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
            JSValue::UNDEFINED
        } else {
            value
        }
    }
}

/// docs/spec/runtime/engine.yaml, Port
fn error(ctx: *mut JSContext, message: &str) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let error = sys::JS_NewError(ctx);
        let text = sys::JS_NewStringLen(ctx, message.as_ptr().cast(), message.len());
        define(ctx, error, c"message", text);
        error
    }
}

/// docs/spec/runtime/engine.yaml, Port
pub(crate) fn refused(ctx: *mut JSContext, rejected: &Rejected<'_>) -> JSValue {
    let string = |text: &str| {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_NewStringLen(ctx, text.as_ptr().cast(), text.len()) }
    };
    let kept = rejected.data.and_then(|data| {
        let state = state(ctx);
        state.builder.build(ctx, data, state.placeholder).ok()
    });
    let name = rejected.name.unwrap_or("Error");
    // docs/spec/errors/names.yaml, Embedded, Convex
    let value = if let Some(code) = rejected.code.filter(|_| name != "Error") {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let data = sys::JS_NewObject(ctx);
            enumerable(ctx, data, c"code", string(code));
            if let Some(refusal) = rejected.refusal {
                enumerable(ctx, data, c"refusal", string(refusal));
            }
            if let Some(kept) = kept {
                enumerable(ctx, data, c"data", kept);
            }
            let mut given = [string(rejected.message), data];
            let built = sys::JS_Call(
                ctx,
                state(ctx).refused,
                JSValue::UNDEFINED,
                2,
                given.as_mut_ptr(),
            );
            for value in given {
                sys::JS_FreeValue(ctx, value);
            }
            if built.is_exception() {
                return sys::JS_GetException(ctx);
            }
            built
        }
    } else {
        let value = error(ctx, rejected.message);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            define(ctx, value, c"name", string(name));
            if let Some(kept) = kept {
                define(ctx, value, c"data", kept);
            }
        }
        value
    };
    if let Some(code) = rejected.code {
        // docs/spec/errors/codes.yaml, Rethrown
        let message = (!rejected.message.is_empty()).then(|| {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_GetPropertyStr(ctx, value, c"message".as_ptr()) }
        });
        let state = state(ctx);
        state.coded.push(Coded {
            run: state.segment.run,
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            error: unsafe { sys::JS_DupValue(ctx, value) },
            message,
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

fn throw(ctx: *mut JSContext, message: &str) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_Throw(ctx, error(ctx, message)) }
}

fn argument(values: *mut JSValue, count: c_int, at: usize) -> JSValue {
    if usize::try_from(count).is_ok_and(|count| at < count) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { *values.add(at) }
    } else {
        JSValue::UNDEFINED
    }
}

/// docs/spec/runtime/engine.yaml, Polled, Memory
unsafe extern "C" fn interrupt(_rt: *mut JSRuntime, opaque: *mut c_void) -> c_int {
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let state = unsafe { &mut *opaque.cast::<State>() };
    state.segment.calls += 1;
    if state.ended() {
        return 1;
    }
    let segment = &mut state.segment;
    if segment
        .budget
        .is_some_and(|budget| segment.spent() > budget)
    {
        segment.end(Failed::Exceeded(budget::MESSAGE));
        return 1;
    }
    0
}

/// docs/spec/runtime/modules.yaml, Bodies
unsafe extern "C" fn unreadable(ctx: *mut JSContext, reason: *const c_char) {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let reason = unsafe { CStr::from_ptr(reason) }.to_string_lossy();
    let message = format!("a function body the engine cannot read: {reason}");
    let code = ScriptError::pack(&message).code();
    state(ctx).segment.end(Failed::Ended(Abort {
        code: Some(code),
        message,
    }));
}

/// docs/spec/runtime/engine.yaml, Unhandled
unsafe extern "C" fn track(
    ctx: *mut JSContext,
    promise: JSValue,
    reason: JSValue,
    handled: bool,
    opaque: *mut c_void,
) {
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let state = unsafe { &mut *opaque.cast::<State>() };
    let rejected = &mut state.rejected;
    if handled {
        if let Some(at) = rejected
            .iter()
            .position(|held| held.promise.ptr() == promise.ptr())
        {
            let held = rejected.remove(at);
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, held.promise);
                sys::JS_FreeValue(ctx, held.reason);
            }
        }
        return;
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        rejected.push(Unhandled {
            run: state.segment.run,
            importing: state.segment.importing,
            promise: sys::JS_DupValue(ctx, promise),
            reason: sys::JS_DupValue(ctx, reason),
        });
    }
}

/// # Safety
/// docs/spec/runtime/engine.yaml, Settled, Freed
unsafe fn report(ctx: *mut JSContext, run: u64, promise: JSValue) {
    let mut data = [
        JSValue::number(f64::from(
            u32::try_from(run & 0xffff_ffff).unwrap_or(0).cast_signed(),
        )),
        JSValue::number(f64::from(
            u32::try_from(run >> 32).unwrap_or(0).cast_signed(),
        )),
    ];
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let ready = sys::JS_NewCFunctionData(ctx, settled, 1, 0, 2, data.as_mut_ptr());
        let derived = sys::JS_PromiseThen(ctx, promise, ready, ready);
        sys::JS_FreeValue(ctx, derived);
        sys::JS_FreeValue(ctx, ready);
    }
}

/// docs/spec/runtime/engine.yaml, Settled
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ToInt32(ctx, part, *data.add(at)) };
    }
    let run = u64::from(parts[1].cast_unsigned()) << 32 | u64::from(parts[0].cast_unsigned());
    state(ctx).ready.insert(run);
    JSValue::UNDEFINED
}

/// docs/spec/runtime/engine.yaml, Port, Ended
fn live(ctx: *mut JSContext) -> Option<NonNull<dyn Port>> {
    let state = state(ctx);
    state.port.filter(|_| !state.ended())
}

/// docs/spec/runtime/engine.yaml, Batched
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

/// docs/spec/runtime/engine.yaml, Port
fn ported(
    ctx: *mut JSContext,
    count: c_int,
    values: *mut JSValue,
) -> Result<(u32, NonNull<dyn Port>, Encoder), JSValue> {
    let mut op = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    if unsafe { sys::JS_ToInt32(ctx, &raw mut op, argument(values, count, 0)) } < 0 {
        return Err(JSValue::EXCEPTION);
    }
    let Some(port) = live(ctx) else {
        return Err(throw(ctx, "the port is called outside a run"));
    };
    let (encoder, written) = encode(ctx, argument(values, count, 1), Pass::Captured);
    if let Err(unencodable) = written {
        state(ctx).encoder = encoder;
        return Err(throw(ctx, unencodable.message()));
    }
    Ok((op.cast_unsigned(), port, encoder))
}

/// docs/spec/runtime/engine.yaml, Port, Batched
fn call(ctx: *mut JSContext, count: c_int, values: *mut JSValue, verb: Verb) -> JSValue {
    let (op, port, encoder) = match ported(ctx, count, values) {
        Ok(ported) => ported,
        Err(thrown) => return thrown,
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let port = unsafe { &mut *port.as_ptr() };
    let answer = match verb {
        Verb::Read | Verb::Sync => port.read(op, &encoder.out),
        Verb::Write => port.write(op, &encoder.out),
    };
    let state = state(ctx);
    let (reject, value) = match answer {
        Ok(answered) => match built(ctx, state, &answered) {
            Ok(value) => (false, value),
            Err(()) => (
                true,
                error(ctx, "the port answered bytes that are not a value"),
            ),
        },
        Err(rejected) => (true, refused(ctx, &rejected)),
    };
    state.encoder = encoder;
    if verb == Verb::Sync {
        if reject {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            return unsafe { sys::JS_Throw(ctx, value) };
        }
        return value;
    }
    let mut funcs = [JSValue::UNDEFINED; 2];
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let promise = unsafe { sys::JS_NewPromiseCapability(ctx, funcs.as_mut_ptr()) };
    if promise.is_exception() {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

/// docs/spec/runtime/engine.yaml, Port, Built; docs/spec/fields/disclosure.yaml, Accessors
fn built(ctx: *mut JSContext, state: &mut State, answered: &Answered<'_>) -> Result<JSValue, ()> {
    let value = state
        .builder
        .build(ctx, answered.value, state.placeholder)
        .map_err(drop)?;
    if let Some(row) = answered.row {
        let Ok(row) = state.builder.build(ctx, row, state.placeholder) else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, value) };
            return Err(());
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_DefinePropertyValueStr(
                ctx,
                value,
                c"row".as_ptr(),
                row,
                sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
            );
        }
    }
    if let Some((handed, under)) = answered.handed
        && Disclosure::hand(ctx, value, handed, under).is_err()
    {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
        return Err(());
    }
    Ok(value)
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
pub(crate) fn asked(ctx: *mut JSContext, op: u32, args: &[u8]) -> Result<JSValue, ()> {
    let Some(port) = live(ctx) else {
        throw(ctx, "the port is called outside a run");
        return Err(());
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let port = unsafe { &mut *port.as_ptr() };
    match port.read(op, args) {
        Ok(answered) => {
            let state = state(ctx);
            state
                .builder
                .build(ctx, answered.value, state.placeholder)
                .map_err(|_| {
                    throw(ctx, "the port answered bytes that are not a value");
                })
        }
        Err(rejected) => {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_Throw(ctx, refused(ctx, &rejected)) };
            Err(())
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

/// docs/spec/runtime/engine.yaml, Port
unsafe extern "C" fn effect(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    let (op, port, encoder) = match ported(ctx, count, values) {
        Ok(ported) => ported,
        Err(thrown) => return thrown,
    };
    let state = state(ctx);
    state.encoder = encoder;
    let mut funcs = [JSValue::UNDEFINED; 2];
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let promise = unsafe { sys::JS_NewPromiseCapability(ctx, funcs.as_mut_ptr()) };
    if promise.is_exception() {
        return promise;
    }
    let id = Effect(state.next_effect);
    state.next_effect += 1;
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let port = unsafe { &mut *port.as_ptr() };
    match port.effect(op, &state.encoder.out, id) {
        Ok(()) => {
            let run = state.segment.run;
            state.effects.insert(id.0, Awaited { run, settle: funcs });
            *state.outstanding.entry(run.0).or_default() += 1;
            promise
        }
        Err(rejected) => {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, promise);
                sys::JS_FreeValue(ctx, funcs[0]);
                sys::JS_FreeValue(ctx, funcs[1]);
                sys::JS_Throw(ctx, refused(ctx, &rejected))
            }
        }
    }
}

/// docs/spec/runtime/globals.yaml, Drawn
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
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

/// docs/spec/runtime/engine.yaml, Clock
unsafe extern "C" fn wall(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
) -> JSValue {
    JSValue::number(state(ctx).wall())
}

/// docs/spec/runtime/engine.yaml, Clock; docs/spec/runtime/globals.yaml, Drawn
unsafe extern "C" fn date(
    ctx: *mut JSContext,
    new_target: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    let state = state(ctx);
    let now = JSValue::number(state.wall());
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
            return sys::JS_CallConstructor2(ctx, state.date, new_target, 1, &raw const now);
        }
        sys::JS_CallConstructor2(ctx, state.date, new_target, count, values)
    }
}

/// docs/spec/runtime/engine.yaml, Warm; docs/spec/runtime/modules.yaml, Lazy
unsafe extern "C" fn load(
    ctx: *mut JSContext,
    name: *const c_char,
    _opaque: *mut c_void,
) -> *mut JSModuleDef {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let name = unsafe { CStr::from_ptr(name) };
    let Ok(name) = name.to_str() else {
        throw(ctx, "an import names a module the pack does not hold");
        return ptr::null_mut();
    };
    module(ctx, name).map_or(ptr::null_mut(), NonNull::as_ptr)
}

/// docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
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
    // SAFETY: docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
    Some(unsafe { std::slice::from_raw_parts(code.as_ptr(), code.len()) })
}

/// docs/spec/runtime/engine.yaml, Warm
pub(crate) fn module(ctx: *mut JSContext, name: &str) -> Option<NonNull<JSModuleDef>> {
    let held = state(ctx);
    if let Some(definition) = held.read.get(name) {
        return Some(*definition);
    }
    let Some(code) = leased(ctx, name, |held| {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        modules::module(unsafe { &mut **held.pack.as_ptr() }, name)
    }) else {
        throw(ctx, "an import names a module the pack does not hold");
        return None;
    };
    // SAFETY: docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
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
    // docs/spec/runtime/engine.yaml, Entered
    state(ctx).read.insert(name.into(), definition);
    Some(definition)
}
