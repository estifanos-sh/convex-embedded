use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{self, NonNull};

use rustc_hash::FxHashMap;

use crate::pack::Pack;
use crate::port::{Effect, Now, Outcome, Port, Run, RunId, Thrown};
use crate::sys::{self, JSContext, JSModuleDef, JSRuntime, JSValue};
use crate::walk::{Builder, Encoder, Realm, Unencodable};
use crate::ScriptError;

/// The global object an application's pack defines for the engine to enter it through: its `run`
/// is called with a function's name and its arguments and answers the handler's result or its
/// promise, and its `commitTs`, when defined, is the object a pending commit timestamp is built
/// as.
const ENTRY: &CStr = c"__script";
/// The global object the engine defines for the pack's shim: the port's `read`, `write` and
/// `effect`, each taking an operation's number and its argument.
const PORT: &CStr = c"__port";

/// QuickJS-ng with one application's pack loaded, the engine half of the handler port: the core
/// starts a run with [`Engine::run`], answers its reads and writes through [`Port`] while it runs,
/// completes what it awaits with [`Engine::complete`], and takes its outcome in
/// [`Port::finish`].
///
/// One runtime and one context, warm for the engine's life. A run reads only the clock and the
/// seed the core hands it: `Date`, `Math.random` and `performance.now` are the engine's own.
pub struct Engine {
    runtime: NonNull<JSRuntime>,
    context: NonNull<JSContext>,
    state: NonNull<State>,
    pack: NonNull<Pack>,
}

// SAFETY: QuickJS keeps no thread-local state; the runtime records the stack it runs on, which
// every entry refreshes (`JS_UpdateStackTop`), and the engine is reached through `&mut` alone.
unsafe impl Send for Engine {}

/// What the context holds for the engine's host functions, reached through its opaque pointer.
struct State {
    port: Option<NonNull<dyn Port>>,
    random: [u64; 2],
    now: Now,
    builder: Builder,
    encoder: Encoder,
    placeholder: JSValue,
    object_prototype: JSValue,
    date: JSValue,
    entry: JSValue,
    names: FxHashMap<Box<str>, JSValue>,
    effects: Vec<(Effect, [JSValue; 2])>,
    next_effect: u64,
    pending: Vec<(RunId, JSValue)>,
}

/// The engine's heap as QuickJS counts it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub bytes: u64,
    pub blocks: u64,
}

fn state<'a>(ctx: *mut JSContext) -> &'a mut State {
    // SAFETY: every context the engine makes holds its `State` as its opaque pointer from before
    // any JavaScript runs until the engine drops, and a host function is called only while the
    // engine's own call is on the stack, which reaches the state through this pointer alone.
    unsafe { &mut *sys::JS_GetContextOpaque(ctx).cast::<State>() }
}

impl State {
    fn realm(&self, ctx: *mut JSContext) -> Realm {
        Realm {
            ctx,
            placeholder: self.placeholder,
            object_prototype: self.object_prototype,
        }
    }
}

impl Engine {
    /// Creates the runtime and its context and loads `pack`'s entry module, which defines
    /// `__script`.
    pub fn open(pack: Pack) -> Result<Self, ScriptError> {
        let runtime = NonNull::new(runtime()).ok_or_else(|| ScriptError::engine("no runtime"))?;
        let pack = NonNull::from(Box::leak(Box::new(pack)));
        let state = NonNull::from(Box::leak(Box::new(State {
            port: None,
            random: [1, 2],
            now: Now::default(),
            builder: Builder::default(),
            encoder: Encoder::default(),
            placeholder: JSValue::UNDEFINED,
            object_prototype: JSValue::UNDEFINED,
            date: JSValue::UNDEFINED,
            entry: JSValue::UNDEFINED,
            names: FxHashMap::default(),
            effects: Vec::new(),
            next_effect: 0,
            pending: Vec::new(),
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
        };
        engine.install();
        engine.load()?;
        Ok(engine)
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
        // SAFETY: the context is live and its opaque is the engine's state; every value made here
        // is either handed to a define (which takes it) or freed.
        unsafe {
            sys::JS_SetContextOpaque(ctx, self.state.as_ptr().cast());
            sys::JS_SetModuleLoaderFunc(self.rt(), None, Some(load), self.pack.as_ptr().cast());
            let global = sys::JS_GetGlobalObject(ctx);
            let port = sys::JS_NewObject(ctx);
            define(ctx, port, c"read", function(ctx, read, c"read", 2));
            define(ctx, port, c"write", function(ctx, write, c"write", 2));
            define(ctx, port, c"effect", function(ctx, effect, c"effect", 2));
            define(ctx, global, PORT, port);

            let math = sys::JS_GetPropertyStr(ctx, global, c"Math".as_ptr());
            define(ctx, math, c"random", function(ctx, random, c"random", 0));
            sys::JS_FreeValue(ctx, math);
            // QuickJS's own `performance` reads the system clock and its `now` cannot be
            // redefined, so the global is replaced whole; its origin is fixed, as Convex fixes it.
            let performance = sys::JS_NewObject(ctx);
            define(
                ctx,
                performance,
                c"now",
                function(ctx, monotonic, c"now", 0),
            );
            define(ctx, performance, c"timeOrigin", JSValue::number(0.0));
            define(ctx, global, c"performance", performance);

            let object = sys::JS_GetPropertyStr(ctx, global, c"Object".as_ptr());
            let state = state(ctx);
            state.object_prototype = sys::JS_GetPropertyStr(ctx, object, c"prototype".as_ptr());
            sys::JS_FreeValue(ctx, object);

            let original = sys::JS_GetPropertyStr(ctx, global, c"Date".as_ptr());
            let frozen = sys::JS_NewCFunction2(
                ctx,
                date,
                c"Date".as_ptr(),
                7,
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
            define(ctx, global, c"Date", frozen);
            state.date = original;
            sys::JS_FreeValue(ctx, global);
        }
    }

    /// Evaluates the pack's entry module and takes `__script` from what it defined.
    fn load(&mut self) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        // SAFETY: the pack lives as long as the engine; `JS_ReadObject` copies what it reads.
        let module = unsafe {
            let (_, code) = self.pack.as_ref().entry();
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
        // `run` and `commitTs` are kept, owned by the state.
        unsafe {
            let global = sys::JS_GetGlobalObject(ctx);
            let entry = sys::JS_GetPropertyStr(ctx, global, ENTRY.as_ptr());
            sys::JS_FreeValue(ctx, global);
            let run = sys::JS_GetPropertyStr(ctx, entry, c"run".as_ptr());
            let placeholder = sys::JS_GetPropertyStr(ctx, entry, c"commitTs".as_ptr());
            sys::JS_FreeValue(ctx, entry);
            let state = state(ctx);
            state.placeholder = placeholder;
            state.entry = run;
            if !sys::JS_IsFunction(ctx, run) {
                return Err(ScriptError::load(
                    "the pack defines no __script.run".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Runs `run`'s handler until it settles or awaits an effect, draining every job it queued.
    /// A settled run is handed to `port.finish` before this returns; one awaiting an effect is
    /// finished by the [`Engine::complete`] that settles it.
    pub fn run(&mut self, port: &mut dyn Port, run: Run<'_>) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        // SAFETY: the runtime is live and its stack is now this thread's.
        unsafe { sys::JS_UpdateStackTop(self.rt()) };
        let held = state(ctx);
        held.random = seed(run.seed);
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
        self.settle(run.id, result);
        self.settle_pending();
        drained
    }

    /// Completes the effect a handler awaits with its answer, or rejects it with an `Error` of the
    /// message, and runs every job that queued; each run that settles is handed to
    /// `port.finish`.
    pub fn complete(
        &mut self,
        port: &mut dyn Port,
        now: Now,
        effect: Effect,
        answer: Result<&[u8], &str>,
    ) -> Result<(), ScriptError> {
        let ctx = self.ctx();
        // SAFETY: as in `run`.
        unsafe { sys::JS_UpdateStackTop(self.rt()) };
        let state = state(ctx);
        state.now = now;
        let Some(at) = state.effects.iter().position(|(held, _)| *held == effect) else {
            return Err(ScriptError::engine("an effect the engine is not awaiting"));
        };
        let (_, [resolve, reject]) = state.effects.swap_remove(at);
        let (settle, value) = match answer {
            Ok(bytes) => match state.builder.build(ctx, bytes, state.placeholder) {
                Ok(value) => (resolve, value),
                Err(_) => (
                    reject,
                    error(ctx, "the effect answered bytes that are not a value"),
                ),
            },
            Err(message) => (reject, error(ctx, message)),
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
        self.settle_pending();
        drained
    }

    /// The heap QuickJS holds now. It walks every object, so it is a measurement's, never a run's.
    #[must_use]
    pub fn memory(&self) -> Memory {
        let mut usage = sys::JSMemoryUsage::default();
        // SAFETY: the runtime is live; `usage` is the struct it fills.
        unsafe { sys::JS_ComputeMemoryUsage(self.rt(), &raw mut usage) };
        Memory {
            bytes: u64::try_from(usage.malloc_size).unwrap_or(0),
            blocks: u64::try_from(usage.malloc_count).unwrap_or(0),
        }
    }

    /// Frees every cycle no run reaches.
    pub fn collect(&mut self) {
        // SAFETY: the runtime is live and nothing runs.
        unsafe { sys::JS_RunGC(self.rt()) };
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

    /// Runs every queued job, then ends the synchronous sequence they made: what a `WeakRef`
    /// kept alive through it is released (`ClearKeptObjects`), whether or not a job threw. A job
    /// throws past its own promise only from QuickJS's allocation failures and from a
    /// `queueMicrotask` callback.
    fn drain(&mut self) -> Result<(), ScriptError> {
        let mut job = ptr::null_mut();
        let drained = loop {
            // SAFETY: the runtime is live.
            match unsafe { sys::JS_ExecutePendingJob(self.rt(), &raw mut job) } {
                0 => break Ok(()),
                1 => {}
                _ => break Err(ScriptError::engine(&self.exception())),
            }
        };
        // SAFETY: the runtime is live and no job runs.
        unsafe { sys::JS_ClearKeptObjects(self.rt()) };
        drained
    }

    /// Hands `result`, a run's call's answer, to the port once it settles, or keeps its promise.
    fn settle(&mut self, run: RunId, result: JSValue) {
        let ctx = self.ctx();
        if result.is_exception() {
            // SAFETY: the context holds the exception the call threw.
            let thrown = unsafe { sys::JS_GetException(ctx) };
            self.threw(run, thrown);
            return;
        }
        // SAFETY: `result` is the call's answer, owned here.
        let (settled, value) = unsafe {
            if sys::JS_IsPromise(result) {
                let settled = sys::JS_PromiseState(ctx, result);
                if settled == sys::JS_PROMISE_PENDING {
                    state(ctx).pending.push((run, result));
                    return;
                }
                let value = sys::JS_PromiseResult(ctx, result);
                sys::JS_FreeValue(ctx, result);
                (settled, value)
            } else {
                (sys::JS_PROMISE_FULFILLED, result)
            }
        };
        if settled == sys::JS_PROMISE_FULFILLED {
            self.returned(run, value);
        } else {
            self.threw(run, value);
        }
    }

    fn settle_pending(&mut self) {
        let ctx = self.ctx();
        let mut at = 0;
        while let Some(&(run, promise)) = state(ctx).pending.get(at) {
            // SAFETY: each pending promise is a live value the state owns.
            if unsafe { sys::JS_PromiseState(ctx, promise) } == sys::JS_PROMISE_PENDING {
                at += 1;
            } else {
                state(ctx).pending.swap_remove(at);
                self.settle(run, promise);
            }
        }
    }

    fn returned(&mut self, run: RunId, value: JSValue) {
        let ctx = self.ctx();
        let (encoder, written) = encode(ctx, value);
        // SAFETY: `value` is owned here.
        unsafe { sys::JS_FreeValue(ctx, value) };
        if let Some(port) = state(ctx).port {
            // SAFETY: the port is bound for the engine's call that is on the stack (`Bound`).
            let port = unsafe { &mut *port.as_ptr() };
            match written {
                Ok(()) => port.finish(run, Outcome::Returned(&encoder.out)),
                Err(unencodable) => port.finish(
                    run,
                    Outcome::Threw(Thrown {
                        name: "Error",
                        message: unencodable.message(),
                        stack: "",
                        data: None,
                    }),
                ),
            }
        }
        state(ctx).encoder = encoder;
    }

    fn threw(&mut self, run: RunId, thrown: JSValue) {
        let ctx = self.ctx();
        let text = |field: &CStr| -> Text {
            // SAFETY: `thrown` is live; the property's reference is freed once its text is read.
            unsafe {
                let value = sys::JS_GetPropertyStr(ctx, thrown, field.as_ptr());
                let text = Text::of(ctx, value);
                sys::JS_FreeValue(ctx, value);
                text
            }
        };
        let (name, message, stack) = if thrown.is_object() {
            (text(c"name"), text(c"message"), text(c"stack"))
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
        // SAFETY: `thrown` is owned here.
        unsafe { sys::JS_FreeValue(ctx, thrown) };
        let data = data.and_then(|(encoder, written)| written.is_ok().then_some(encoder));
        if let Some(port) = state(ctx).port {
            // SAFETY: the port is bound for the engine's call that is on the stack (`Bound`).
            let port = unsafe { &mut *port.as_ptr() };
            port.finish(
                run,
                Outcome::Threw(Thrown {
                    name: name.str(),
                    message: message.str(),
                    stack: stack.str(),
                    data: data.as_ref().map(|encoder| encoder.out.as_slice()),
                }),
            );
        }
        if let Some(encoder) = data {
            state(ctx).encoder = encoder;
        }
    }

    /// The pending exception's message and stack, which the context no longer holds after.
    #[cold]
    #[inline(never)]
    fn exception(&self) -> String {
        // SAFETY: the context is live; the exception is owned by `describe`.
        let thrown = unsafe { sys::JS_GetException(self.ctx()) };
        self.describe(thrown)
    }

    /// A thrown value's message and stack, as a load failure reports it; the value is freed.
    #[cold]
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
            ] {
                sys::JS_FreeValue(ctx, value);
            }
            for (_, name) in state.names.drain() {
                sys::JS_FreeValue(ctx, name);
            }
            for (_, [resolve, reject]) in state.effects.drain(..) {
                sys::JS_FreeValue(ctx, resolve);
                sys::JS_FreeValue(ctx, reject);
            }
            for (_, promise) in state.pending.drain(..) {
                sys::JS_FreeValue(ctx, promise);
            }
            sys::JS_ClearKeptObjects(self.rt());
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

/// A JavaScript value's text as a C string QuickJS lends, freed on drop.
struct Text {
    ctx: *mut JSContext,
    ptr: *const c_char,
    len: usize,
}

impl Text {
    fn of(ctx: *mut JSContext, value: JSValue) -> Self {
        let mut len = 0;
        let ptr = if value.is_undefined() {
            ptr::null()
        } else {
            // SAFETY: `value` is a live value of the context; the string is freed on drop.
            unsafe { sys::JS_ToCStringLen2(ctx, &raw mut len, value, false) }
        };
        if ptr.is_null() {
            // SAFETY: a failed conversion leaves its exception pending, which is dropped here.
            unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
        }
        Self { ctx, ptr, len }
    }

    fn empty(ctx: *mut JSContext) -> Self {
        Self {
            ctx,
            ptr: ptr::null(),
            len: 0,
        }
    }

    fn str(&self) -> &str {
        if self.ptr.is_null() {
            return "";
        }
        // SAFETY: QuickJS lent `len` bytes of UTF-8 at `ptr`, live until this is dropped.
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) };
        std::str::from_utf8(bytes).unwrap_or_default()
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `ptr` is the C string `JS_ToCStringLen2` lent, freed once.
            unsafe { sys::JS_FreeCString(self.ctx, self.ptr) };
        }
    }
}

fn runtime() -> *mut JSRuntime {
    #[cfg(feature = "heap")]
    {
        // SAFETY: the functions are the counted allocator's, live for the program.
        unsafe { sys::JS_NewRuntime2(&raw const crate::heap::FUNCTIONS, ptr::null_mut()) }
    }
    #[cfg(not(feature = "heap"))]
    {
        // SAFETY: no precondition.
        unsafe { sys::JS_NewRuntime() }
    }
}

/// A context with every intrinsic `JS_NewContext` adds but `eval` and `performance`, and with
/// `DOMException`: the engine runs only the bytecode a pack holds, and `install` gives it the
/// run's `performance`.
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
            || sys::JS_AddIntrinsicWeakRef(ctx) != 0
            || sys::JS_AddIntrinsicDOMException(ctx) != 0
            || sys::JS_AddIntrinsicAToB(ctx) != 0;
        if failed {
            sys::JS_FreeContext(ctx);
            return ptr::null_mut();
        }
        ctx
    }
}

/// The xorshift128+ state a run's 16-byte seed spells, never all zero.
fn seed(bytes: [u8; 16]) -> [u64; 2] {
    let mut halves = [0u8; 8];
    halves.copy_from_slice(&bytes[..8]);
    let low = u64::from_le_bytes(halves);
    halves.copy_from_slice(&bytes[8..]);
    let high = u64::from_le_bytes(halves);
    if low | high == 0 {
        [1, 0]
    } else {
        [low, high]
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

/// A new `Error` of `message`, as a port refusal reaches the handler.
fn error(ctx: *mut JSContext, message: &str) -> JSValue {
    // SAFETY: the context is live; the message string is handed to the error's define.
    unsafe {
        let error = sys::JS_NewError(ctx);
        let text = sys::JS_NewStringLen(ctx, message.as_ptr().cast(), message.len());
        define(ctx, error, c"message", text);
        error
    }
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

#[derive(Clone, Copy)]
enum Verb {
    Read,
    Write,
}

/// `__port.read(op, argument)` and `__port.write(op, argument)`: the argument encoded, the port
/// called, and its answer built as a promise already settled, as every `ctx.db` call answers one:
/// the core answers synchronously, so no job resolves it, and an `await` of it resumes from one.
fn call(ctx: *mut JSContext, count: c_int, values: *mut JSValue, verb: Verb) -> JSValue {
    let mut op = 0;
    // SAFETY: the argument is a live value of the context.
    if unsafe { sys::JS_ToInt32(ctx, &raw mut op, argument(values, count, 0)) } < 0 {
        return JSValue::EXCEPTION;
    }
    let Some(port) = state(ctx).port else {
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
        Verb::Read => port.read(op, &encoder.out),
        Verb::Write => port.write(op, &encoder.out),
    };
    let state = state(ctx);
    let (reject, value) = match answer {
        Ok(bytes) => match state.builder.build(ctx, bytes, state.placeholder) {
            Ok(value) => (false, value),
            Err(_) => (
                true,
                error(ctx, "the port answered bytes that are not a value"),
            ),
        },
        Err(message) => (true, error(ctx, message)),
    };
    state.encoder = encoder;
    // SAFETY: `value` is owned here; the promise takes its own reference.
    unsafe {
        let promise = sys::JS_NewSettledPromise(ctx, reject, value);
        sys::JS_FreeValue(ctx, value);
        promise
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
    let Some(port) = state(ctx).port else {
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
            state.effects.push((id, funcs));
            promise
        }
        Err(message) => {
            // SAFETY: the promise and its functions were made above and are freed once.
            unsafe {
                sys::JS_FreeValue(ctx, promise);
                sys::JS_FreeValue(ctx, funcs[0]);
                sys::JS_FreeValue(ctx, funcs[1]);
            }
            throw(ctx, message)
        }
    }
}

/// `Math.random()`: xorshift128+ over the run's seed, 53 bits of it a float in [0, 1).
unsafe extern "C" fn random(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
) -> JSValue {
    let state = state(ctx);
    let [mut s1, s0] = state.random;
    state.random[0] = s0;
    s1 ^= s1 << 23;
    s1 ^= s1 >> 17;
    s1 ^= s0 ^ (s0 >> 26);
    state.random[1] = s1;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a 53-bit integer converts to f64 exactly"
    )]
    let unit = (s1.wrapping_add(s0) >> 11) as f64 / (1u64 << 53) as f64;
    JSValue::number(unit)
}

/// `Date.now()`: the run's wall clock.
unsafe extern "C" fn wall(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
) -> JSValue {
    JSValue::number(state(ctx).now.wall_ms)
}

/// `performance.now()`: the run's monotonic clock.
unsafe extern "C" fn monotonic(
    ctx: *mut JSContext,
    _this: JSValue,
    _argc: c_int,
    _argv: *mut JSValue,
) -> JSValue {
    JSValue::number(state(ctx).now.mono_ms)
}

/// `Date`: QuickJS's own, except that it reads the run's wall clock where it would read the
/// system's: constructed without arguments, or called as a function.
unsafe extern "C" fn date(
    ctx: *mut JSContext,
    new_target: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    let state = state(ctx);
    let now = JSValue::number(state.now.wall_ms);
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
            return sys::JS_CallConstructor2(ctx, state.date, new_target, 1, &raw const now);
        }
        sys::JS_CallConstructor2(ctx, state.date, new_target, count, values)
    }
}

/// The module loader: a module named by an import is read from the pack on its first import.
unsafe extern "C" fn load(
    ctx: *mut JSContext,
    name: *const c_char,
    opaque: *mut c_void,
) -> *mut JSModuleDef {
    // SAFETY: the opaque is the engine's pack, live as long as the runtime; QuickJS passes a
    // NUL-terminated name.
    let (pack, name) = unsafe { (&*opaque.cast::<Pack>(), CStr::from_ptr(name)) };
    let Some(code) = name.to_str().ok().and_then(|name| pack.module(name)) else {
        throw(ctx, "an import names a module the pack does not hold");
        return ptr::null_mut();
    };
    // SAFETY: `code` is bytecode the pack holds; the module value is released once its
    // definition, which the context keeps, is taken.
    unsafe {
        let module = sys::JS_ReadObject(ctx, code.as_ptr(), code.len(), sys::JS_READ_OBJ_BYTECODE);
        if module.is_exception() {
            return ptr::null_mut();
        }
        if module.tag() != sys::JS_TAG_MODULE {
            sys::JS_FreeValue(ctx, module);
            throw(ctx, "a pack's module that is not a module");
            return ptr::null_mut();
        }
        let definition = module.ptr().cast::<JSModuleDef>();
        sys::JS_FreeValue(ctx, module);
        definition
    }
}
