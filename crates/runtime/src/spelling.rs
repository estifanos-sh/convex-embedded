//! docs/spec/runtime/engine.yaml, Returned

use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::ptr;

use crate::native::Text;
use crate::sys::{self, JSAtom, JSClassID, JSContext, JSValue};

/// docs/spec/runtime/engine.yaml, Encoded, Returned
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unproxied(ctx: *mut JSContext, value: JSValue) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let mut at = unsafe { sys::JS_DupValue(ctx, value) };
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    while unsafe { sys::JS_IsProxy(at) } {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let target = unsafe { sys::JS_GetProxyTarget(ctx, at) };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, at) };
        at = target;
    }
    at
}

/// docs/spec/runtime/engine.yaml, Returned
const NAMES: [&str; 12] = [
    "Uint8ClampedArray",
    "Int8Array",
    "Uint8Array",
    "Int16Array",
    "Uint16Array",
    "Int32Array",
    "Uint32Array",
    "BigInt64Array",
    "BigUint64Array",
    "Float16Array",
    "Float32Array",
    "Float64Array",
];

/// docs/spec/runtime/engine.yaml, Returned
pub(crate) struct Speller {
    object_text: JSValue,
    error_text: JSValue,
    function_text: JSValue,
    error_prototype: JSValue,
    tag: JSAtom,
    wrappers: [(JSClassID, &'static str); 5],
}

/// docs/spec/runtime/engine.yaml, Returned
pub(crate) struct Extracted {
    pub(crate) name: String,
    pub(crate) message: JSValue,
    pub(crate) text: String,
    pub(crate) stack: String,
    pub(crate) data: JSValue,
}

impl Extracted {
    /// docs/spec/runtime/engine.yaml, Freed
    pub(crate) fn free(&self, ctx: *mut JSContext) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_FreeValue(ctx, self.message);
            sys::JS_FreeValue(ctx, self.data);
        }
    }
}

impl Default for Speller {
    fn default() -> Self {
        Self {
            object_text: JSValue::UNDEFINED,
            error_text: JSValue::UNDEFINED,
            function_text: JSValue::UNDEFINED,
            error_prototype: JSValue::UNDEFINED,
            tag: 0,
            wrappers: [(0, ""); 5],
        }
    }
}

impl Speller {
    /// docs/spec/runtime/engine.yaml, Returned
    pub(crate) fn open(ctx: *mut JSContext, global: JSValue) -> Self {
        let text = |name: &CStr| {
            let constructor = get(ctx, global, name);
            let prototype = get(ctx, constructor, c"prototype");
            let text = get(ctx, prototype, c"toString");
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, prototype);
                sys::JS_FreeValue(ctx, constructor);
            }
            text
        };
        let symbol = get(ctx, global, c"Symbol");
        let tagged = get(ctx, symbol, c"toStringTag");
        let error = get(ctx, global, c"Error");
        let error_prototype = get(ctx, error, c"prototype");
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let tag = unsafe {
            let tag = sys::JS_ValueToAtom(ctx, tagged);
            sys::JS_FreeValue(ctx, error);
            sys::JS_FreeValue(ctx, tagged);
            sys::JS_FreeValue(ctx, symbol);
            tag
        };
        let class = |primitive: JSValue, name: &'static str| {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                let wrapped = sys::JS_ToObject(ctx, primitive);
                let class = sys::JS_GetClassID(wrapped);
                sys::JS_FreeValue(ctx, wrapped);
                sys::JS_FreeValue(ctx, primitive);
                (class, name)
            }
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let (string, bigint, marker) = unsafe {
            (
                sys::JS_NewStringLen(ctx, c"".as_ptr(), 0),
                sys::JS_NewBigInt64(ctx, 0),
                sys::JS_NewSymbol(ctx, c"".as_ptr(), false),
            )
        };
        Self {
            object_text: text(c"Object"),
            error_text: text(c"Error"),
            function_text: text(c"Function"),
            error_prototype,
            tag,
            wrappers: [
                class(JSValue::number(0.0), "Number"),
                class(string, "String"),
                class(JSValue::TRUE, "Boolean"),
                class(bigint, "BigInt"),
                class(marker, "Symbol"),
            ],
        }
    }

    /// docs/spec/runtime/engine.yaml, Freed
    pub(crate) fn free(&self, ctx: *mut JSContext) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            for value in [
                self.object_text,
                self.error_text,
                self.function_text,
                self.error_prototype,
            ] {
                sys::JS_FreeValue(ctx, value);
            }
            sys::JS_FreeAtom(ctx, self.tag);
        }
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn erroneous(&self, ctx: *mut JSContext, value: JSValue) -> bool {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if !value.is_object() || unsafe { sys::JS_IsProxy(value) } {
            return false;
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let mut at = unsafe { sys::JS_GetPrototype(ctx, value) };
        loop {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let (found, ended) = unsafe {
                if !at.is_object() {
                    (false, true)
                } else if sys::JS_IsStrictEqual(ctx, at, self.error_prototype) {
                    (true, true)
                } else {
                    (false, sys::JS_IsProxy(at))
                }
            };
            if ended {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, at) };
                return found;
            }
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let next = unsafe { sys::JS_GetPrototype(ctx, at) };
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, at) };
            at = next;
        }
    }

    /// docs/spec/runtime/engine.yaml, Returned
    pub(crate) fn extracted(
        &self,
        ctx: *mut JSContext,
        thrown: JSValue,
        decoded: JSValue,
        built: bool,
    ) -> Option<Extracted> {
        if !self.erroneous(ctx, thrown) {
            return None;
        }
        let name = read(ctx, property(ctx, thrown, c"name"), "Error");
        let message = property(ctx, thrown, c"message");
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let text = read(ctx, unsafe { sys::JS_DupValue(ctx, message) }, "");
        let stack = property(ctx, thrown, c"stack");
        let free = |value: JSValue| {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, value) };
        };
        if !stack.is_string() && !built {
            free(stack);
            free(message);
            return None;
        }
        let stack = string(ctx, stack);
        let symbol = property(ctx, thrown, c"ConvexErrorSymbol");
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let tagged = unsafe {
            let key = sys::JS_ValueToAtom(ctx, symbol);
            sys::JS_FreeValue(ctx, symbol);
            if key == 0 {
                sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                false
            } else {
                let flag = sys::JS_GetProperty(ctx, thrown, key);
                sys::JS_FreeAtom(ctx, key);
                if flag.is_exception() {
                    sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                }
                let tagged = flag.tag() == sys::JS_TAG_BOOL && flag.int32() == 1;
                sys::JS_FreeValue(ctx, flag);
                tagged
            }
        };
        let data = if tagged {
            let serialized = property(ctx, thrown, c"data");
            let data = if serialized.is_string() {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_Call(ctx, decoded, JSValue::UNDEFINED, 1, &raw const serialized) }
            } else if built {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_DupValue(ctx, serialized) }
            } else {
                JSValue::EXCEPTION
            };
            free(serialized);
            if data.is_exception() {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
                free(message);
                return None;
            }
            data
        } else {
            JSValue::UNDEFINED
        };
        Some(Extracted {
            name,
            message,
            text,
            stack,
            data,
        })
    }

    /// docs/spec/runtime/engine.yaml, Returned
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn described(&self, ctx: *mut JSContext, thrown: JSValue) -> String {
        let receiver = unproxied(ctx, thrown);
        if receiver.is_exception() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
            return "null".to_owned();
        }
        let text = self.receiver(ctx, receiver);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, receiver) };
        text
    }

    fn receiver(&self, ctx: *mut JSContext, receiver: JSValue) -> String {
        if !receiver.is_object() {
            return Text::of(ctx, receiver).str().to_owned();
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_IsFunction(ctx, receiver) } {
            return self.source(ctx, receiver);
        }
        let to_string = named(ctx, receiver, c"toString");
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let (error, object) = unsafe {
            (
                sys::JS_IsError(receiver) || sys::JS_IsStrictEqual(ctx, to_string, self.error_text),
                sys::JS_IsStrictEqual(ctx, to_string, self.object_text),
            )
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, to_string) };
        if error {
            let name = string(ctx, named(ctx, receiver, c"name"));
            let message = string(ctx, named(ctx, receiver, c"message"));
            return match (name.is_empty(), message.is_empty()) {
                (true, _) => message,
                (false, true) => name,
                (false, false) => format!("{name}: {message}"),
            };
        }
        if object {
            let constructor = named(ctx, receiver, c"constructor");
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let name = if unsafe { sys::JS_IsFunction(ctx, constructor) } {
                string(ctx, named(ctx, constructor, c"name"))
            } else {
                String::new()
            };
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, constructor) };
            if !name.is_empty() {
                return format!("#<{name}>");
            }
        }
        let tag = data(ctx, receiver, self.tag);
        if tag.is_string() {
            format!("[object {}]", string(ctx, tag))
        } else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, tag) };
            format!("[object {}]", self.class(receiver))
        }
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn class(&self, receiver: JSValue) -> &'static str {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let typed = sys::JS_GetTypedArrayType(receiver);
            if let Some(name) = usize::try_from(typed).ok().and_then(|at| NAMES.get(at)) {
                return name;
            }
            let class = sys::JS_GetClassID(receiver);
            if let Some((_, name)) = self.wrappers.iter().find(|(held, _)| *held == class) {
                return name;
            }
            [
                (sys::JS_IsArray(receiver), "Array"),
                (sys::JS_IsArrayBuffer(receiver), "ArrayBuffer"),
                (sys::JS_IsDate(receiver), "Date"),
                (sys::JS_IsError(receiver), "Error"),
                (sys::JS_IsMap(receiver), "Map"),
                (sys::JS_IsSet(receiver), "Set"),
                (sys::JS_IsRegExp(receiver), "RegExp"),
                (sys::JS_IsWeakMap(receiver), "WeakMap"),
                (sys::JS_IsWeakSet(receiver), "WeakSet"),
            ]
            .into_iter()
            .find_map(|(is, name)| is.then_some(name))
            .unwrap_or("Object")
        }
    }

    /// docs/spec/runtime/engine.yaml, Returned
    fn source(&self, ctx: *mut JSContext, function: JSValue) -> String {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let source = unsafe { sys::JS_Call(ctx, self.function_text, function, 0, ptr::null()) };
        if source.is_exception() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
            return String::new();
        }
        let source = string(ctx, source);
        let units: Vec<u16> = source.encode_utf16().collect();
        match (
            units.get(..111),
            units.len().checked_sub(2).and_then(|at| units.get(at..)),
        ) {
            (Some(head), Some(tail)) if units.len() > 128 => format!(
                "{}...<omitted>...{}",
                String::from_utf16_lossy(head),
                String::from_utf16_lossy(tail)
            ),
            _ => source,
        }
    }
}

/// docs/spec/runtime/engine.yaml, Returned
fn property(ctx: *mut JSContext, object: JSValue, name: &CStr) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let value = unsafe { sys::JS_GetPropertyStr(ctx, object, name.as_ptr()) };
    if value.is_exception() {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
        return JSValue::UNDEFINED;
    }
    value
}

/// docs/spec/runtime/engine.yaml, Returned
fn read(ctx: *mut JSContext, value: JSValue, absent: &str) -> String {
    let text = if value.is_undefined() || value.tag() == sys::JS_TAG_SYMBOL {
        None
    } else {
        let mut len = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let ptr = unsafe { sys::JS_ToCStringLen2(ctx, &raw mut len, value, false) };
        if ptr.is_null() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, sys::JS_GetException(ctx)) };
            None
        } else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
            let text = String::from_utf8_lossy(bytes).into_owned();
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeCString(ctx, ptr) };
            Some(text)
        }
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeValue(ctx, value) };
    text.unwrap_or_else(|| absent.to_owned())
}

/// docs/spec/runtime/engine.yaml, Returned
fn get(ctx: *mut JSContext, object: JSValue, name: &CStr) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_GetPropertyStr(ctx, object, name.as_ptr()) }
}

/// docs/spec/runtime/engine.yaml, Returned
fn named(ctx: *mut JSContext, object: JSValue, name: &CStr) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let atom = unsafe { sys::JS_NewAtom(ctx, name.as_ptr()) };
    let value = data(ctx, object, atom);
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeAtom(ctx, atom) };
    value
}

/// docs/spec/runtime/engine.yaml, Returned
fn data(ctx: *mut JSContext, object: JSValue, atom: JSAtom) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let mut at = unsafe { sys::JS_DupValue(ctx, object) };
    loop {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if !at.is_object() || unsafe { sys::JS_IsProxy(at) } {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, at) };
            return JSValue::UNDEFINED;
        }
        let mut descriptor = MaybeUninit::<sys::JSPropertyDescriptor>::uninit();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let found = unsafe { sys::JS_GetOwnProperty(ctx, descriptor.as_mut_ptr(), at, atom) };
        if found < 0 {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, sys::JS_GetException(ctx));
                sys::JS_FreeValue(ctx, at);
            }
            return JSValue::UNDEFINED;
        }
        if found > 0 {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            let descriptor = unsafe { descriptor.assume_init() };
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                sys::JS_FreeValue(ctx, descriptor.getter);
                sys::JS_FreeValue(ctx, descriptor.setter);
                sys::JS_FreeValue(ctx, at);
            }
            if descriptor.flags & sys::JS_PROP_GETSET != 0 {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe { sys::JS_FreeValue(ctx, descriptor.value) };
                return JSValue::UNDEFINED;
            }
            return descriptor.value;
        }
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let next = unsafe { sys::JS_GetPrototype(ctx, at) };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, at) };
        at = next;
    }
}

/// docs/spec/runtime/engine.yaml, Returned
fn string(ctx: *mut JSContext, value: JSValue) -> String {
    let text = if value.is_string() {
        Text::of(ctx, value).str().to_owned()
    } else {
        String::new()
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeValue(ctx, value) };
    text
}
