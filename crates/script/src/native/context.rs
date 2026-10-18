//! The continuation data `AsyncLocalStorage` reads and writes: the context's slot that a promise
//! job captures when it is made and runs under, as V8's continuation-preserved embedder data,
//! which Convex's runtime builds `AsyncLocalStorage` on (`udf-runtime/src/04_async_hooks.ts`).

use crate::native::{Call, Entry, Fault};
use crate::sys::{self, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    Entry {
        name: c"get",
        length: 0,
        native: get,
    },
    Entry {
        name: c"set",
        length: 1,
        native: set,
    },
];

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn get(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    // SAFETY: the context is live; the slot's value comes back as a new reference, which the
    // call answers.
    Ok(unsafe { sys::JS_GetContinuationData(call.ctx) })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn set(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    // SAFETY: the context is live and the argument a value borrowed for the call, which the slot
    // takes its own reference to.
    unsafe { sys::JS_SetContinuationData(call.ctx, call.arg(0)) };
    Ok(JSValue::UNDEFINED)
}
