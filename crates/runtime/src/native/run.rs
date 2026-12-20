//! docs/spec/runtime/engine.yaml, Ended; docs/spec/runtime/modules.yaml, Kind

use crate::engine::{Abort, Failed, refused, state};
use crate::native::{Call, Entry, Fault, entry};
use crate::port::{Kind, Rejected};
use crate::sys::{self, JSContext, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"kind", 0, kind),
    entry(c"importing", 0, importing),
    entry(c"fail", 1, end),
    entry(c"unsupported", 1, unsupported),
    entry(c"proxy", 1, proxy),
    entry(c"hold", 2, hold),
    entry(c"held", 1, held),
    entry(c"release", 1, release),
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

/// docs/spec/runtime/engine.yaml, Ended
fn end(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let message = call.text(0)?.str().to_owned();
    fail(
        call.ctx,
        Abort {
            code: None,
            message,
        },
    );
    Err(Fault::Thrown)
}

/// docs/spec/errors/unsupported.yaml, Syscalls; docs/spec/errors/codes.yaml, Forged
fn unsupported(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let message = call.text(0)?;
    let error = refused(
        call.ctx,
        &Rejected {
            name: Some("ConvexEmbeddedError"),
            code: Some("EMBEDDED_UNSUPPORTED"),
            refusal: None,
            message: message.str(),
            data: None,
        },
    );
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_Throw(call.ctx, error) };
    Err(Fault::Thrown)
}

/// docs/spec/runtime/shim.yaml, Timed
fn hold(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let id = call.number(0)?;
    let (ctx, task) = (call.ctx, call.arg(1));
    call.state().hold(ctx, id, task);
    Ok(JSValue::UNDEFINED)
}

/// docs/spec/runtime/shim.yaml, Timed
fn held(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let id = call.number(0)?;
    let ctx = call.ctx;
    Ok(call.state().held(ctx, id))
}

/// docs/spec/runtime/shim.yaml, Timed
fn release(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let id = call.number(0)?;
    let ctx = call.ctx;
    call.state().release(ctx, id);
    Ok(JSValue::UNDEFINED)
}

/// docs/spec/runtime/engine.yaml, Ended
pub(crate) fn fail(ctx: *mut JSContext, ending: Abort) -> JSValue {
    state(ctx).segment.end(Failed::Ended(ending));
    uncatchable(ctx)
}

/// docs/spec/runtime/engine.yaml, Ended
pub(crate) fn exceed(ctx: *mut JSContext, message: &'static str) -> JSValue {
    state(ctx).segment.end(Failed::Exceeded(message));
    uncatchable(ctx)
}

fn uncatchable(ctx: *mut JSContext) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        sys::JS_ThrowInternalError(ctx, c"%s".as_ptr(), c"uncatchable".as_ptr());
        let thrown = sys::JS_GetException(ctx);
        sys::JS_SetUncatchableError(ctx, thrown);
        sys::JS_Throw(ctx, thrown)
    }
}

/// docs/spec/runtime/globals.yaml, Clone
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn proxy(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let proxied = unsafe { sys::JS_IsProxy(call.arg(0)) };
    Ok(if proxied {
        JSValue::TRUE
    } else {
        JSValue::FALSE
    })
}
