//! docs/spec/runtime/engine.yaml, Held

use std::ffi::{CStr, c_void};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};

use crate::native::Fault;
use crate::sys::{self, JSClassDef, JSClassFinalizer, JSClassID, JSContext, JSRuntime, JSValue};

/// docs/spec/runtime/engine.yaml, Held
pub(crate) struct Class<T> {
    id: Option<JSClassID>,
    held: PhantomData<fn(T) -> T>,
}

impl<T> Default for Class<T> {
    fn default() -> Self {
        Self {
            id: None,
            held: PhantomData,
        }
    }
}

impl<T> Class<T> {
    /// docs/spec/runtime/engine.yaml, Held
    pub(crate) fn wrap(
        &mut self,
        ctx: *mut JSContext,
        name: &'static CStr,
        value: T,
    ) -> Result<JSValue, Fault> {
        let object = object(&mut self.id, ctx, name, finalize::<T>)?;
        let held = Box::into_raw(Box::new(value));
        // SAFETY: docs/spec/runtime/engine.yaml, Held
        unsafe { sys::JS_SetOpaque(object, held.cast::<c_void>()) };
        Ok(object)
    }

    /// docs/spec/runtime/engine.yaml, Held
    pub(crate) fn held(&self, object: JSValue) -> Option<NonNull<T>> {
        let id = self.id?;
        // SAFETY: docs/spec/runtime/engine.yaml, Held
        let opaque = unsafe { sys::JS_GetOpaque(object, id) };
        NonNull::new(opaque.cast::<T>())
    }
}

#[inline(never)]
fn object(
    id: &mut Option<JSClassID>,
    ctx: *mut JSContext,
    name: &'static CStr,
    finalizer: JSClassFinalizer,
) -> Result<JSValue, Fault> {
    let class = if let Some(class) = *id {
        class
    } else {
        let definition = JSClassDef {
            class_name: name.as_ptr(),
            finalizer: Some(finalizer),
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
            return Err(unregistered(name));
        }
        *id = Some(class);
        class
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    let object = unsafe { sys::JS_NewObjectClass(ctx, class) };
    if object.is_exception() {
        return Err(Fault::Thrown);
    }
    Ok(object)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unregistered(name: &CStr) -> Fault {
    Fault::Error(format!(
        "the engine could not register the {} class",
        name.to_string_lossy()
    ))
}

unsafe extern "C" fn finalize<T>(_: *mut JSRuntime, value: JSValue) {
    let mut class = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Held
    unsafe {
        let held = sys::JS_GetAnyOpaque(value, &raw mut class);
        if !held.is_null() {
            drop(Box::from_raw(held.cast::<T>()));
        }
    }
}
