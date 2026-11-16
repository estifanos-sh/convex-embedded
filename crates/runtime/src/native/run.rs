//! What the shim reads of the run whose JavaScript is on the stack: its kind, which decides what
//! Convex lets it do (`fetch` and timers in an action alone), and whether a module's top level is
//! running (Convex's import phase, which refuses them in an action too); and how it ends the run
//! past every catch, as Convex's `throwUncatchableDeveloperError` ends a function.

use crate::engine::{Ending, state};
use crate::native::{Call, Entry, Fault, entry};
use crate::port::Kind;
use crate::sys::{self, JSContext, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"kind", 0, kind),
    entry(c"importing", 0, importing),
    entry(c"fail", 1, end),
    entry(c"proxy", 1, proxy),
];

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn kind(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let kind = match call.state().segment.kind {
        Kind::Query => "query",
        Kind::Mutation => "mutation",
        Kind::Action => "action",
    };
    Ok(call.string(kind))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn importing(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    Ok(Call::boolean_value(call.state().segment.importing))
}

/// `fail(message)`: ends the run with `message` as its failure's whole text. No catch sees it:
/// the error thrown here is uncatchable, and every poll after it interrupts what still runs.
fn end(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let message = call.text(0)?.str().to_owned();
    fail(
        call.ctx,
        Ending {
            code: None,
            message,
        },
    );
    Err(Fault::Pending)
}

/// Ends the run whose JavaScript is on `ctx`'s stack with `message`, past every catch; answers
/// the exception marker.
pub(crate) fn fail(ctx: *mut JSContext, ending: Ending) -> JSValue {
    let segment = &mut state(ctx).segment;
    if segment.failed.is_none() {
        segment.failed = Some(ending);
    }
    uncatchable(ctx)
}

/// Ends the run whose JavaScript is on `ctx`'s stack as past its budget, past every catch;
/// answers the exception marker.
pub(crate) fn exceed(ctx: *mut JSContext) -> JSValue {
    state(ctx).segment.exceeded = true;
    uncatchable(ctx)
}

fn uncatchable(ctx: *mut JSContext) -> JSValue {
    // SAFETY: the context is live; the error thrown is the context's pending exception, which
    // this call answers by the exception marker.
    unsafe {
        sys::JS_ThrowInternalError(ctx, c"%s".as_ptr(), c"uncatchable".as_ptr());
        let thrown = sys::JS_GetException(ctx);
        sys::JS_SetUncatchableError(ctx, thrown);
        sys::JS_Throw(ctx, thrown)
    }
}

/// `proxy(value)`: whether `value` is a `Proxy`, which `structuredClone` refuses as V8 does.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn proxy(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    // SAFETY: the argument is a live value of the context.
    let proxied = unsafe { sys::JS_IsProxy(call.arg(0)) };
    Ok(if proxied {
        JSValue::TRUE
    } else {
        JSValue::FALSE
    })
}
