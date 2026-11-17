//! The engine objects that own a `temporal_rs` value for the shim's `Temporal` objects, as V8
//! keeps each object's Rust value in a `Managed` slot.

use std::ffi::c_void;
use std::ptr;

use temporal_rs::{
    Duration, Instant, PlainDate, PlainDateTime, PlainMonthDay, PlainTime, PlainYearMonth,
    ZonedDateTime,
};

use crate::native::{Call, Fault};
use crate::sys::{self, JSClassDef, JSClassID, JSRuntime, JSValue};

/// A `Temporal` object's value.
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

/// `value` in a new engine object of the class, which owns it until it is collected.
pub(crate) fn wrap(call: &mut Call<'_>, value: Held) -> Result<JSValue, Fault> {
    let class = class(call)?;
    // SAFETY: the context is live and the class is registered with its runtime.
    let object = unsafe { sys::JS_NewObjectClass(call.ctx, class) };
    if object.is_exception() {
        return Err(Fault::Pending);
    }
    let held = Box::into_raw(Box::new(value));
    // SAFETY: `object` is a new object of the class, whose finalizer takes `held` back.
    unsafe { sys::JS_SetOpaque(object, held.cast::<c_void>()) };
    Ok(object)
}

/// The value the argument at `at` owns.
pub(crate) fn held<'a>(call: &mut Call<'a>, at: usize) -> Result<&'a Held, Fault> {
    let class = class(call)?;
    // SAFETY: the argument is a live value; QuickJS answers the opaque only for an object of
    // the class.
    let opaque = unsafe { sys::JS_GetOpaque(call.arg(at), class) };
    if opaque.is_null() {
        return Err(Fault::kind("not a Temporal value"));
    }
    // SAFETY: the opaque is the `Held` `wrap` boxed, alive while its object is, which the call
    // holds as an argument for the call's life; nothing mutates it.
    Ok(unsafe { &*opaque.cast::<Held>() })
}

/// The class of the objects that own a value, registered once for the engine.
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
    // SAFETY: the context is live; QuickJS copies the definition's fields into its runtime.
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
    // SAFETY: QuickJS finalizes an object of the class once, its opaque the `Held` `wrap`
    // boxed, or null if it was never set.
    unsafe {
        let held = sys::JS_GetAnyOpaque(value, &raw mut class);
        if !held.is_null() {
            drop(Box::from_raw(held.cast::<Held>()));
        }
    }
}
