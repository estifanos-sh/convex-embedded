//! What the shim reads of the run whose JavaScript is on the stack: its kind, which decides what
//! Convex lets it do (`fetch` and timers in an action alone); and how it ends the run past every
//! catch, as Convex's `throwUncatchableDeveloperError` ends a function.

use crate::native::{Call, Entry, Fault};
use crate::port::Kind;
use crate::sys::{self, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    Entry {
        name: c"kind",
        length: 0,
        native: kind,
    },
    Entry {
        name: c"fail",
        length: 1,
        native: fail,
    },
    Entry {
        name: c"proxy",
        length: 1,
        native: proxy,
    },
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

/// `fail(message)`: ends the run with `message` as its failure's whole text. No catch sees it:
/// the error thrown here is uncatchable, and every poll after it interrupts what still runs.
fn fail(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let message = call.text(0)?.str().to_owned();
    let ctx = call.ctx;
    let segment = &mut call.state().segment;
    if segment.failed.is_none() {
        segment.failed = Some(message);
    }
    // SAFETY: the context is live; the error thrown is the context's pending exception, which
    // this call answers by the exception marker.
    unsafe {
        sys::JS_ThrowInternalError(ctx, c"%s".as_ptr(), c"uncatchable".as_ptr());
        let thrown = sys::JS_GetException(ctx);
        sys::JS_SetUncatchableError(ctx, thrown);
        sys::JS_Throw(ctx, thrown);
    }
    Err(Fault::Pending)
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
