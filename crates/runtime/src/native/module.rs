//! docs/spec/runtime/modules.yaml, Lazy

use super::{Call, Entry, Fault, entry};
use crate::engine::{self, Abort, Failed};
use crate::value::{Context, Held, PromiseState};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"evaluate", 1, evaluate)];

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) const MISSING: &str = "EMBEDDED_INVARIANT";

/// docs/spec/runtime/modules.yaml, Await
const AWAITS: &str = "Top-level awaits in source files are unsupported";

/// docs/spec/runtime/modules.yaml, Lazy, Import, Failed, Await
fn evaluate<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let name = call.text(0)?;
    linkable(ctx)?;
    match ctx.state().failed.get(name.str()) {
        Some(Failed::Exceeded(message)) => return Err(Fault::Exceeded(message)),
        Some(Failed::Ended(ending)) => return Err(Fault::Failed(ending.clone())),
        Some(Failed::Rejected(reason)) => return Err(ctx.throw(reason.dup()).into()),
        None => {}
    }
    let definition = engine::module(ctx, name.str()).ok_or(Fault::Thrown)?;
    let module = definition.value(ctx);
    let caller = ctx.state().import(ctx);
    // docs/spec/runtime/engine.yaml, Unhandled
    let (linked, evaluated) = if ctx.resolve(&module).is_err() {
        (Err(unlinked(ctx)), None)
    } else {
        let evaluated = ctx.evaluate(module.dup()).ok();
        if let Some(evaluated) = &evaluated {
            ctx.state().handled(evaluated);
        }
        (Ok(()), evaluated)
    };
    // docs/spec/runtime/modules.yaml, Failed
    let (ended, rejected) = match ctx.state().resume(ctx, caller) {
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
    linked?;
    let Some(evaluated) = evaluated else {
        if let Some((failed, fault)) = ended {
            ctx.swallow();
            ctx.state().failed.insert(name.str().into(), failed);
            return Err(fault);
        }
        return Err(Fault::Thrown);
    };
    let settled = evaluated.promise_state();
    let result = evaluated.promise_result();
    drop(evaluated);
    if let Some((failed, fault)) = ended {
        ctx.state().failed.insert(name.str().into(), failed);
        return Err(fault);
    }
    match settled {
        PromiseState::Unsettled => return Err(Fault::Error(AWAITS.to_owned())),
        PromiseState::Fulfilled => {}
        PromiseState::Rejected => return Err(ctx.throw(result).into()),
    }
    if let Some(reason) = rejected {
        let thrown = ctx.throw(reason.dup());
        ctx.state()
            .failed
            .insert(name.str().into(), Failed::Rejected(reason));
        return Err(thrown.into());
    }
    Ok(ctx.namespace(definition)?)
}

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) fn linkable(ctx: &Context) -> Result<(), Fault> {
    match &ctx.state().unlinked {
        Some(ending) => Err(Fault::Failed(ending.clone())),
        None => Ok(()),
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) fn unlinked(ctx: &Context) -> Fault {
    let message = ctx
        .exception()
        .text()
        .map_or_else(String::new, |text| text.str().to_owned());
    let ending = Abort {
        code: Some(MISSING),
        message,
    };
    ctx.state().unlinked = Some(ending.clone());
    Fault::Failed(ending)
}
