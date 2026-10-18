//! A function a module imports from JavaScript: wasmi calls it with the store borrowed, so the
//! call's `Caller` is the store every native reaches until it returns, and JavaScript may call
//! back into WebAssembly through it.

use std::ffi::c_int;
use std::fmt;
use std::ptr::NonNull;

use wasmi::{Caller, Val, ValType};

use crate::native::Fault;
use crate::sys::{self, JSContext, JSValue};

use super::value::element;
use super::{Host, Wasm};

/// A JavaScript exception is pending: what a host function answers wasmi when the JavaScript it
/// called threw, which unwinds the WebAssembly frames back to the native that entered them.
#[derive(Debug)]
pub(super) struct Thrown;

impl fmt::Display for Thrown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JavaScript exception")
    }
}

impl wasmi::errors::HostError for Thrown {}

/// Calls the shim's function at `index` for the module, through the shim's dispatcher.
pub(super) fn call(
    mut caller: Caller<'_, Host>,
    index: u32,
    results: &[ValType],
    params: &[Val],
    out: &mut [Val],
) -> Result<(), wasmi::Error> {
    let Host { ctx, dispatch } = *caller.data();
    let wasm = Wasm::of(ctx);
    wasm.callers.push(NonNull::from(&mut caller).cast());
    wasm.refresh(ctx);
    let answered = wasm.dispatch(ctx, dispatch, index, results, params, out);
    wasm.callers.pop();
    answered.map_err(|fault| {
        fault.throw(ctx);
        wasmi::Error::host(Thrown)
    })
}

impl Wasm {
    fn dispatch(
        &mut self,
        ctx: *mut JSContext,
        dispatch: JSValue,
        index: u32,
        results: &[ValType],
        params: &[Val],
        out: &mut [Val],
    ) -> Result<(), Fault> {
        let mut args = Vec::with_capacity(params.len());
        for param in params {
            match self.write(ctx, param) {
                Ok(value) => args.push(value),
                Err(fault) => {
                    for value in args {
                        // SAFETY: each value is a reference made above, freed once.
                        unsafe { sys::JS_FreeValue(ctx, value) };
                    }
                    return Err(fault);
                }
            }
        }
        let count = c_int::try_from(args.len()).unwrap_or(c_int::MAX);
        // SAFETY: `args` are references handed to the array, which takes them.
        let list = unsafe { sys::JS_NewArrayFrom(ctx, count, args.as_ptr()) };
        if list.is_exception() {
            return Err(Fault::Pending);
        }
        let call = [JSValue::number(f64::from(index)), list];
        // SAFETY: `dispatch` is the shim's function, live for the native that entered
        // WebAssembly; the arguments are owned here and freed after the call.
        let answer = unsafe {
            let answer = sys::JS_Call(ctx, dispatch, JSValue::UNDEFINED, 2, call.as_ptr());
            sys::JS_FreeValue(ctx, list);
            answer
        };
        if answer.is_exception() {
            return Err(Fault::Pending);
        }
        let read = (|| {
            for (at, (slot, ty)) in out.iter_mut().zip(results).enumerate() {
                let item = element(ctx, answer, u32::try_from(at).unwrap_or(u32::MAX));
                let value = self.read(ctx, item, *ty);
                // SAFETY: `item` is the reference `element` answered.
                unsafe { sys::JS_FreeValue(ctx, item) };
                *slot = value?;
            }
            Ok(())
        })();
        // SAFETY: `answer` is the call's result, owned here.
        unsafe { sys::JS_FreeValue(ctx, answer) };
        read
    }
}
