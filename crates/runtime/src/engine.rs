mod port;
mod runs;
mod state;

use std::rc::Rc;

use ::pack::Pack;

use self::runs::{Awaited, Origin, Unsettled, Verdict};
use self::state::{Intrinsics, Meter, Script, Segment, World};
use crate::ScriptError;
use crate::budget;
use crate::disclosure::{self, Disclosure};
use crate::modules;
use crate::native::{self, Natives};
use crate::port::{Effect, Kind, Now, Outcome, Port, Rejected, Run, RunId};
use crate::region;
use crate::spelling::Speller;
use crate::value::{
    Args, Context, Data, Held, Job, Leaked, Module, PromiseState, Runtime, Text, Thrown, Vm, pinned,
};

pub(crate) use port::{PORT, asked, refused};
pub(crate) use state::{Abort, Body, Failed, Random, State};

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

/// docs/spec/runtime/engine.yaml, Encoded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unspelled {
    /// docs/spec/runtime/engine.yaml, Encoded
    Deep,
    /// docs/spec/runtime/engine.yaml, Encoded
    Unread,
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
        let runtime = Runtime::open(&heap).ok_or_else(|| ScriptError::engine("no runtime"))?;
        // docs/spec/runtime/modules.yaml, Bodies; docs/spec/runtime/engine.yaml, Freed
        let Some(atoms) =
            modules::atoms(&mut *pack).filter(|atoms| runtime.install_atoms(pinned(atoms)))
        else {
            return Err(ScriptError::pack(
                "a pack whose atoms the engine cannot install",
            ));
        };
        let state = Leaked::new(State::new(
            now,
            seed,
            atoms,
            pack,
            Natives::open(entries, chunks),
            Rc::clone(&heap),
        ));
        let Some((vm, ctx)) = runtime.context(state.pointer()) else {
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
        let speller = Speller::open(ctx, &global);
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
        ctx.state().realm.intrinsics = Some(Rc::new(Intrinsics {
            speller,
            date: original,
        }));
        Ok(())
    }

    /// docs/spec/runtime/engine.yaml, Warm; docs/spec/errors/codes.yaml, Forged
    fn load(&mut self, entry: &str) -> Result<(), ScriptError> {
        let loaded = self.warm(entry);
        let runs = &mut self.ctx.state().runs;
        drop(runs.take_rejection(RunId(0), |_| true));
        runs.forget(RunId(0));
        runs.prune(RunId(0));
        loaded
    }

    /// docs/spec/runtime/engine.yaml, Warm
    fn warm(&mut self, entry: &str) -> Result<(), ScriptError> {
        let ctx = self.ctx;
        self.begin(RunId(0), Kind::Query, Body::Load, 0, Some(budget::CALLS));
        let code = ctx
            .state()
            .leased(entry, |state| {
                modules::module(&mut *state.modules.pack, entry)
            })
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
        ctx.state().realm.script = Some(Script {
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
    fn begin(&mut self, run: RunId, kind: Kind, body: Body, base: u64, budget: Option<u64>) {
        let ctx = self.ctx;
        // docs/spec/runtime/engine.yaml, Memory
        self.heap.refused();
        // docs/spec/runtime/engine.yaml, Entered
        self.vm.update_stack_top();
        let start = ctx.interrupt_counter();
        // docs/spec/runtime/engine.yaml, Settled
        ctx.set_continuation(&ctx.undefined());
        ctx.state().segment = Segment {
            run,
            kind,
            body,
            meter: Meter {
                base,
                budget,
                calls: 0,
                start,
                ended: None,
            },
        };
    }

    /// docs/spec/runtime/engine.yaml, Settled
    pub fn run(&mut self, port: &mut dyn Port, run: Run<'_>) -> Result<(), ScriptError> {
        let ctx = self.ctx;
        self.begin(
            run.id,
            run.kind,
            Body::Handler,
            0,
            (run.bounded && run.kind != Kind::Action).then_some(budget::CALLS),
        );
        Disclosure::open(ctx, run.kind);
        ctx.state().world = World {
            now: run.now,
            random: Random::seeded(run.seed),
        };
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
            ctx.state().runs.prune(run.id);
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
        let Some((awaited, kind, base, budget)) = ctx.state().runs.answered(effect) else {
            return Err(ScriptError::engine("an effect the engine is not awaiting"));
        };
        let Awaited {
            run,
            resolve,
            reject,
        } = awaited;
        self.begin(run, kind, Body::Handler, base, budget);
        ctx.state().world.now = now;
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
            if state.ended() {
                drop(state.runs.take_pending(run));
                self.exceeded(run);
            } else {
                let spent = state.segment.spent();
                if let Some(held) = state.runs.pending(run) {
                    held.spent = spent;
                }
            }
            self.settle_pending(run);
            ctx.state().runs.prune(run);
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
        self.begin(RunId(0), Kind::Query, Body::Load, 0, Some(budget::CALLS));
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
        if let Some(name) = ctx.state().realm.names.get(function) {
            return Ok(name.dup());
        }
        let name = ctx
            .string(function)
            .map_err(|Thrown| ScriptError::engine("no memory for a function's name"))?;
        ctx.state().realm.names.insert(function.into(), name.dup());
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
                    let Some(batch) = state.runs.batch() else {
                        return Ok(());
                    };
                    // docs/spec/runtime/engine.yaml, Batched
                    for deferred in &batch {
                        if deferred
                            .settle
                            .call(&ctx.undefined(), [&deferred.value])
                            .is_err()
                        {
                            ctx.swallow();
                        }
                    }
                    ctx.state().runs.recycle(batch);
                }
                Job::Ran => {}
                Job::Threw if ctx.state().ended() => ctx.swallow(),
                Job::Threw => return Err(ScriptError::engine(&self.exception())),
            }
        }
    }

    /// docs/spec/runtime/engine.yaml, Settled
    fn conclude(&mut self, run: RunId, kind: Kind, result: Result<Held<'static>, Thrown>) {
        let ctx = self.ctx;
        let settled = match result {
            Ok(result) => self.observe(result),
            Err(Thrown) => Ok(Verdict::Threw(ctx.exception())),
        };
        if ctx.state().ended() {
            drop(settled);
            self.exceeded(run);
            return;
        }
        match settled {
            Ok(verdict) => self.deliver(run, verdict),
            Err(promise) => {
                let state = ctx.state();
                let spent = state.segment.spent();
                let budget = state.segment.meter.budget;
                report(ctx, run, &promise);
                ctx.state().runs.pend(
                    run,
                    Unsettled {
                        kind,
                        promise,
                        spent,
                        budget,
                    },
                );
            }
        }
    }

    /// docs/spec/runtime/engine.yaml, Settled, Unhandled
    fn observe(&self, result: Held<'static>) -> Result<Verdict, Held<'static>> {
        if !result.is_promise() {
            return Ok(Verdict::Returned(result));
        }
        let verdict = match result.promise_state() {
            PromiseState::Unsettled => return Err(result),
            PromiseState::Fulfilled => Verdict::Returned,
            PromiseState::Rejected => Verdict::Threw,
        };
        let value = result.promise_result();
        self.ctx.state().handled(&result);
        Ok(verdict(value))
    }

    /// docs/spec/runtime/engine.yaml, Settled
    fn settle_pending(&mut self, again: RunId) {
        let ctx = self.ctx;
        for run in ctx.state().runs.ready(again) {
            let Some(Unsettled { promise, .. }) = ctx.state().runs.take_pending(run) else {
                continue;
            };
            let verdict = self.observe(promise).unwrap_or_else(|promise| {
                drop(promise);
                Verdict::Stalled
            });
            self.deliver(run, verdict);
            ctx.state().runs.prune(run);
        }
    }

    /// docs/spec/runtime/engine.yaml, Settled, Ended
    fn deliver(&mut self, run: RunId, verdict: Verdict) {
        let ctx = self.ctx;
        match verdict {
            Verdict::Returned(value) => self.returned(run, value),
            Verdict::Threw(thrown) => {
                drop(ctx.state().runs.take_rejection(run, |_| true));
                self.threw(run, &thrown);
            }
            Verdict::Stalled => {
                drop(ctx.state().runs.take_rejection(run, |_| true));
                self.finish(run, unstacked(None, "Error", NEVER));
            }
            Verdict::Cut(how) => {
                drop(ctx.state().runs.take_rejection(run, |_| true));
                match how {
                    Failed::Rejected(reason) => self.threw(run, &reason),
                    Failed::Ended(Abort { code, message }) => {
                        let name = if code.is_some() {
                            "ConvexEmbeddedError"
                        } else {
                            ""
                        };
                        self.finish(run, unstacked(code, name, &message));
                    }
                    Failed::Exceeded(message) => self.finish(run, Outcome::Exceeded(message)),
                }
                // docs/spec/runtime/engine.yaml, Memory
                self.vm.run_gc();
            }
        }
    }

    /// docs/spec/errors/codes.yaml, Forged; docs/spec/runtime/shim.yaml, Timed
    fn finish(&mut self, run: RunId, outcome: Outcome<'_>) {
        let state = self.ctx.state();
        state.runs.forget(run);
        if let Some(port) = state.port.port() {
            port.finish(run, outcome);
        }
    }

    /// docs/spec/runtime/engine.yaml, Ended
    fn exceeded(&mut self, run: RunId) {
        let how = self.ctx.state().cut();
        self.deliver(run, Verdict::Cut(how));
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
        let built = ctx.state().runs.built(run, thrown);
        let decoded = scripted(ctx, |script| &script.decoded);
        let intrinsics = ctx.state().realm.intrinsics.clone();
        let extracted = intrinsics
            .as_deref()
            .and_then(|own| own.speller.extracted(ctx, thrown, &decoded, built));
        let described = match (&intrinsics, &extracted) {
            (Some(own), None) => Some(own.speller.described(ctx, thrown)),
            _ => None,
        };
        let held = extracted
            .as_ref()
            .map_or_else(|| ctx.undefined(), |read| read.data.dup());
        // docs/spec/errors/codes.yaml, Typed
        let code = held.property(c"code");
        let text = code.lent_string();
        let current = text.as_ref().map(Text::str);
        // docs/spec/errors/codes.yaml, Rethrown
        let carrier = extracted.as_ref().map(|read| &read.message);
        // docs/spec/errors/codes.yaml, Forged
        let coded = ctx.state().runs.carried(run, thrown, current, carrier);
        let forged = current.is_some_and(|current| current.starts_with("EMBEDDED_"));
        let origin = match (coded, forged) {
            (Some(coded), _) => Origin::Carried(coded),
            (None, true) => Origin::Forged,
            (None, false) => Origin::Thrown,
        };
        let (coded, name, kept) = match &origin {
            Origin::Carried(coded) => (Some(coded), &*coded.name, held.property(c"data")),
            Origin::Forged => (None, "Error", ctx.undefined()),
            Origin::Thrown => (
                None,
                extracted.as_ref().map_or_default(|read| read.name.as_str()),
                held.dup(),
            ),
        };
        let data = if kept.is_undefined() {
            None
        } else {
            spelled(ctx, &kept)
        };
        self.finish(
            run,
            Outcome::Threw(crate::port::Thrown {
                code: coded.map(|coded| &*coded.code),
                refusal: coded.and_then(|coded| coded.refusal.as_deref()),
                name,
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

impl Unspelled {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Deep => "a value nested deeper than Convex admits",
            Self::Unread => "",
        }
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
    Outcome::Threw(crate::port::Thrown {
        code,
        refusal: None,
        name,
        message,
        stack: "",
        data: None,
    })
}

fn scripted(ctx: &Context, pick: fn(&Script) -> &Held<'static>) -> Held<'_> {
    match &ctx.state().realm.script {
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
pub(crate) fn texted(text: &Held<'_>, out: &mut Vec<u8>) -> Result<(), Unspelled> {
    let Some(text) = text.lent_string() else {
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

/// docs/spec/mutations/nested.yaml, Random
pub(crate) fn draw(ctx: &Context, work: &mut dyn FnMut(&mut Random)) {
    if ctx.state().body() == Body::Import
        || !native::context::part(ctx, 1).with_word(&mut |bytes| {
            let mut random = Random {
                state: u32::from_le_bytes(*bytes),
            };
            work(&mut random);
            *bytes = random.state.to_le_bytes();
        })
    {
        work(&mut ctx.state().world.random);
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
        Data::Get => disclosure::get(ctx, this, data),
        Data::Set => Ok(disclosure::set(ctx, this, args, data)),
        Data::Settled => {
            let half = |at| data.get(at).to_int32().unwrap_or_default().cast_unsigned();
            let run = u64::from(half(1)) << 32 | u64::from(half(0));
            ctx.state().runs.file(RunId(run));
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
    let Some(original) = state.realm.intrinsics.as_ref().map(|own| own.date.dup()) else {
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
    if let Some(module) = ctx.state().modules.read.get(name) {
        return Some(*module);
    }
    let Some(code) = ctx.state().leased(name, |state| {
        modules::module(&mut *state.modules.pack, name)
    }) else {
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
    ctx.state().modules.read.insert(name.into(), module);
    Some(module)
}
