//! docs/spec/runtime/engine.yaml, Freed; docs/spec/runtime/engine.yaml, Entered

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::mem::{ManuallyDrop, MaybeUninit};
use std::ops::Deref;
use std::ptr::{self, NonNull};

use crate::engine::{self, State};
use crate::native::{self, Fault};
use crate::port::Port;
use crate::region::Heap;
use crate::sys::{
    self, JSAtom, JSClassDef, JSClassID, JSContext, JSLazy, JSModuleDef, JSRuntime, JSShape,
    JSValue,
};

pub(crate) type Context = JSContext;

macro_rules! predicates {
    ($($name:ident: $asks:ident,)*) => {$(
        pub(crate) fn $name(&self) -> bool {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::$asks(self.raw) }
        }
    )*};
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Thrown;

pub(crate) struct Held<'c> {
    ctx: &'c Context,
    raw: JSValue,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.raw.counted() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(self.ctx.ptr(), self.raw) }
        }
    }
}

pub(crate) struct Lent<'c>(ManuallyDrop<Held<'c>>);

impl<'c> Lent<'c> {
    fn new(ctx: &'c Context, raw: JSValue) -> Self {
        Self(ManuallyDrop::new(Held { ctx, raw }))
    }
}

impl<'c> Deref for Lent<'c> {
    type Target = Held<'c>;

    fn deref(&self) -> &Held<'c> {
        &self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromiseState {
    Unsettled,
    Fulfilled,
    Rejected,
}

/// docs/spec/runtime/engine.yaml, Returned
pub(crate) struct Property<'c> {
    flags: c_int,
    pub(crate) value: Held<'c>,
}

impl Property<'_> {
    pub(crate) fn accessor(&self) -> bool {
        self.flags & sys::JS_PROP_GETSET != 0
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Unbytes {
    Kind,
    Thrown,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn c_string(message: &str) -> CString {
    CString::new(message).unwrap_or_else(|_| CString::from(c"an error with a NUL byte"))
}

impl Context {
    pub(crate) fn ptr(&self) -> *mut Self {
        ptr::from_ref(self).cast_mut()
    }

    /// # Safety
    /// docs/spec/runtime/engine.yaml, Freed
    unsafe fn lent<'c>(ctx: *mut Self) -> &'c Self {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { &*ctx }
    }

    fn own(&self, raw: JSValue) -> Held<'_> {
        Held { ctx: self, raw }
    }

    fn checked(&self, raw: JSValue) -> Result<Held<'_>, Thrown> {
        if raw.is_exception() {
            Err(Thrown)
        } else {
            Ok(self.own(raw))
        }
    }

    /// docs/spec/runtime/engine.yaml, Entered
    pub(crate) fn state<'a>(&self) -> &'a mut State {
        // SAFETY: docs/spec/runtime/engine.yaml, Entered
        unsafe { &mut *sys::JS_GetContextOpaque(self.ptr()).cast::<State>() }
    }

    pub(crate) fn dup(&self, value: &Held<'_>) -> Held<'_> {
        self.own(value.dup().into_raw())
    }

    pub(crate) fn undefined(&self) -> Held<'_> {
        self.own(JSValue::UNDEFINED)
    }

    pub(crate) fn null(&self) -> Held<'_> {
        self.own(JSValue::NULL)
    }

    pub(crate) fn boolean(&self, value: bool) -> Held<'_> {
        self.own(if value { JSValue::TRUE } else { JSValue::FALSE })
    }

    pub(crate) fn number(&self, value: f64) -> Held<'_> {
        self.own(JSValue::number(value))
    }

    pub(crate) fn string(&self, text: &str) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewStringLen(self.ptr(), text.as_ptr().cast(), text.len()) })
    }

    pub(crate) fn bigint(&self, value: i64) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewBigInt64(self.ptr(), value) })
    }

    pub(crate) fn symbol(&self) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewSymbol(self.ptr(), c"".as_ptr(), false) })
    }

    pub(crate) fn object(&self) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewObject(self.ptr()) })
    }

    pub(crate) fn array<'v>(
        &self,
        values: impl IntoIterator<Item = Held<'v>>,
    ) -> Result<Held<'_>, Thrown> {
        let raws: Vec<JSValue> = values.into_iter().map(Held::into_raw).collect();
        self.array_of(&raws)
    }

    pub(crate) fn tuple<const N: usize>(&self, values: [Held<'_>; N]) -> Result<Held<'_>, Thrown> {
        self.array_of(&values.map(Held::into_raw))
    }

    pub(crate) fn strings<'s>(
        &self,
        strings: impl ExactSizeIterator<Item = &'s str>,
    ) -> Result<Held<'_>, Thrown> {
        let mut values = Stack::new(self, Spare(Vec::with_capacity(strings.len())));
        for string in strings {
            values.push(self.string(string)?);
        }
        values.array(0)
    }

    fn array_of(&self, raws: &[JSValue]) -> Result<Held<'_>, Thrown> {
        let Ok(count) = c_int::try_from(raws.len()) else {
            for &raw in raws {
                drop(self.own(raw));
            }
            return Err(self.throw_range("too many array elements"));
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewArrayFrom(self.ptr(), count, raws.as_ptr()) })
    }

    pub(crate) fn buffer(&self, bytes: &[u8]) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewArrayBufferCopy(self.ptr(), bytes.as_ptr(), bytes.len()) })
    }

    pub(crate) fn uint8(&self, bytes: &[u8]) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_NewUint8ArrayCopy(self.ptr(), bytes.as_ptr(), bytes.len()) })
    }

    pub(crate) fn global(&self) -> Held<'_> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.own(unsafe { sys::JS_GetGlobalObject(self.ptr()) })
    }

    pub(crate) fn exception(&self) -> Held<'_> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.own(unsafe { sys::JS_GetException(self.ptr()) })
    }

    pub(crate) fn swallow(&self) {
        drop(self.exception());
    }

    pub(crate) fn throw(&self, value: Held<'_>) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_Throw(self.ptr(), value.into_raw()) };
        Thrown
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_type(&self, message: &str) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ThrowTypeError(self.ptr(), c"%s".as_ptr(), c_string(message).as_ptr()) };
        Thrown
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_range(&self, message: &str) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ThrowRangeError(self.ptr(), c"%s".as_ptr(), c_string(message).as_ptr()) };
        Thrown
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_syntax(&self, message: &str) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ThrowSyntaxError(self.ptr(), c"%s".as_ptr(), c_string(message).as_ptr()) };
        Thrown
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_plain(&self, message: &str) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ThrowPlainError(self.ptr(), c"%s".as_ptr(), c_string(message).as_ptr()) };
        Thrown
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_dom(&self, name: &str, message: &str) -> Thrown {
        let name = c_string(name);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_ThrowDOMException(
                self.ptr(),
                name.as_ptr(),
                c"%s".as_ptr(),
                c_string(message).as_ptr(),
            )
        };
        Thrown
    }

    /// docs/spec/runtime/engine.yaml, Ended
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_uncatchable(&self) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ThrowInternalError(self.ptr(), c"%s".as_ptr(), c"uncatchable".as_ptr()) };
        let thrown = self.exception();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_SetUncatchableError(self.ptr(), thrown.raw) };
        self.throw(thrown)
    }

    pub(crate) fn error(&self, message: &str) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let error = self.checked(unsafe { sys::JS_NewError(self.ptr()) })?;
        error.define(c"message", self.string(message)?);
        Ok(error)
    }

    #[cfg(feature = "compile")]
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn throw_reference(&self, message: &str) -> Thrown {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_ThrowReferenceError(self.ptr(), c"%s".as_ptr(), c_string(message).as_ptr())
        };
        Thrown
    }

    /// docs/spec/runtime/engine.yaml, Compiled
    #[cfg(feature = "compile")]
    pub(crate) fn compile(&self, name: &str, source: &str) -> Option<Module> {
        let (file, text) = (CString::new(name).ok()?, CString::new(source).ok()?);
        let flags = sys::JS_EVAL_TYPE_MODULE | sys::JS_EVAL_FLAG_COMPILE_ONLY;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let value = self
            .checked(unsafe {
                sys::JS_Eval(
                    self.ptr(),
                    text.as_ptr(),
                    source.len(),
                    file.as_ptr(),
                    flags,
                )
            })
            .ok()?;
        value.module()
    }

    pub(crate) fn atom(&self, name: &str) -> Option<Atom<'_>> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let raw = unsafe { sys::JS_NewAtomLen(self.ptr(), name.as_ptr().cast(), name.len()) };
        (raw != 0).then_some(Atom { ctx: self, raw })
    }

    pub(crate) fn atom_of(&self, value: &Held<'_>) -> Option<Atom<'_>> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let raw = unsafe { sys::JS_ValueToAtom(self.ptr(), value.raw) };
        if raw == 0 {
            self.swallow();
            return None;
        }
        Some(Atom { ctx: self, raw })
    }

    /// docs/spec/runtime/engine.yaml, Continued
    pub(crate) fn continuation(&self) -> Held<'_> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.own(unsafe { sys::JS_GetContinuationData(self.ptr()) })
    }

    pub(crate) fn set_continuation(&self, value: &Held<'_>) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_SetContinuationData(self.ptr(), value.raw) };
    }

    pub(crate) fn interrupt_counter(&self) -> c_int {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_GetInterruptCounter(self.ptr()) }
    }

    pub(crate) fn promise(&self) -> Result<(Held<'_>, [Held<'_>; 2]), Thrown> {
        let mut functions = [JSValue::UNDEFINED; 2];
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let promise = self
            .checked(unsafe { sys::JS_NewPromiseCapability(self.ptr(), functions.as_mut_ptr()) })?;
        Ok((promise, functions.map(|raw| self.own(raw))))
    }

    pub(crate) fn native(
        &self,
        name: &CStr,
        length: c_int,
        magic: c_int,
    ) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe {
            sys::JS_NewCFunction2(
                self.ptr(),
                std::mem::transmute::<sys::JSCFunctionMagic, sys::JSCFunction>(entered),
                name.as_ptr(),
                length,
                sys::JS_CFUNC_GENERIC_MAGIC,
                magic,
            )
        })
    }

    pub(crate) fn date_function(&self) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe {
            sys::JS_NewCFunction2(
                self.ptr(),
                dated,
                c"Date".as_ptr(),
                0,
                sys::JS_CFUNC_CONSTRUCTOR_OR_FUNC,
                0,
            )
        })
    }

    pub(crate) fn closure<const N: usize>(
        &self,
        length: c_int,
        magic: Data,
        data: [&Held<'_>; N],
    ) -> Result<Held<'_>, Thrown> {
        const { assert!(N == Data::Get.length() || N == Data::Settled.length()) }
        debug_assert_eq!(N, magic.length());
        let mut raws = data.map(|value| value.raw);
        let Ok(count) = c_int::try_from(N) else {
            return Err(self.throw_range("too many values"));
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe {
            sys::JS_NewCFunctionData(
                self.ptr(),
                closed,
                length,
                magic as c_int,
                count,
                raws.as_mut_ptr(),
            )
        })
    }

    /// docs/spec/runtime/modules.yaml, Bodies
    pub(crate) fn read_bytecode(&self, code: &'static [u8]) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe {
            sys::JS_ReadObject(
                self.ptr(),
                code.as_ptr(),
                code.len(),
                sys::JS_READ_OBJ_BYTECODE,
            )
        })
    }

    pub(crate) fn resolve(&self, module: &Held<'_>) -> Result<(), Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_ResolveModule(self.ptr(), module.raw) } < 0 {
            return Err(Thrown);
        }
        Ok(())
    }

    pub(crate) fn evaluate(&self, function: Held<'_>) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_EvalFunction(self.ptr(), function.into_raw()) })
    }

    pub(crate) fn namespace(&self, module: Module) -> Result<Held<'_>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.checked(unsafe { sys::JS_GetModuleNamespace(self.ptr(), module.0.as_ptr()) })
    }

    pub(crate) fn lend<T>(&self, port: &mut dyn Port, work: impl FnOnce() -> T) -> T {
        self.state().port.bind(port);
        let done = work();
        self.state().port.clear();
        done
    }
}

impl<'c> Held<'c> {
    pub(crate) fn ctx(&self) -> &'c Context {
        self.ctx
    }

    pub(crate) fn dup(&self) -> Self {
        let raw = if self.raw.counted() {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_DupValue(self.ctx.ptr(), self.raw) }
        } else {
            self.raw
        };
        self.ctx.own(raw)
    }

    fn into_raw(self) -> JSValue {
        ManuallyDrop::new(self).raw
    }

    pub(crate) fn keep(self) -> Held<'static> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let ctx = unsafe { Context::lent(self.ctx.ptr()) };
        let raw = self.into_raw();
        Held { ctx, raw }
    }

    pub(crate) fn identical(&self, other: &Held<'_>) -> bool {
        self.raw.tag() == other.raw.tag() && self.raw.counted() && self.raw.ptr() == other.raw.ptr()
    }

    pub(crate) fn address(&self) -> usize {
        self.raw.ptr() as usize
    }

    pub(crate) fn is_object(&self) -> bool {
        self.raw.is_object()
    }

    pub(crate) fn is_undefined(&self) -> bool {
        self.raw.is_undefined()
    }

    pub(crate) fn is_null(&self) -> bool {
        self.raw.tag() == sys::JS_TAG_NULL
    }

    pub(crate) fn is_string(&self) -> bool {
        self.raw.is_string()
    }

    pub(crate) fn is_flat_string(&self) -> bool {
        self.raw.tag() == sys::JS_TAG_STRING
    }

    pub(crate) fn is_symbol(&self) -> bool {
        self.raw.tag() == sys::JS_TAG_SYMBOL
    }

    pub(crate) fn is_module(&self) -> bool {
        self.raw.tag() == sys::JS_TAG_MODULE
    }

    pub(crate) fn is_number(&self) -> bool {
        matches!(self.raw.tag(), sys::JS_TAG_INT | sys::JS_TAG_FLOAT64)
    }

    pub(crate) fn tag(&self) -> i64 {
        self.raw.tag()
    }

    pub(crate) fn int32(&self) -> Option<i32> {
        (self.raw.tag() == sys::JS_TAG_INT).then(|| self.raw.int32())
    }

    pub(crate) fn is_true(&self) -> bool {
        self.raw.tag() == sys::JS_TAG_BOOL && self.raw.int32() == 1
    }

    predicates! {
        is_array: JS_IsArray,
        is_array_buffer: JS_IsArrayBuffer,
        is_proxy: JS_IsProxy,
        is_promise: JS_IsPromise,
        is_error: JS_IsError,
        is_date: JS_IsDate,
        is_regexp: JS_IsRegExp,
        is_map: JS_IsMap,
        is_set: JS_IsSet,
        is_weak_map: JS_IsWeakMap,
        is_weak_set: JS_IsWeakSet,
    }

    pub(crate) fn is_function(&self) -> bool {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_IsFunction(self.ctx.ptr(), self.raw) }
    }

    pub(crate) fn class_id(&self) -> JSClassID {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_GetClassID(self.raw) }
    }

    pub(crate) fn typed_array_type(&self) -> c_int {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_GetTypedArrayType(self.raw) }
    }

    pub(crate) fn strict_equals(&self, other: &Held<'_>) -> bool {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_IsStrictEqual(self.ctx.ptr(), self.raw, other.raw) }
    }

    pub(crate) fn get(&self, name: &CStr) -> Result<Self, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .checked(unsafe { sys::JS_GetPropertyStr(self.ctx.ptr(), self.raw, name.as_ptr()) })
    }

    pub(crate) fn property(&self, name: &CStr) -> Self {
        if !self.is_object() {
            return self.ctx.undefined();
        }
        self.get(name).unwrap_or_else(|Thrown| {
            self.ctx.swallow();
            self.ctx.undefined()
        })
    }

    pub(crate) fn get_atom(&self, atom: &Atom<'_>) -> Result<Self, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .checked(unsafe { sys::JS_GetProperty(self.ctx.ptr(), self.raw, atom.raw) })
    }

    pub(crate) fn index(&self, at: u32) -> Result<Self, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .checked(unsafe { sys::JS_GetPropertyUint32(self.ctx.ptr(), self.raw, at) })
    }

    pub(crate) fn length(&self) -> Result<i64, Thrown> {
        let mut length = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_GetLength(self.ctx.ptr(), self.raw, &raw mut length) } < 0 {
            return Err(Thrown);
        }
        Ok(length)
    }

    pub(crate) fn items(&self) -> Vec<Self> {
        let length = if self.is_array() {
            self.length().unwrap_or(0)
        } else {
            0
        };
        (0..u32::try_from(length).unwrap_or(0))
            .filter_map(|at| self.index(at).ok())
            .collect()
    }

    fn defined(&self, name: &CStr, value: Held<'_>, flags: c_int) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            sys::JS_DefinePropertyValueStr(
                self.ctx.ptr(),
                self.raw,
                name.as_ptr(),
                value.into_raw(),
                flags,
            );
        }
    }

    pub(crate) fn set(&self, name: &CStr, value: Held<'_>) {
        self.defined(name, value, sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE);
    }

    pub(crate) fn define(&self, name: &CStr, value: Held<'_>) {
        self.defined(name, value, sys::JS_PROP_CONFIGURABLE_WRITABLE);
    }

    pub(crate) fn fix(&self, name: &CStr, value: Held<'_>) {
        self.defined(name, value, 0);
    }

    pub(crate) fn set_atom(&self, atom: &Atom<'_>, value: Held<'_>) -> Result<(), Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let defined = unsafe {
            sys::JS_DefinePropertyValue(
                self.ctx.ptr(),
                self.raw,
                atom.raw,
                value.into_raw(),
                sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
            )
        };
        if defined < 0 { Err(Thrown) } else { Ok(()) }
    }

    pub(crate) fn accessor(
        &self,
        atom: &Atom<'_>,
        getter: Held<'_>,
        setter: Held<'_>,
    ) -> Result<(), Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let defined = unsafe {
            sys::JS_DefinePropertyGetSet(
                self.ctx.ptr(),
                self.raw,
                atom.raw,
                getter.into_raw(),
                setter.into_raw(),
                sys::JS_PROP_CONFIGURABLE_ENUMERABLE,
            )
        };
        if defined < 0 { Err(Thrown) } else { Ok(()) }
    }

    pub(crate) fn delete(&self, name: &str) {
        if let Some(atom) = self.ctx.atom(name) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_DeleteProperty(self.ctx.ptr(), self.raw, atom.raw, 0) };
        }
    }

    pub(crate) fn call<const N: usize>(
        &self,
        this: &Held<'_>,
        args: [&Held<'_>; N],
    ) -> Result<Self, Thrown> {
        let raws = args.map(|value| value.raw);
        self.call_raw(this.raw, &raws)
    }

    fn call_raw(&self, this: JSValue, args: &[JSValue]) -> Result<Self, Thrown> {
        let Ok(count) = c_int::try_from(args.len()) else {
            return Err(self.ctx.throw_range("too many arguments"));
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .checked(unsafe { sys::JS_Call(self.ctx.ptr(), self.raw, this, count, args.as_ptr()) })
    }

    pub(crate) fn construct(
        &self,
        new_target: &Held<'_>,
        args: &[JSValue],
    ) -> Result<Self, Thrown> {
        let Ok(count) = c_int::try_from(args.len()) else {
            return Err(self.ctx.throw_range("too many arguments"));
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx.checked(unsafe {
            sys::JS_CallConstructor2(
                self.ctx.ptr(),
                self.raw,
                new_target.raw,
                count,
                args.as_ptr(),
            )
        })
    }

    pub(crate) fn construct_with<const N: usize>(
        &self,
        new_target: &Held<'_>,
        args: [&Held<'_>; N],
    ) -> Result<Self, Thrown> {
        self.construct(new_target, &args.map(|value| value.raw))
    }

    pub(crate) fn text(&self) -> Option<Text<'c>> {
        let text = self.try_text().ok();
        if text.is_none() {
            self.ctx.swallow();
        }
        text
    }

    pub(crate) fn try_text(&self) -> Result<Text<'c>, Thrown> {
        let mut len = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let ptr = unsafe { sys::JS_ToCStringLen2(self.ctx.ptr(), &raw mut len, self.raw, false) };
        if ptr.is_null() {
            return Err(Thrown);
        }
        Ok(Text {
            ctx: self.ctx,
            ptr,
            len,
        })
    }

    pub(crate) fn to_number(&self) -> Result<f64, Thrown> {
        let mut out = 0.0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_ToFloat64(self.ctx.ptr(), &raw mut out, self.raw) } < 0 {
            return Err(Thrown);
        }
        Ok(out)
    }

    pub(crate) fn to_int32(&self) -> Result<i32, Thrown> {
        let mut out = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        if unsafe { sys::JS_ToInt32(self.ctx.ptr(), &raw mut out, self.raw) } < 0 {
            return Err(Thrown);
        }
        Ok(out)
    }

    pub(crate) fn truthy(&self) -> bool {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_ToBool(self.ctx.ptr(), self.raw) > 0 }
    }

    pub(crate) fn with_bytes_mut(&self, work: &mut dyn FnMut(&mut [u8])) -> bool {
        if !self.is_array_buffer() {
            return false;
        }
        let mut len = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let data = sys::JS_GetArrayBuffer(self.ctx.ptr(), &raw mut len, self.raw);
            if data.is_null() {
                return false;
            }
            work(std::slice::from_raw_parts_mut(data, len));
        }
        true
    }

    pub(crate) fn prototype(&self) -> Self {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .own(unsafe { sys::JS_GetPrototype(self.ctx.ptr(), self.raw) })
    }

    pub(crate) fn proxy_target(&self) -> Result<Self, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .checked(unsafe { sys::JS_GetProxyTarget(self.ctx.ptr(), self.raw) })
    }

    pub(crate) fn to_object(&self) -> Result<Self, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .checked(unsafe { sys::JS_ToObject(self.ctx.ptr(), self.raw) })
    }

    pub(crate) fn own_property(&self, atom: &Atom<'_>) -> Result<Option<Property<'c>>, Thrown> {
        let mut descriptor = MaybeUninit::<sys::JSPropertyDescriptor>::uninit();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let found = unsafe {
            sys::JS_GetOwnProperty(self.ctx.ptr(), descriptor.as_mut_ptr(), self.raw, atom.raw)
        };
        match found {
            ..0 => Err(Thrown),
            0 => Ok(None),
            _ => {
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                let descriptor = unsafe { descriptor.assume_init() };
                drop(self.ctx.own(descriptor.getter));
                drop(self.ctx.own(descriptor.setter));
                Ok(Some(Property {
                    flags: descriptor.flags,
                    value: self.ctx.own(descriptor.value),
                }))
            }
        }
    }

    pub(crate) fn promise_state(&self) -> PromiseState {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        match unsafe { sys::JS_PromiseState(self.ctx.ptr(), self.raw) } {
            sys::JS_PROMISE_PENDING => PromiseState::Unsettled,
            sys::JS_PROMISE_FULFILLED => PromiseState::Fulfilled,
            _ => PromiseState::Rejected,
        }
    }

    pub(crate) fn promise_result(&self) -> Self {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx
            .own(unsafe { sys::JS_PromiseResult(self.ctx.ptr(), self.raw) })
    }

    pub(crate) fn then(&self, fulfilled: &Held<'_>, rejected: &Held<'_>) -> Result<Self, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        self.ctx.checked(unsafe {
            sys::JS_PromiseThen(self.ctx.ptr(), self.raw, fulfilled.raw, rejected.raw)
        })
    }

    pub(crate) fn module(&self) -> Option<Module> {
        self.is_module()
            .then(|| NonNull::new(self.raw.ptr().cast::<JSModuleDef>()).map(Module))
            .flatten()
    }

    pub(crate) fn shape(&self, count: c_int) -> Option<Shape<'c>> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let raw = unsafe { sys::JS_GetShapeRef(self.ctx.ptr(), self.raw, count) };
        NonNull::new(raw).map(|raw| Shape { ctx: self.ctx, raw })
    }

    pub(crate) fn define_lazy(&self, atom: &Atom<'_>, lazy: &Lazy) -> Result<(), Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Chunks
        let defined = unsafe {
            sys::JS_DefineLazyProperty(
                self.ctx.ptr(),
                self.raw,
                atom.raw,
                ptr::from_ref(&lazy.lazy).cast_mut(),
                sys::JS_PROP_CONFIGURABLE_WRITABLE,
            )
        };
        if defined < 0 { Err(Thrown) } else { Ok(()) }
    }
}

/// # Safety
/// docs/spec/runtime/engine.yaml, Freed
unsafe fn bytes_of<'a>(ctx: &Context, raw: JSValue) -> Result<&'a [u8], Unbytes> {
    let mut len = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        if sys::JS_IsArrayBuffer(raw) {
            let data = sys::JS_GetArrayBuffer(ctx.ptr(), &raw mut len, raw);
            return Ok(if data.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(data, len)
            });
        }
        if sys::JS_GetTypedArrayType(raw) < 0 {
            return Err(Unbytes::Kind);
        }
        let (mut offset, mut length, mut width) = (0, 0, 0);
        let buffer = sys::JS_GetTypedArrayBuffer(
            ctx.ptr(),
            raw,
            &raw mut offset,
            &raw mut length,
            &raw mut width,
        );
        if buffer.is_exception() {
            return Err(Unbytes::Thrown);
        }
        let data = sys::JS_GetArrayBuffer(ctx.ptr(), &raw mut len, buffer);
        sys::JS_FreeValue(ctx.ptr(), buffer);
        if data.is_null() || offset + length > len {
            return Ok(&[]);
        }
        Ok(std::slice::from_raw_parts(data.add(offset), length))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Args<'c> {
    ctx: &'c Context,
    raws: &'c [JSValue],
}

impl<'c> Args<'c> {
    /// # Safety
    /// docs/spec/runtime/engine.yaml, Freed
    unsafe fn new(ctx: &'c Context, count: c_int, values: *mut JSValue) -> Self {
        let count = usize::try_from(count).unwrap_or(0);
        let raws = if values.is_null() || count == 0 {
            &[][..]
        } else {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { std::slice::from_raw_parts(values.cast_const(), count) }
        };
        Self { ctx, raws }
    }

    pub(crate) fn len(&self) -> usize {
        self.raws.len()
    }

    pub(crate) fn get(&self, at: usize) -> Lent<'c> {
        Lent::new(
            self.ctx,
            self.raws.get(at).copied().unwrap_or(JSValue::UNDEFINED),
        )
    }

    pub(crate) fn bytes(&self, at: usize) -> Result<&'c [u8], Unbytes> {
        let raw = self.raws.get(at).copied().unwrap_or(JSValue::UNDEFINED);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { bytes_of(self.ctx, raw) }
    }

    pub(crate) fn raw(&self) -> &'c [JSValue] {
        self.raws
    }
}

pub(crate) struct Text<'c> {
    ctx: &'c Context,
    ptr: *const c_char,
    len: usize,
}

impl Text<'_> {
    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }

    pub(crate) fn str(&self) -> &str {
        std::str::from_utf8(self.bytes()).unwrap_or_default()
    }
}

impl Drop for Text<'_> {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeCString(self.ctx.ptr(), self.ptr) };
    }
}

pub(crate) struct Atom<'c> {
    ctx: &'c Context,
    raw: JSAtom,
}

impl Atom<'_> {
    pub(crate) fn dup(&self) -> Self {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let raw = unsafe { sys::JS_DupAtom(self.ctx.ptr(), self.raw) };
        Self { ctx: self.ctx, raw }
    }

    pub(crate) fn keep(self) -> Atom<'static> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let ctx = unsafe { Context::lent(self.ctx.ptr()) };
        let raw = ManuallyDrop::new(self).raw;
        Atom { ctx, raw }
    }
}

impl Drop for Atom<'_> {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeAtom(self.ctx.ptr(), self.raw) };
    }
}

pub(crate) struct Shape<'c> {
    ctx: &'c Context,
    raw: NonNull<JSShape>,
}

impl Shape<'_> {
    pub(crate) fn keep(self) -> Shape<'static> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let ctx = unsafe { Context::lent(self.ctx.ptr()) };
        let raw = ManuallyDrop::new(self).raw;
        Shape { ctx, raw }
    }
}

impl Drop for Shape<'_> {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeShapeRef(self.ctx.ptr(), self.raw.as_ptr()) };
    }
}

pub(crate) struct Stack<'c> {
    ctx: &'c Context,
    raws: Vec<JSValue>,
}

#[derive(Default)]
pub(crate) struct Spare(Vec<JSValue>);

impl<'c> Stack<'c> {
    pub(crate) fn new(ctx: &'c Context, spare: Spare) -> Self {
        Self { ctx, raws: spare.0 }
    }

    pub(crate) fn spare(mut self) -> Spare {
        self.truncate(0);
        Spare(std::mem::take(&mut self.raws))
    }

    pub(crate) fn len(&self) -> usize {
        self.raws.len()
    }

    pub(crate) fn push(&mut self, value: Held<'c>) {
        self.raws.push(value.into_raw());
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        for raw in self.raws.drain(len.min(self.raws.len())..) {
            drop(self.ctx.own(raw));
        }
    }

    pub(crate) fn drain(&mut self, base: usize) -> Drained<'_, 'c> {
        Drained {
            ctx: self.ctx,
            raws: self.raws.drain(base..),
        }
    }

    pub(crate) fn array(&mut self, base: usize) -> Result<Held<'c>, Thrown> {
        let array = self.ctx.array_of(&self.raws[base..]);
        self.raws.truncate(base);
        array
    }

    pub(crate) fn object(&mut self, shape: &Shape<'_>, base: usize) -> Result<Held<'c>, Thrown> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let raw = unsafe {
            sys::JS_NewObjectFromShapeRef(
                self.ctx.ptr(),
                shape.raw.as_ptr(),
                self.raws[base..].as_mut_ptr(),
            )
        };
        self.raws.truncate(base);
        self.ctx.checked(raw)
    }
}

impl Drop for Stack<'_> {
    fn drop(&mut self) {
        self.truncate(0);
    }
}

pub(crate) struct Drained<'s, 'c> {
    ctx: &'c Context,
    raws: std::vec::Drain<'s, JSValue>,
}

impl<'c> Iterator for Drained<'_, 'c> {
    type Item = Held<'c>;

    fn next(&mut self) -> Option<Held<'c>> {
        let ctx = self.ctx;
        self.raws.next().map(|raw| Held { ctx, raw })
    }
}

impl Drop for Drained<'_, '_> {
    fn drop(&mut self) {
        self.by_ref().for_each(drop);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Module(NonNull<JSModuleDef>);

impl Module {
    pub(crate) fn value(self, ctx: &Context) -> Lent<'_> {
        Lent::new(ctx, JSValue::module(self.0.as_ptr()))
    }
}

/// docs/spec/runtime/engine.yaml, Chunks
#[repr(C)]
pub(crate) struct Lazy {
    lazy: JSLazy,
    chunk: String,
}

impl Lazy {
    #[expect(
        clippy::unnecessary_box_returns,
        reason = "docs/spec/runtime/engine.yaml, Chunks"
    )]
    pub(crate) fn new(chunk: String) -> Box<Self> {
        Box::new(Self {
            lazy: JSLazy { init: initialize },
            chunk,
        })
    }
}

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
    pub(crate) fn wrap<'c>(
        &mut self,
        ctx: &'c Context,
        name: &'static CStr,
        value: T,
    ) -> Result<Held<'c>, Fault> {
        let object = instance(&mut self.id, ctx, name, finalize::<T>)?;
        let held = Box::into_raw(Box::new(value));
        // SAFETY: docs/spec/runtime/engine.yaml, Held
        unsafe { sys::JS_SetOpaque(object.raw, held.cast::<c_void>()) };
        Ok(object)
    }

    pub(crate) fn held<'v>(&self, object: &'v Held<'_>) -> Option<&'v T> {
        let id = self.id?;
        // SAFETY: docs/spec/runtime/engine.yaml, Held
        unsafe {
            NonNull::new(sys::JS_GetOpaque(object.raw, id).cast::<T>()).map(|held| held.as_ref())
        }
    }
}

#[inline(never)]
fn instance<'c>(
    id: &mut Option<JSClassID>,
    ctx: &'c Context,
    name: &'static CStr,
    finalizer: sys::JSClassFinalizer,
) -> Result<Held<'c>, Fault> {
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
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let registered = unsafe {
            let runtime = sys::JS_GetRuntime(ctx.ptr());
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
    Ok(ctx.checked(unsafe { sys::JS_NewObjectClass(ctx.ptr(), class) })?)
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Data {
    /// docs/spec/fields/disclosure.yaml, Accessors
    Get,
    /// docs/spec/fields/disclosure.yaml, Accessors
    Set,
    /// docs/spec/runtime/engine.yaml, Settled
    Settled,
}

impl Data {
    pub(crate) const fn length(self) -> usize {
        match self {
            Self::Get | Self::Set => 6,
            Self::Settled => 2,
        }
    }
}

unsafe extern "C" fn closed(
    ctx: *mut JSContext,
    this: JSValue,
    count: c_int,
    values: *mut JSValue,
    magic: c_int,
    data: *mut JSValue,
) -> JSValue {
    let magic = match magic {
        0 => Data::Get,
        1 => Data::Set,
        _ => Data::Settled,
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let (ctx, args, data) = unsafe {
        let ctx = Context::lent(ctx);
        let args = Args::new(ctx, count, values);
        let data = Args {
            ctx,
            raws: std::slice::from_raw_parts(data.cast_const(), magic.length()),
        };
        (ctx, args, data)
    };
    engine::called(ctx, magic, &Lent::new(ctx, this), args, data)
        .map_or(JSValue::EXCEPTION, Held::into_raw)
}

unsafe extern "C" fn entered(
    ctx: *mut JSContext,
    _this: JSValue,
    count: c_int,
    values: *mut JSValue,
    magic: c_int,
) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let (ctx, args) = unsafe {
        let ctx = Context::lent(ctx);
        (ctx, Args::new(ctx, count, values))
    };
    native::entered(ctx, args, magic).map_or(JSValue::EXCEPTION, Held::into_raw)
}

unsafe extern "C" fn dated(
    ctx: *mut JSContext,
    new_target: JSValue,
    count: c_int,
    values: *mut JSValue,
) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let (ctx, args) = unsafe {
        let ctx = Context::lent(ctx);
        (ctx, Args::new(ctx, count, values))
    };
    engine::date(ctx, &Lent::new(ctx, new_target), args).map_or(JSValue::EXCEPTION, Held::into_raw)
}

unsafe extern "C" fn initialize(
    ctx: *mut JSContext,
    _object: JSValue,
    prop: JSAtom,
    lazy: *mut JSLazy,
) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Chunks
    let (ctx, chunk) = unsafe { (Context::lent(ctx), &(*lazy.cast::<Lazy>()).chunk) };
    match native::shim::namespace(ctx, chunk) {
        // SAFETY: docs/spec/runtime/engine.yaml, Chunks
        Ok(namespace) => unsafe { sys::JS_GetProperty(ctx.ptr(), namespace.raw, prop) },
        Err(fault) => {
            fault.throw(ctx);
            JSValue::EXCEPTION
        }
    }
}

/// docs/spec/runtime/engine.yaml, Polled, Memory
unsafe extern "C" fn interrupt(_rt: *mut JSRuntime, opaque: *mut c_void) -> c_int {
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let state = unsafe { &mut *opaque.cast::<State>() };
    c_int::from(state.interrupted())
}

unsafe extern "C" fn unreadable(ctx: *mut JSContext, reason: *const c_char) {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let (ctx, reason) = unsafe { (Context::lent(ctx), CStr::from_ptr(reason)) };
    ctx.state().unreadable(&reason.to_string_lossy());
}

unsafe extern "C" fn track(
    ctx: *mut JSContext,
    promise: JSValue,
    reason: JSValue,
    handled: bool,
    opaque: *mut c_void,
) {
    // SAFETY: docs/spec/runtime/engine.yaml, Entered
    let (ctx, state) = unsafe { (Context::lent(ctx), &mut *opaque.cast::<State>()) };
    state.tracked(&Lent::new(ctx, promise), &Lent::new(ctx, reason), handled);
}

unsafe extern "C" fn load(
    ctx: *mut JSContext,
    name: *const c_char,
    _opaque: *mut c_void,
) -> *mut JSModuleDef {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let (ctx, name) = unsafe { (Context::lent(ctx), CStr::from_ptr(name)) };
    engine::load(ctx, name.to_bytes()).map_or(ptr::null_mut(), |module| module.0.as_ptr())
}

/// docs/spec/runtime/engine.yaml, Entered
#[derive(Default)]
pub(crate) struct Slot(Option<NonNull<dyn Port>>);

impl Slot {
    fn bind(&mut self, port: &mut dyn Port) {
        let port = NonNull::from(port);
        // SAFETY: docs/spec/runtime/engine.yaml, Entered
        self.0 = Some(unsafe {
            std::mem::transmute::<NonNull<dyn Port + '_>, NonNull<dyn Port + 'static>>(port)
        });
    }

    fn clear(&mut self) {
        self.0 = None;
    }

    pub(crate) fn port<'a>(&self) -> Option<&'a mut dyn Port> {
        // SAFETY: docs/spec/runtime/engine.yaml, Entered
        self.0.map(|port| unsafe { &mut *port.as_ptr() })
    }
}

pub(crate) fn pinned(lease: &::pack::Lease) -> &'static [u8] {
    // SAFETY: docs/spec/runtime/modules.yaml, Bodies
    unsafe { std::slice::from_raw_parts(lease.as_ptr(), lease.len()) }
}

pub(crate) struct Leaked<T>(NonNull<T>);

impl<T> Leaked<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(NonNull::from(Box::leak(Box::new(value))))
    }

    pub(crate) fn pointer(&self) -> NonNull<T> {
        self.0
    }

    pub(crate) fn as_mut(&mut self) -> &mut T {
        // SAFETY: docs/spec/runtime/engine.yaml, Held
        unsafe { self.0.as_mut() }
    }
}

impl<T> Drop for Leaked<T> {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Held
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

pub(crate) struct Vm {
    rt: NonNull<JSRuntime>,
    ctx: Option<NonNull<JSContext>>,
}

pub(crate) enum Job {
    Idle,
    Ran,
    Threw,
}

impl Vm {
    /// docs/spec/storage/arenas.md, Regions
    pub(crate) fn open(heap: &Heap) -> Option<Self> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let rt = unsafe {
            sys::JS_NewRuntime2(&raw const sys::HOOKS, ptr::from_ref(heap).cast_mut().cast())
        };
        NonNull::new(rt).map(|rt| Self { rt, ctx: None })
    }

    pub(crate) fn install_atoms(&self, atoms: &'static [u8]) -> bool {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_InstallPackAtoms(self.rt.as_ptr(), atoms.as_ptr(), atoms.len()) == 0 }
    }

    /// docs/spec/runtime/engine.yaml, Intrinsics
    pub(crate) fn context(&mut self, state: NonNull<State>) -> Option<&'static Context> {
        let rt = self.rt.as_ptr();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let ctx = unsafe {
            let ctx = NonNull::new(sys::JS_NewContextRaw(rt))?;
            let at = ctx.as_ptr();
            self.ctx = Some(ctx);
            let failed = sys::JS_AddIntrinsicBaseObjects(at) != 0
                || sys::JS_AddIntrinsicDate(at) != 0
                || sys::JS_AddIntrinsicRegExp(at) != 0
                || sys::JS_AddIntrinsicJSON(at) != 0
                || sys::JS_AddIntrinsicProxy(at) != 0
                || sys::JS_AddIntrinsicMapSet(at) != 0
                || sys::JS_AddIntrinsicTypedArrays(at) != 0
                || sys::JS_AddIntrinsicPromise(at) != 0
                || sys::JS_AddIntrinsicDOMException(at) != 0
                || sys::JS_AddIntrinsicAToB(at) != 0;
            if failed {
                return None;
            }
            let opaque: *mut c_void = state.as_ptr().cast();
            sys::JS_SetContextOpaque(at, opaque);
            sys::JS_SetModuleLoaderFunc(rt, None, Some(load), ptr::null_mut());
            sys::JS_SetInterruptHandler(rt, Some(interrupt), opaque);
            sys::JS_SetPackRefusal(rt, Some(unreadable));
            sys::JS_SetHostPromiseRejectionTracker(rt, Some(track), opaque);
            ctx
        };
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        Some(unsafe { Context::lent(ctx.as_ptr()) })
    }

    pub(crate) fn update_stack_top(&self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_UpdateStackTop(self.rt.as_ptr()) };
    }

    pub(crate) fn run_gc(&self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_RunGC(self.rt.as_ptr()) };
    }

    pub(crate) fn run_job(&self) -> Job {
        let mut ctx = ptr::null_mut();
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        match unsafe { sys::JS_ExecutePendingJob(self.rt.as_ptr(), &raw mut ctx) } {
            0 => Job::Idle,
            1.. => Job::Ran,
            ..0 => Job::Threw,
        }
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            if let Some(ctx) = self.ctx.take() {
                sys::JS_FreeContext(ctx.as_ptr());
            }
            sys::JS_FreeRuntime(self.rt.as_ptr());
        }
    }
}

/// docs/spec/runtime/engine.yaml, Compiled
#[cfg(feature = "compile")]
pub(crate) trait Imports {
    fn import(&self, ctx: &Context, name: &str) -> Option<Module>;
}

/// docs/spec/runtime/engine.yaml, Compiled
#[cfg(feature = "compile")]
pub(crate) fn compiling<T>(imports: &dyn Imports, work: impl FnOnce(&Context) -> T) -> Option<T> {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let rt = NonNull::new(unsafe { sys::JS_NewRuntime() })?;
    let opaque: *mut c_void = ptr::from_ref(&imports).cast_mut().cast();
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let ctx = unsafe {
        sys::JS_SetModuleLoaderFunc(rt.as_ptr(), None, Some(import), opaque);
        NonNull::new(sys::JS_NewContext(rt.as_ptr()))
    };
    let done = ctx.map(|ctx| {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let done = work(unsafe { Context::lent(ctx.as_ptr()) });
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeContext(ctx.as_ptr()) };
        done
    });
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeRuntime(rt.as_ptr()) };
    done
}

#[cfg(feature = "compile")]
unsafe extern "C" fn import(
    ctx: *mut JSContext,
    name: *const c_char,
    opaque: *mut c_void,
) -> *mut JSModuleDef {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let (ctx, name, imports) = unsafe {
        (
            Context::lent(ctx),
            CStr::from_ptr(name),
            *opaque.cast::<&dyn Imports>(),
        )
    };
    name.to_str()
        .ok()
        .and_then(|name| imports.import(ctx, name))
        .map_or(ptr::null_mut(), |module| module.0.as_ptr())
}

/// docs/spec/runtime/engine.yaml, Compiled
#[cfg(feature = "compile")]
pub(crate) struct PackWriter<'c> {
    ctx: &'c Context,
    raw: NonNull<sys::JSPackWriter>,
}

#[cfg(feature = "compile")]
impl<'c> PackWriter<'c> {
    pub(crate) fn open(ctx: &'c Context) -> Option<Self> {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        NonNull::new(unsafe { sys::JS_NewPackWriter(ctx.ptr()) }).map(|raw| Self { ctx, raw })
    }

    pub(crate) fn module(&mut self, module: Module, strip_source: bool) -> Option<Vec<u8>> {
        let flags = if strip_source {
            sys::JS_WRITE_OBJ_STRIP_SOURCE
        } else {
            0
        };
        let mut size = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let bytes = unsafe {
            sys::JS_PackWriteObject(
                self.raw.as_ptr(),
                &raw mut size,
                JSValue::module(module.0.as_ptr()),
                flags,
            )
        };
        self.copied(bytes, size)
    }

    pub(crate) fn atoms(&mut self) -> Option<Vec<u8>> {
        let mut size = 0;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        let bytes = unsafe { sys::JS_PackWriteAtoms(self.raw.as_ptr(), &raw mut size) };
        self.copied(bytes, size)
    }

    fn copied(&self, bytes: *mut u8, size: usize) -> Option<Vec<u8>> {
        (!bytes.is_null()).then(|| {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                let copied = std::slice::from_raw_parts(bytes, size).to_vec();
                sys::js_free(self.ctx.ptr(), bytes.cast());
                copied
            }
        })
    }
}

#[cfg(feature = "compile")]
impl Drop for PackWriter<'_> {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreePackWriter(self.raw.as_ptr()) };
    }
}

/// docs/spec/runtime/engine.yaml, Patched
#[cfg(feature = "compile")]
pub(crate) fn version() -> &'static str {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { CStr::from_ptr(sys::JS_GetVersion()) }
        .to_str()
        .unwrap_or_default()
}

// SAFETY: docs/spec/runtime/engine.yaml, Entered
unsafe impl Send for crate::Engine {}
