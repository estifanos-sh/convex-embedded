//! docs/spec/runtime/modules.yaml, Lazy

use super::{Call, Entry, Fault, entry};
use crate::engine::{self, Abort, Failed};
use crate::value::{Context, Held, PromiseState, Thrown};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"evaluate", 1, evaluate)];

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) const MISSING: &str = "EMBEDDED_INVARIANT";

/// docs/spec/runtime/modules.yaml, Await
const AWAITS: &str = "Top-level awaits in source files are unsupported";

/// docs/spec/runtime/modules.yaml, Lazy, Failed; docs/spec/runtime/pack/manifest.yaml, Absent
enum Linked<'c> {
    Unlinked(Fault),
    Evaluated(Option<Held<'c>>),
}

/// docs/spec/runtime/modules.yaml, Lazy, Import, Failed, Await
fn evaluate<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let name = call.text(0)?;
    linkable(ctx)?;
    if let Some(failed) = ctx.state().failed(name.str()) {
        return Err(failed.fault(ctx));
    }
    let definition = engine::module(ctx, name.str()).ok_or(Fault::Thrown)?;
    let module = definition.value(ctx);
    let caller = ctx.state().import(ctx);
    // docs/spec/runtime/engine.yaml, Unhandled
    let linked = match ctx.resolve(&module) {
        Ok(()) => {
            let evaluated = ctx.evaluate(module.dup()).ok();
            if let Some(evaluated) = &evaluated {
                ctx.state().handled(evaluated);
            }
            Linked::Evaluated(evaluated)
        }
        Err(Thrown) => Linked::Unlinked(unlinked(ctx)),
    };
    // docs/spec/runtime/modules.yaml, Failed
    let ended = ctx.state().resume(ctx, caller);
    let settled = match linked {
        Linked::Unlinked(fault) => return Err(fault),
        Linked::Evaluated(evaluated) => {
            evaluated.map(|evaluated| (evaluated.promise_state(), evaluated.promise_result()))
        }
    };
    match (settled, ended) {
        (None, Some(failed @ (Failed::Exceeded(_) | Failed::Ended(_)))) => {
            ctx.swallow();
            Err(failing(ctx, name.str(), failed))
        }
        (None, _) => Err(Fault::Thrown),
        (Some(_), Some(failed @ (Failed::Exceeded(_) | Failed::Ended(_)))) => {
            Err(failing(ctx, name.str(), failed))
        }
        (Some((PromiseState::Unsettled, _)), _) => Err(Fault::Error(AWAITS.to_owned())),
        (Some((PromiseState::Rejected, reason)), _) => Err(ctx.throw(reason).into()),
        (Some((PromiseState::Fulfilled, _)), Some(failed)) => Err(failing(ctx, name.str(), failed)),
        (Some((PromiseState::Fulfilled, _)), None) => Ok(ctx.namespace(definition)?),
    }
}

/// docs/spec/runtime/modules.yaml, Failed
fn failing(ctx: &Context, name: &str, failed: Failed) -> Fault {
    let fault = failed.fault(ctx);
    ctx.state().fail(name, failed);
    fault
}

impl Failed {
    /// docs/spec/runtime/modules.yaml, Failed
    fn fault(&self, ctx: &Context) -> Fault {
        match self {
            Self::Exceeded(message) => Fault::Exceeded(message),
            Self::Ended(ending) => Fault::Failed(ending.clone()),
            Self::Rejected(reason) => ctx.throw(reason.dup()).into(),
        }
    }
}

/// docs/spec/runtime/pack/manifest.yaml, Absent
pub(super) fn linkable(ctx: &Context) -> Result<(), Fault> {
    match ctx.state().unlinked() {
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
    ctx.state().unlink(ending.clone());
    Fault::Failed(ending)
}
