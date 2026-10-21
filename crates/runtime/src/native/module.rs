//! An application's modules, evaluated when a call first reaches one of their functions: Convex
//! loads only the called function's module (`docs/laws/engine.md`, "Modules"), so opening a pack
//! costs the shim alone and a device holds the state of the modules its calls reached.

use super::{entry, Call, Entry, Fault};
use crate::engine::{self, state, Random};
use crate::port::Kind;
use crate::sys::{self, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"evaluate", 1, evaluate)];

/// `evaluate(name)`: the namespace of the pack's module `name`, evaluated on the first call with
/// its static imports as a query evaluates, at the engine's import clock and seed (Convex's import
/// phase, `crates/isolate/src/environment/udf/phase.rs`: `import_phase_rng_seed`,
/// `import_phase_unix_timestamp`), fresh for each module graph, never the calling run's; a module
/// whose top level throws throws it at every call. A module whose top level awaits answers the
/// promise of its evaluation, whose rest runs on the run's clock; once it settles, `evaluate`
/// answers the namespace.
fn evaluate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let name = call.text(0)?;
    let definition = engine::module(ctx, name.str()).ok_or(Fault::Pending)?;
    drop(name);
    let module = JSValue::module(definition.as_ptr());
    let held = state(ctx);
    let (now, seed) = held.import;
    let run_now = std::mem::replace(&mut held.now, now);
    let run_random = std::mem::replace(&mut held.random, Random::seeded(seed));
    let run_kind = std::mem::replace(&mut held.segment.kind, Kind::Query);
    // SAFETY: `definition` is a module the context holds; the reference the evaluation takes is
    // a new one, so the context's own stays.
    let evaluated = unsafe {
        if sys::JS_ResolveModule(ctx, module) < 0 {
            JSValue::EXCEPTION
        } else {
            sys::JS_EvalFunction(ctx, sys::JS_DupValue(ctx, module))
        }
    };
    let held = state(ctx);
    held.now = run_now;
    held.random = run_random;
    held.segment.kind = run_kind;
    if evaluated.is_exception() {
        return Err(Fault::Pending);
    }
    // SAFETY: `evaluated` is the promise of the module's evaluation, owned here: handed to the
    // caller while it is pending, freed once otherwise.
    unsafe {
        match sys::JS_PromiseState(ctx, evaluated) {
            sys::JS_PROMISE_PENDING => Ok(evaluated),
            sys::JS_PROMISE_FULFILLED => {
                sys::JS_FreeValue(ctx, evaluated);
                let namespace = sys::JS_GetModuleNamespace(ctx, definition.as_ptr());
                if namespace.is_exception() {
                    return Err(Fault::Pending);
                }
                Ok(namespace)
            }
            _ => {
                let reason = sys::JS_PromiseResult(ctx, evaluated);
                state(ctx).handled(ctx, evaluated);
                sys::JS_FreeValue(ctx, evaluated);
                sys::JS_Throw(ctx, reason);
                Err(Fault::Pending)
            }
        }
    }
}
