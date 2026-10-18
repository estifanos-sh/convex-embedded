//! WebAssembly values across the boundary with the shim, which has already converted each to
//! the primitive its type takes (`ToWebAssemblyValue` in the JS API): an `i32`, `f32` or `f64` a
//! number, an `i64` a bigint, a `funcref` a function's handle and an `externref` the index of the
//! shim's value, either reference `null` when null.

use std::ffi::CStr;

use wasmi::{ExternRef, Func, Nullable, Ref, RefType, Val, ValType, F32, F64};

use crate::native::{Call, Fault, Text};
use crate::sys::{self, JSContext, JSValue};

use super::Wasm;

/// A value type's name, as the shim and V8's messages spell it.
pub(super) fn name(ty: ValType) -> &'static CStr {
    match ty {
        ValType::I32 => c"i32",
        ValType::I64 => c"i64",
        ValType::F32 => c"f32",
        ValType::F64 => c"f64",
        ValType::V128 => c"v128",
        ValType::FuncRef => c"funcref",
        ValType::ExternRef => c"externref",
    }
}

/// The value type the shim names, `anyfunc` being V8's older name for `funcref`.
pub(super) fn decode(name: &str) -> Option<ValType> {
    Some(match name {
        "i32" => ValType::I32,
        "i64" => ValType::I64,
        "f32" => ValType::F32,
        "f64" => ValType::F64,
        "v128" => ValType::V128,
        "funcref" | "anyfunc" => ValType::FuncRef,
        "externref" => ValType::ExternRef,
        _ => return None,
    })
}

/// The array of value types the shim passes as names.
pub(super) fn types(ctx: *mut JSContext, list: JSValue) -> Result<Vec<ValType>, Fault> {
    let mut out = Vec::new();
    for at in 0..length(ctx, list)? {
        let item = element(ctx, list, at);
        let text = Text::of(ctx, item);
        let ty = decode(text.str());
        drop(text);
        // SAFETY: `item` is the reference `element` answered.
        unsafe { sys::JS_FreeValue(ctx, item) };
        out.push(ty.ok_or_else(|| Fault::kind("a value type the engine does not know"))?);
    }
    Ok(out)
}

/// The names of `types`, as a new array.
pub(super) fn names(call: &Call<'_>, types: &[ValType]) -> JSValue {
    let items: Vec<JSValue> = types
        .iter()
        .map(|ty| call.string(name(*ty).to_str().unwrap_or_default()))
        .collect();
    call.array(&items)
}

/// An array's length.
pub(super) fn length(ctx: *mut JSContext, list: JSValue) -> Result<u32, Fault> {
    let mut out = 0;
    // SAFETY: `list` is a live value of the context.
    if unsafe { sys::JS_GetLength(ctx, list, &raw mut out) } < 0 {
        return Err(Fault::Pending);
    }
    u32::try_from(out).map_err(|_| Fault::range("an array longer than the engine reads"))
}

/// `list[at]`, a reference the caller frees.
pub(super) fn element(ctx: *mut JSContext, list: JSValue, at: u32) -> JSValue {
    // SAFETY: `list` is a live value of the context.
    unsafe { sys::JS_GetPropertyUint32(ctx, list, at) }
}

impl Wasm {
    /// The value of type `ty` the shim's `value` stands for.
    pub(super) fn read(
        &mut self,
        ctx: *mut JSContext,
        value: JSValue,
        ty: ValType,
    ) -> Result<Val, Fault> {
        Ok(match ty {
            ValType::I32 => {
                let mut out = 0;
                // SAFETY: `value` is a live value of the context.
                if unsafe { sys::JS_ToInt32(ctx, &raw mut out, value) } < 0 {
                    return Err(Fault::Pending);
                }
                Val::I32(out)
            }
            ValType::I64 => {
                let mut out = 0;
                // SAFETY: `value` is a live value of the context.
                if unsafe { sys::JS_ToBigInt64(ctx, &raw mut out, value) } < 0 {
                    return Err(Fault::Pending);
                }
                Val::I64(out)
            }
            ValType::F32 => {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "an f32 value is the nearest f32, as `Math.fround` rounds"
                )]
                let narrow = number(ctx, value)? as f32;
                Val::F32(F32::from(narrow))
            }
            ValType::F64 => Val::F64(F64::from(number(ctx, value)?)),
            ValType::V128 => return Err(Fault::kind(INCOMPATIBLE)),
            ValType::FuncRef => Val::FuncRef(match nullable(ctx, value)? {
                None => Nullable::Null,
                Some(handle) => Nullable::Val(self.funcs.get(handle).ok_or_else(missing)?),
            }),
            ValType::ExternRef => Val::ExternRef(match nullable(ctx, value)? {
                None => Nullable::Null,
                Some(index) => Nullable::Val(self.external(index)),
            }),
        })
    }

    /// `val` as the shim reads it back.
    pub(super) fn write(&mut self, ctx: *mut JSContext, val: &Val) -> Result<JSValue, Fault> {
        Ok(match val {
            Val::I32(value) => JSValue::number(f64::from(*value)),
            // SAFETY: the context is live.
            Val::I64(value) => unsafe { sys::JS_NewBigInt64(ctx, *value) },
            Val::F32(value) => JSValue::number(f64::from(f32::from(*value))),
            Val::F64(value) => JSValue::number(f64::from(*value)),
            Val::V128(_) => return Err(Fault::kind(INCOMPATIBLE)),
            Val::FuncRef(func) => match func.val() {
                None => JSValue::NULL,
                Some(func) => JSValue::number(f64::from(self.func(*func))),
            },
            Val::ExternRef(external) => match external.val() {
                None => JSValue::NULL,
                Some(external) => {
                    let store = self.store();
                    let index = external
                        .data(&store)
                        .downcast_ref::<u32>()
                        .copied()
                        .ok_or_else(missing)?;
                    JSValue::number(f64::from(index))
                }
            },
        })
    }

    /// A reference value as the shim reads it back.
    pub(super) fn reference(
        &mut self,
        ctx: *mut JSContext,
        value: Option<Ref>,
    ) -> Result<JSValue, Fault> {
        match value {
            None | Some(Ref::Func(Nullable::Null) | Ref::Extern(Nullable::Null)) => {
                Ok(JSValue::NULL)
            }
            Some(Ref::Func(func)) => self.write(ctx, &Val::FuncRef(func)),
            Some(Ref::Extern(external)) => self.write(ctx, &Val::ExternRef(external)),
        }
    }

    /// The reference of type `ty` the shim's `value` stands for.
    pub(super) fn referent(
        &mut self,
        ctx: *mut JSContext,
        value: JSValue,
        ty: RefType,
    ) -> Result<Ref, Fault> {
        Ok(match self.read(ctx, value, ValType::from(ty))? {
            Val::FuncRef(func) => Ref::Func(func),
            Val::ExternRef(external) => Ref::Extern(external),
            _ => return Err(missing()),
        })
    }

    /// The `externref` of the shim's value at `index`, made once.
    fn external(&mut self, index: u32) -> ExternRef {
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        while self.externs.len() <= at {
            let next = u32::try_from(self.externs.len()).unwrap_or(u32::MAX);
            let made = ExternRef::new(self.context(), next);
            self.externs.push(made);
        }
        self.externs[at]
    }
}

/// V8's text for a value no JavaScript value stands for (`v128`).
pub(super) const INCOMPATIBLE: &str = "type incompatibility when transforming from/to JS";

/// A handle or an index the shim passes, `None` for `null`.
fn nullable(ctx: *mut JSContext, value: JSValue) -> Result<Option<u32>, Fault> {
    if value.tag() == sys::JS_TAG_NULL {
        return Ok(None);
    }
    handle(ctx, value).map(Some)
}

/// A handle or an index the shim passes.
pub(super) fn handle(ctx: *mut JSContext, value: JSValue) -> Result<u32, Fault> {
    let handle = number(ctx, value)?;
    if !(0.0..=f64::from(u32::MAX)).contains(&handle) {
        return Err(missing());
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the number was checked to be a u32 above"
    )]
    Ok(handle as u32)
}

fn number(ctx: *mut JSContext, value: JSValue) -> Result<f64, Fault> {
    let mut out = 0.0;
    // SAFETY: `value` is a live value of the context.
    if unsafe { sys::JS_ToFloat64(ctx, &raw mut out, value) } < 0 {
        return Err(Fault::Pending);
    }
    Ok(out)
}

#[cold]
#[inline(never)]
pub(super) fn missing() -> Fault {
    Fault::kind("a WebAssembly object the engine does not hold")
}

/// A function handle the shim passes a native.
pub(super) fn func(wasm: &Wasm, call: &Call<'_>, at: usize) -> Result<(u32, Func), Fault> {
    let handle = index(call, at)?;
    Ok((handle, wasm.funcs.get(handle).ok_or_else(missing)?))
}

/// A handle argument.
pub(super) fn index(call: &Call<'_>, at: usize) -> Result<u32, Fault> {
    let value = call.number(at)?;
    if !(0.0..=f64::from(u32::MAX)).contains(&value) {
        return Err(missing());
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the number was checked to be a u32 above"
    )]
    Ok(value as u32)
}
