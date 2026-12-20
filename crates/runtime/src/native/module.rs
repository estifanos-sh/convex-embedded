//! docs/spec/runtime/modules.yaml, Lazy

use super::{Call, Entry, Fault, Text, entry};
use crate::engine::{self, Abort, Failed, state};
use crate::sys::{self, JSContext, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"evaluate", 1, evaluate)];

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) const MISSING: &str = "EMBEDDED_INVARIANT";

/// docs/spec/runtime/modules.yaml, Await
const AWAITS: &str = "Top-level awaits in source files are unsupported";

/// docs/spec/runtime/modules.yaml, Lazy, Import, Failed, Await
fn evaluate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let name = call.text(0)?;
    linkable(ctx)?;
    match state(ctx).failed.get(name.str()) {
        Some(Failed::Exceeded(message)) => return Err(Fault::Exceeded(message)),
        Some(Failed::Ended(ending)) => return Err(Fault::Failed(ending.clone())),
        Some(Failed::Rejected(reason)) => {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_Throw(ctx, sys::JS_DupValue(ctx, *reason)) };
            return Err(Fault::Thrown);
        }
        None => {}
    }
    let definition = engine::module(ctx, name.str()).ok_or(Fault::Thrown)?;
    let module = JSValue::module(definition.as_ptr());
    let caller = state(ctx).import(ctx);
    // SAFETY: docs/spec/runtime/engine.yaml, Unhandled, Freed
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
    // docs/spec/runtime/modules.yaml, Failed
    let (ended, rejected) = match state(ctx).resume(ctx, caller) {
        Some(Failed::Exceeded(message)) => (
            Some((Failed::Exceeded(message), Fault::Exceeded(message))),
            None,
        ),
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
        if let Some((failed, fault)) = ended {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
            state(ctx).failed.insert(name.str().into(), failed);
            return Err(fault);
        }
        return Err(Fault::Thrown);
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_Throw(ctx, sys::JS_DupValue(ctx, reason)) };
        state(ctx)
            .failed
            .insert(name.str().into(), Failed::Rejected(reason));
        return Err(Fault::Thrown);
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let namespace = unsafe { sys::JS_GetModuleNamespace(ctx, definition.as_ptr()) };
    if namespace.is_exception() {
        return Err(Fault::Thrown);
    }
    Ok(namespace)
}

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) fn linkable(ctx: *mut JSContext) -> Result<(), Fault> {
    match &state(ctx).unlinked {
        Some(ending) => Err(Fault::Failed(ending.clone())),
        None => Ok(()),
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) fn unlinked(ctx: *mut JSContext) -> Fault {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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

/// docs/spec/runtime/modules.yaml, Failed
fn free(ctx: *mut JSContext, rejected: Option<JSValue>) {
    if let Some(reason) = rejected {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, reason) };
    }
}
