//! docs/spec/runtime/engine.yaml, Natives

use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr;

use icu::Icu;
use value::Value;

use crate::engine::{Abort, State, state};
use crate::sys::{self, JSContext, JSValue};
use crate::walk::Encoder;

/// docs/spec/runtime/engine.yaml, Natives
#[derive(Debug)]
pub(crate) enum Fault {
    Type(String),
    Range(String),
    Syntax(String),
    Error(String),
    /// docs/spec/runtime/engine.yaml, Natives
    Dom(&'static str, String),
    /// docs/spec/runtime/engine.yaml, Natives
    Thrown,
    /// docs/spec/runtime/engine.yaml, Natives, Ended
    Failed(Abort),
    /// docs/spec/runtime/engine.yaml, Natives, Ended
    Exceeded(&'static str),
}

impl Fault {
    /// docs/spec/runtime/engine.yaml, Natives, Ended
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn device(code: &'static str, message: String) -> Self {
        Self::Failed(Abort {
            code: Some(code),
            message,
        })
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn kind(message: &str) -> Self {
        Self::Type(message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn range(message: &str) -> Self {
        Self::Range(message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn dom(name: &'static str, message: &str) -> Self {
        Self::Dom(name, message.to_owned())
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn throw(self, ctx: *mut JSContext) -> JSValue {
        let text = |message: String| {
            CString::new(message).unwrap_or_else(|_| CString::from(c"an error with a NUL byte"))
        };
        let format = c"%s".as_ptr();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            match self {
                Self::Type(message) => sys::JS_ThrowTypeError(ctx, format, text(message).as_ptr()),
                Self::Range(message) => {
                    sys::JS_ThrowRangeError(ctx, format, text(message).as_ptr())
                }
                Self::Syntax(message) => {
                    sys::JS_ThrowSyntaxError(ctx, format, text(message).as_ptr())
                }
                Self::Error(message) => {
                    sys::JS_ThrowPlainError(ctx, format, text(message).as_ptr())
                }
                Self::Dom(name, message) => {
                    let name = text(name.to_owned());
                    sys::JS_ThrowDOMException(ctx, name.as_ptr(), format, text(message).as_ptr())
                }
                Self::Thrown => JSValue::EXCEPTION,
                Self::Failed(ending) => run::fail(ctx, ending),
                Self::Exceeded(message) => run::exceed(ctx, message),
            }
        }
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) type Native = fn(&mut Call<'_>) -> Result<JSValue, Fault>;

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Entry {
    pub(crate) name: &'static CStr,
    pub(crate) length: c_int,
    pub(crate) native: Native,
}

pub(crate) const fn entry(name: &'static CStr, length: c_int, native: Native) -> Entry {
    Entry {
        name,
        length,
        native,
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Module {
    pub(crate) name: &'static CStr,
    pub(crate) entries: &'static [Entry],
}

mod class;
mod clock;
pub(crate) mod context;
mod crypto;
mod intl;
mod module;
mod random;
mod run;
mod shim;
mod text;
mod url;

/// docs/spec/runtime/engine.yaml, Natives
const MODULES: &[Module] = &[
    Module {
        name: c"clock",
        entries: clock::ENTRIES,
    },
    Module {
        name: c"random",
        entries: random::ENTRIES,
    },
    Module {
        name: c"run",
        entries: run::ENTRIES,
    },
    Module {
        name: c"context",
        entries: context::ENTRIES,
    },
    Module {
        name: c"text",
        entries: text::ENTRIES,
    },
    Module {
        name: c"url",
        entries: url::ENTRIES,
    },
    Module {
        name: c"crypto",
        entries: crypto::ENTRIES,
    },
    Module {
        name: c"intl",
        entries: intl::ENTRIES,
    },
    Module {
        name: c"shim",
        entries: shim::ENTRIES,
    },
    Module {
        name: c"module",
        entries: module::ENTRIES,
    },
];

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Natives {
    pub(crate) text: text::State,
    pub(crate) intl: Icu,
    pub(crate) temporal: intl::TemporalState,
    pub(crate) shim: shim::State,
}

impl Natives {
    /// docs/spec/runtime/engine.yaml, Natives; docs/spec/runtime/intl.yaml, Untouched
    pub(crate) fn open(entries: Box<dyn ::pack::Pack>, chunks: Box<dyn ::pack::Pack>) -> Self {
        Self {
            text: text::State::default(),
            intl: Icu::open(entries),
            temporal: intl::TemporalState::default(),
            shim: shim::State::open(chunks),
        }
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) struct Call<'a> {
    pub(crate) ctx: *mut JSContext,
    args: &'a [JSValue],
}

impl<'a> Call<'a> {
    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn state(&mut self) -> &mut State {
        state(self.ctx)
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn arg(&self, at: usize) -> JSValue {
        self.args.get(at).copied().unwrap_or(JSValue::UNDEFINED)
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn text(&self, at: usize) -> Result<Text, Fault> {
        let value = self.arg(at);
        if !value.is_string() {
            return Err(Fault::kind("a native takes a string argument"));
        }
        let text = Text::of(self.ctx, value);
        if text.ptr.is_null() {
            return Err(Fault::Thrown);
        }
        Ok(text)
    }

    pub(crate) fn number(&self, at: usize) -> Result<f64, Fault> {
        let mut out = 0.0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_ToFloat64(self.ctx, &raw mut out, self.arg(at)) } < 0 {
            return Err(Fault::Thrown);
        }
        Ok(out)
    }

    pub(crate) fn boolean(&self, at: usize) -> bool {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ToBool(self.ctx, self.arg(at)) > 0 }
    }

    /// docs/spec/runtime/engine.yaml, Natives, Freed
    pub(crate) fn bytes(&self, at: usize) -> Result<&'a [u8], Fault> {
        let value = self.arg(at);
        let ctx = self.ctx;
        let mut len = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            if sys::JS_IsArrayBuffer(value) {
                let data = sys::JS_GetArrayBuffer(ctx, &raw mut len, value);
                return Ok(slice(data, len));
            }
            if sys::JS_GetTypedArrayType(value) < 0 {
                return Err(Fault::kind(
                    "a native takes an ArrayBuffer or a typed array",
                ));
            }
            let (mut offset, mut length, mut width) = (0, 0, 0);
            let buffer = sys::JS_GetTypedArrayBuffer(
                ctx,
                value,
                &raw mut offset,
                &raw mut length,
                &raw mut width,
            );
            if buffer.is_exception() {
                return Err(Fault::Thrown);
            }
            let data = sys::JS_GetArrayBuffer(ctx, &raw mut len, buffer);
            sys::JS_FreeValue(ctx, buffer);
            if data.is_null() || offset + length > len {
                return Ok(&[]);
            }
            Ok(slice(data.add(offset), length))
        }
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn value(&self, at: usize) -> Result<Value, Fault> {
        let held = state(self.ctx);
        let realm = held.realm(self.ctx);
        let mut encoder = Encoder::default();
        encoder
            .encode(realm, self.arg(at))
            .map_err(|unencodable| Fault::kind(unencodable.message()))?;
        Value::decode(&encoder.out).map_err(|_| Fault::kind("a value the engine cannot read"))
    }

    pub(crate) fn string(&self, text: &str) -> JSValue {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_NewStringLen(self.ctx, text.as_ptr().cast(), text.len()) }
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn buffer(&self, bytes: &[u8]) -> JSValue {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_NewArrayBufferCopy(self.ctx, bytes.as_ptr(), bytes.len()) }
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn uint8(&self, bytes: &[u8]) -> JSValue {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_NewUint8ArrayCopy(self.ctx, bytes.as_ptr(), bytes.len()) }
    }

    pub(crate) fn boolean_value(value: bool) -> JSValue {
        if value { JSValue::TRUE } else { JSValue::FALSE }
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn array(&self, items: &[JSValue]) -> JSValue {
        let Ok(count) = c_int::try_from(items.len()) else {
            return JSValue::EXCEPTION;
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_NewArrayFrom(self.ctx, count, items.as_ptr()) }
    }

    /// docs/spec/runtime/engine.yaml, Natives
    pub(crate) fn set(&self, object: JSValue, name: &CStr, value: JSValue) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_DefinePropertyValueStr(
                self.ctx,
                object,
                name.as_ptr(),
                value,
                sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
            );
        }
    }

    pub(crate) fn object(&self) -> JSValue {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_NewObject(self.ctx) }
    }
}

/// # Safety
/// docs/spec/runtime/engine.yaml, Freed
unsafe fn slice<'a>(data: *const u8, len: usize) -> &'a [u8] {
    if data.is_null() {
        return &[];
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { std::slice::from_raw_parts(data, len) }
}

/// docs/spec/runtime/engine.yaml, Natives, Freed
pub(crate) struct Text {
    ctx: *mut JSContext,
    ptr: *const c_char,
    len: usize,
}

impl Text {
    pub(crate) fn of(ctx: *mut JSContext, value: JSValue) -> Self {
        let mut len = 0;
        let ptr = if value.is_undefined() {
            ptr::null()
        } else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_ToCStringLen2(ctx, &raw mut len, value, false) }
        };
        if ptr.is_null() && !value.is_undefined() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
        }
        Self { ctx, ptr, len }
    }

    pub(crate) fn empty(ctx: *mut JSContext) -> Self {
        Self {
            ctx,
            ptr: ptr::null(),
            len: 0,
        }
    }

    pub(crate) fn str(&self) -> &str {
        if self.ptr.is_null() {
            return "";
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) };
        std::str::from_utf8(bytes).unwrap_or_default()
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeCString(self.ctx, self.ptr) };
        }
    }
}

/// docs/spec/runtime/engine.yaml, Natives
pub(crate) fn install(ctx: *mut JSContext, global: JSValue) {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let natives = sys::JS_NewObject(ctx);
        for (at, module) in MODULES.iter().enumerate() {
            let object = sys::JS_NewObject(ctx);
            for (index, entry) in module.entries.iter().enumerate() {
                // docs/spec/runtime/engine.yaml, Natives
                let magic = c_int::try_from((at << 8) | index).unwrap_or(c_int::MAX);
                let function = sys::JS_NewCFunction2(
                    ctx,
                    // SAFETY: docs/spec/runtime/engine.yaml, Natives
                    std::mem::transmute::<sys::JSCFunctionMagic, sys::JSCFunction>(dispatch),
                    entry.name.as_ptr(),
                    entry.length,
                    sys::JS_CFUNC_GENERIC_MAGIC,
                    magic,
                );
                sys::JS_DefinePropertyValueStr(
                    ctx,
                    object,
                    entry.name.as_ptr(),
                    function,
                    sys::JS_PROP_CONFIGURABLE_WRITABLE,
                );
            }
            sys::JS_DefinePropertyValueStr(
                ctx,
                natives,
                module.name.as_ptr(),
                object,
                sys::JS_PROP_CONFIGURABLE_WRITABLE,
            );
        }
        sys::JS_DefinePropertyValueStr(
            ctx,
            global,
            c"__native".as_ptr(),
            natives,
            sys::JS_PROP_CONFIGURABLE_WRITABLE,
        );
    }
}

unsafe extern "C" fn dispatch(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
    magic: c_int,
) -> JSValue {
    let magic = usize::try_from(magic).unwrap_or(usize::MAX);
    let Some(entry) = MODULES
        .get(magic >> 8)
        .and_then(|module| module.entries.get(magic & 0xff))
    else {
        return Fault::kind("no such native").throw(ctx);
    };
    let count = usize::try_from(count).unwrap_or(0);
    let args = if values.is_null() || count == 0 {
        &[][..]
    } else {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { std::slice::from_raw_parts(values.cast_const(), count) }
    };
    let mut call = Call { ctx, args };
    match (entry.native)(&mut call) {
        Ok(value) => value,
        Err(fault) => fault.throw(ctx),
    }
}
