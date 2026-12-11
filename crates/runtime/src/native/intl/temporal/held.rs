//! docs/spec/runtime/engine.yaml, Held; docs/spec/runtime/globals.yaml, Temporal

use std::ffi::c_void;
use std::ptr;

use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    ZonedDateTime,
};

use crate::native::{Call, Fault};
use crate::sys::{self, JSClassDef, JSClassID, JSRuntime, JSValue};

/// docs/spec/runtime/engine.yaml, Held
pub(crate) enum Held {
    Instant(Instant),
    Zoned(ZonedDateTime),
    Date(PlainDate),
    Time(PlainTime),
    DateTime(PlainDateTime),
    YearMonth(PlainYearMonth),
    MonthDay(PlainMonthDay),
    Duration(Duration),
}

/// docs/spec/runtime/engine.yaml, Held
pub(crate) fn wrap(call: &mut Call<'_>, value: Held) -> Result<JSValue, Fault> {
    let class = class(call)?;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let object = unsafe { sys::JS_NewObjectClass(call.ctx, class) };
    if object.is_exception() {
        return Err(Fault::Thrown);
    }
    let held = Box::into_raw(Box::new(value));
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    unsafe { sys::JS_SetOpaque(object, held.cast::<c_void>()) };
    Ok(object)
}

/// docs/spec/runtime/engine.yaml, Held
pub(crate) fn held<'a>(call: &mut Call<'a>, at: usize) -> Result<&'a Held, Fault> {
    let class = class(call)?;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let opaque = unsafe { sys::JS_GetOpaque(call.arg(at), class) };
    if opaque.is_null() {
        return Err(Fault::kind("not a Temporal value"));
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    Ok(unsafe { &*opaque.cast::<Held>() })
}

/// docs/spec/runtime/engine.yaml, Held
fn class(call: &mut Call<'_>) -> Result<JSClassID, Fault> {
    let ctx = call.ctx;
    let state = &mut call.state().natives.temporal;
    if state.class != 0 {
        return Ok(state.class);
    }
    let definition = JSClassDef {
        class_name: c"TemporalValue".as_ptr(),
        finalizer: Some(finalize),
        gc_mark: ptr::null(),
        call: ptr::null(),
        exotic: ptr::null(),
    };
    let mut class = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let registered = unsafe {
        let runtime = sys::JS_GetRuntime(ctx);
        sys::JS_NewClassID(runtime, &raw mut class);
        sys::JS_NewClass(runtime, class, &raw const definition)
    };
    if registered != 0 {
        return Err(unregistered());
    }
    state.class = class;
    Ok(class)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unregistered() -> Fault {
    Fault::Error("the engine could not register the Temporal value class".to_owned())
}

unsafe extern "C" fn finalize(_: *mut JSRuntime, value: JSValue) {
    let mut class = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    unsafe {
        let held = sys::JS_GetAnyOpaque(value, &raw mut class);
        if !held.is_null() {
            drop(Box::from_raw(held.cast::<Held>()));
        }
    }
}
