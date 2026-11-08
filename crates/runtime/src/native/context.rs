//! The continuation data `AsyncLocalStorage` reads and writes: the context's slot that a promise
//! job captures when it is made and runs under, as V8's continuation-preserved embedder data,
//! which Convex's runtime builds `AsyncLocalStorage` on (`udf-runtime/src/04_async_hooks.ts`).
//! The slot is `undefined` or `[stores, generator]` (docs/spec/mutations/nested.yaml, Random).

use crate::native::{entry, Call, Entry, Fault};
use crate::sys::{self, JSContext, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"get", 0, get), entry(c"set", 1, set)];

/// The slot's part `at`, a new reference: `undefined` when the slot holds none.
pub(crate) fn part(ctx: *mut JSContext, at: u32) -> JSValue {
    // SAFETY: the context is live; the slot's value is a new reference, freed here, and its part
    // a new reference the caller owns.
    unsafe {
        let slot = sys::JS_GetContinuationData(ctx);
        let part = if sys::JS_IsArray(slot) {
            sys::JS_GetPropertyUint32(ctx, slot, at)
        } else {
            JSValue::UNDEFINED
        };
        sys::JS_FreeValue(ctx, slot);
        part
    }
}

/// Holds `stores` and `generator`, both borrowed, for the code on the stack and every job it makes.
pub(crate) fn hold(ctx: *mut JSContext, stores: JSValue, generator: JSValue) {
    // SAFETY: the context is live; the array takes the two new references, and the slot its own
    // reference to the array, which is freed here.
    unsafe {
        if stores.is_undefined() && generator.is_undefined() {
            sys::JS_SetContinuationData(ctx, JSValue::UNDEFINED);
            return;
        }
        let parts = [
            sys::JS_DupValue(ctx, stores),
            sys::JS_DupValue(ctx, generator),
        ];
        let slot = sys::JS_NewArrayFrom(ctx, 2, parts.as_ptr());
        sys::JS_SetContinuationData(ctx, slot);
        sys::JS_FreeValue(ctx, slot);
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn get(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    Ok(part(call.ctx, 0))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn set(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let generator = part(call.ctx, 1);
    hold(call.ctx, call.arg(0), generator);
    // SAFETY: `generator` is the new reference `part` answered.
    unsafe { sys::JS_FreeValue(call.ctx, generator) };
    Ok(JSValue::UNDEFINED)
}
