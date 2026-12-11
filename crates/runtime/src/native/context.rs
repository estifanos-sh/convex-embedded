//! docs/spec/runtime/engine.yaml, Continued

use crate::native::{Call, Entry, Fault, entry};
use crate::sys::{self, JSContext, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"get", 0, get), entry(c"set", 1, set)];

/// docs/spec/runtime/engine.yaml, Continued
pub(crate) fn part(ctx: *mut JSContext, at: u32) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Continued, Freed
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

/// docs/spec/runtime/engine.yaml, Continued
pub(crate) fn hold(ctx: *mut JSContext, stores: JSValue, generator: JSValue) {
    // SAFETY: docs/spec/runtime/engine.yaml, Continued, Freed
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
    // SAFETY: docs/spec/runtime/engine.yaml, Continued, Freed
    unsafe { sys::JS_FreeValue(call.ctx, generator) };
    Ok(JSValue::UNDEFINED)
}
