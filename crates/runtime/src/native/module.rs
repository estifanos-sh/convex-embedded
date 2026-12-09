//! An application's modules, evaluated when a call first reaches one of their functions: Convex
//! loads only the called function's module (docs/spec/runtime/modules.yaml, Lazy), so opening a pack
//! costs the shim alone and a device holds the state of the modules its calls reached.

use super::{Call, Entry, Fault, Text, entry};
use crate::engine::{self, Abort, Failed, state};
use crate::sys::{self, JSContext, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"evaluate", 1, evaluate)];

/// The code of a module or chunk the pack lacks: a packaging bug.
pub(super) const MISSING: &str = "EMBEDDED_INVARIANT";

/// Convex's text for a module whose evaluation is still pending once its top level has run
/// (`crates/isolate/src/execution_scope.rs`, `instantiate_and_eval_module`).
const AWAITS: &str = "Top-level awaits in source files are unsupported";

/// `evaluate(name)`: the namespace of the pack's module `name`, evaluated on the first call with
/// its static imports in Convex's import phase ([`engine::State::import`]); a module whose top
/// level throws throws it at every call, and one whose top level awaits is refused with Convex's
/// text, as Convex refuses it.
fn evaluate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let name = call.text(0)?;
    linkable(ctx)?;
    match state(ctx).failed.get(name.str()) {
        Some(Failed::Exceeded) => return Err(Fault::Exceeded),
        Some(Failed::Ended(ending)) => return Err(Fault::Failed(ending.clone())),
        Some(Failed::Rejected(reason)) => {
            // SAFETY: the state holds `reason`; the context takes the reference thrown.
            unsafe { sys::JS_Throw(ctx, sys::JS_DupValue(ctx, *reason)) };
            return Err(Fault::Thrown);
        }
        None => {}
    }
    let definition = engine::module(ctx, name.str()).ok_or(Fault::Thrown)?;
    let module = JSValue::module(definition.as_ptr());
    let caller = state(ctx).import(ctx);
    // SAFETY: `definition` is a module the context holds; the reference the evaluation takes is
    // a new one, so the context's own stays. The promise an evaluation answers is marked handled
    // before the import's own rejections are read, so it is never taken for one of them.
    let (linked, evaluated) = unsafe {
        if sys::JS_ResolveModule(ctx, module) < 0 {
            (Err(unlinked(ctx)), JSValue::EXCEPTION)
        } else {
            let evaluated = sys::JS_EvalFunction(ctx, sys::JS_DupValue(ctx, module));
            if !evaluated.is_exception() {
                state(ctx).handled(ctx, evaluated);
            }
            (Ok(()), evaluated)
        }
    };
    // QuickJS can neither evaluate an errored module again nor forget one, and an import runs at
    // the import clock and seed on a budget of its own, so evaluating it again would end the same
    // way: the module keeps how its import ended, typed as it ended, for every later call, as
    // Convex's evaluation for each request ends it again.
    let (ended, rejected) = match state(ctx).resume(ctx, caller) {
        Some(Failed::Exceeded) => (Some((Failed::Exceeded, Fault::Exceeded)), None),
        Some(Failed::Ended(ending)) => {
            let fault = Fault::Failed(ending.clone());
            (Some((Failed::Ended(ending), fault)), None)
        }
        Some(Failed::Rejected(reason)) => (None, Some(reason)),
        None => (None, None),
    };
    if let Err(fault) = linked {
        free(ctx, rejected);
        return Err(fault);
    }
    if evaluated.is_exception() {
        free(ctx, rejected);
        return Err(Fault::Thrown);
    }
    // SAFETY: `evaluated` is the promise of the module's evaluation, owned here and freed once;
    // its result, a reference of its own, is thrown or freed once.
    let settled = unsafe {
        let settled = sys::JS_PromiseState(ctx, evaluated);
        let result = sys::JS_PromiseResult(ctx, evaluated);
        sys::JS_FreeValue(ctx, evaluated);
        if let Some((failed, fault)) = ended {
            sys::JS_FreeValue(ctx, result);
            state(ctx).failed.insert(name.str().into(), failed);
            Err(fault)
        } else if settled == sys::JS_PROMISE_PENDING {
            sys::JS_FreeValue(ctx, result);
            Err(Fault::Error(AWAITS.to_owned()))
        } else if settled == sys::JS_PROMISE_FULFILLED {
            sys::JS_FreeValue(ctx, result);
            Ok(())
        } else {
            sys::JS_Throw(ctx, result);
            Err(Fault::Thrown)
        }
    };
    if let Err(fault) = settled {
        free(ctx, rejected);
        return Err(fault);
    }
    if let Some(reason) = rejected {
        // SAFETY: the state keeps `reason`; the context takes a reference of its own.
        unsafe { sys::JS_Throw(ctx, sys::JS_DupValue(ctx, reason)) };
        state(ctx)
            .failed
            .insert(name.str().into(), Failed::Rejected(reason));
        return Err(Fault::Thrown);
    }
    // SAFETY: `definition` is a module the context holds, evaluated.
    let namespace = unsafe { sys::JS_GetModuleNamespace(ctx, definition.as_ptr()) };
    if namespace.is_exception() {
        return Err(Fault::Thrown);
    }
    Ok(namespace)
}

/// Refuses every module evaluation, an application module's or a shim chunk's, once a module graph
/// failed to link: QuickJS leaves a graph whose resolution failed marked resolved with an import
/// missing, and finds its modules by name for any later import, so no module may link after it.
pub(super) fn linkable(ctx: *mut JSContext) -> Result<(), Fault> {
    match &state(ctx).unlinked {
        Some(ending) => Err(Fault::Failed(ending.clone())),
        None => Ok(()),
    }
}

/// The refusal of a module graph whose `JS_ResolveModule` failed, a pack lacking a module it
/// names (docs/spec/runtime/pack/manifest.yaml, Missing), kept for every later evaluation
/// ([`linkable`]).
pub(super) fn unlinked(ctx: *mut JSContext) -> Fault {
    // SAFETY: the context holds the resolution's exception, taken here and freed once read.
    let message = unsafe {
        let thrown = sys::JS_GetException(ctx);
        let message = Text::of(ctx, thrown).str().to_owned();
        sys::JS_FreeValue(ctx, thrown);
        message
    };
    let ending = Abort {
        code: Some(MISSING),
        message,
    };
    state(ctx).unlinked = Some(ending.clone());
    Fault::Failed(ending)
}

/// Frees the rejection left by an import that failed otherwise.
fn free(ctx: *mut JSContext, rejected: Option<JSValue>) {
    if let Some(reason) = rejected {
        // SAFETY: `reason` is owned here.
        unsafe { sys::JS_FreeValue(ctx, reason) };
    }
}
