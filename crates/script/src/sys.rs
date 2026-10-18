//! The part of QuickJS-ng's C API (`quickjs/quickjs.h`) the engine calls, declared by hand: the
//! header's 64-bit `JSValue` (a payload word and a tag word, never NaN-boxed) and the functions
//! it exports. The header's `static inline` helpers are the `JSValue` methods below.

use std::ffi::{c_char, c_int, c_void};

// QuickJS NaN-boxes a value where pointers are narrower than 64 bits, a layout this file does not
// declare; the browser module's build settles which one it takes.
const _: () = assert!(
    size_of::<usize>() == 8,
    "the JSValue declared here is the 64-bit one"
);

pub(crate) enum JSRuntime {}
pub(crate) enum JSContext {}
pub(crate) enum JSModuleDef {}
pub(crate) type JSAtom = u32;

pub(crate) const JS_TAG_BIG_INT: i64 = -9;
pub(crate) const JS_TAG_STRING: i64 = -7;
pub(crate) const JS_TAG_STRING_ROPE: i64 = -6;
pub(crate) const JS_TAG_MODULE: i64 = -3;
pub(crate) const JS_TAG_OBJECT: i64 = -1;
pub(crate) const JS_TAG_INT: i64 = 0;
pub(crate) const JS_TAG_BOOL: i64 = 1;
pub(crate) const JS_TAG_NULL: i64 = 2;
pub(crate) const JS_TAG_UNDEFINED: i64 = 3;
pub(crate) const JS_TAG_EXCEPTION: i64 = 6;
pub(crate) const JS_TAG_SHORT_BIG_INT: i64 = 7;
pub(crate) const JS_TAG_FLOAT64: i64 = 8;

pub(crate) const JS_PROP_CONFIGURABLE_WRITABLE: c_int = 0b011;
pub(crate) const JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE: c_int = 0b111;
pub(crate) const JS_GPN_STRING_MASK: c_int = 1;
pub(crate) const JS_GPN_ENUM_ONLY: c_int = 1 << 4;
pub(crate) const JS_CFUNC_GENERIC: c_int = 0;
pub(crate) const JS_CFUNC_GENERIC_MAGIC: c_int = 1;
pub(crate) const JS_CFUNC_CONSTRUCTOR_OR_FUNC: c_int = 4;
pub(crate) const JS_READ_OBJ_BYTECODE: c_int = 1;
#[cfg(feature = "compile")]
pub(crate) const JS_WRITE_OBJ_BYTECODE: c_int = 1;
#[cfg(feature = "compile")]
pub(crate) const JS_EVAL_TYPE_MODULE: c_int = 1;
#[cfg(feature = "compile")]
pub(crate) const JS_EVAL_FLAG_COMPILE_ONLY: c_int = 1 << 5;
pub(crate) const JS_PROMISE_PENDING: c_int = 0;
pub(crate) const JS_PROMISE_FULFILLED: c_int = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) union Payload {
    pub(crate) int32: i32,
    pub(crate) float64: f64,
    pub(crate) ptr: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct JSValue {
    pub(crate) u: Payload,
    pub(crate) tag: i64,
}

impl JSValue {
    pub(crate) const NULL: Self = Self::int(JS_TAG_NULL, 0);
    pub(crate) const UNDEFINED: Self = Self::int(JS_TAG_UNDEFINED, 0);
    pub(crate) const FALSE: Self = Self::int(JS_TAG_BOOL, 0);
    pub(crate) const TRUE: Self = Self::int(JS_TAG_BOOL, 1);
    pub(crate) const EXCEPTION: Self = Self::int(JS_TAG_EXCEPTION, 0);

    const fn int(tag: i64, int32: i32) -> Self {
        Self {
            u: Payload { int32 },
            tag,
        }
    }

    /// A number as QuickJS normalizes one: an integral value that fits 32 bits (and is not -0)
    /// as an integer, every other as a float.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::float_cmp,
        reason = "the truncation is the test: an i32 that converts back equal is exact"
    )]
    pub(crate) fn number(value: f64) -> Self {
        let int = value as i32;
        if f64::from(int) == value && !(int == 0 && value.is_sign_negative()) {
            Self::int(JS_TAG_INT, int)
        } else {
            Self {
                u: Payload { float64: value },
                tag: JS_TAG_FLOAT64,
            }
        }
    }

    #[cfg(feature = "compile")]
    pub(crate) fn module(definition: *mut JSModuleDef) -> Self {
        Self {
            u: Payload {
                ptr: definition.cast(),
            },
            tag: JS_TAG_MODULE,
        }
    }

    pub(crate) fn tag(self) -> i64 {
        self.tag
    }

    pub(crate) fn is_exception(self) -> bool {
        self.tag == JS_TAG_EXCEPTION
    }

    pub(crate) fn is_object(self) -> bool {
        self.tag == JS_TAG_OBJECT
    }

    pub(crate) fn is_undefined(self) -> bool {
        self.tag == JS_TAG_UNDEFINED
    }

    pub(crate) fn is_string(self) -> bool {
        self.tag == JS_TAG_STRING || self.tag == JS_TAG_STRING_ROPE
    }

    pub(crate) fn int32(self) -> i32 {
        // SAFETY: read only for a value tagged as an integer, a boolean or a short bigint, each of
        // which QuickJS writes as `int32`; any 32-bit pattern is a valid `i32`.
        unsafe { self.u.int32 }
    }

    pub(crate) fn float64(self) -> f64 {
        // SAFETY: read only for a value tagged as a float, which QuickJS writes as `float64`; any
        // 64-bit pattern is a valid `f64`.
        unsafe { self.u.float64 }
    }

    pub(crate) fn ptr(self) -> *mut c_void {
        // SAFETY: read only for a value tagged as a reference-counted kind (module, object), which
        // QuickJS writes as `ptr`.
        unsafe { self.u.ptr }
    }
}

#[repr(C)]
pub(crate) struct JSPropertyEnum {
    pub(crate) is_enumerable: bool,
    pub(crate) atom: JSAtom,
}

#[cfg(feature = "heap")]
#[repr(C)]
pub(crate) struct JSMallocFunctions {
    pub(crate) calloc: Option<unsafe extern "C" fn(*mut c_void, usize, usize) -> *mut c_void>,
    pub(crate) malloc: Option<unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void>,
    pub(crate) free: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    pub(crate) realloc:
        Option<unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void>,
    pub(crate) usable: Option<unsafe extern "C" fn(*const c_void) -> usize>,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct JSMemoryUsage {
    pub(crate) malloc_size: i64,
    pub(crate) malloc_limit: i64,
    pub(crate) memory_used_size: i64,
    pub(crate) malloc_count: i64,
    pub(crate) memory_used_count: i64,
    pub(crate) rest: [i64; 21],
}

pub(crate) type JSCFunction =
    unsafe extern "C" fn(*mut JSContext, JSValue, c_int, *mut JSValue) -> JSValue;
pub(crate) type JSCFunctionMagic =
    unsafe extern "C" fn(*mut JSContext, JSValue, c_int, *mut JSValue, c_int) -> JSValue;
pub(crate) type JSInterruptHandler = unsafe extern "C" fn(*mut JSRuntime, *mut c_void) -> c_int;
pub(crate) type JSHostPromiseRejectionTracker =
    unsafe extern "C" fn(*mut JSContext, JSValue, JSValue, bool, *mut c_void);
pub(crate) type JSModuleLoader =
    unsafe extern "C" fn(*mut JSContext, *const c_char, *mut c_void) -> *mut JSModuleDef;
pub(crate) type JSModuleNormalize =
    unsafe extern "C" fn(*mut JSContext, *const c_char, *const c_char, *mut c_void) -> *mut c_char;
pub(crate) type JSClassID = u32;
pub(crate) type JSClassFinalizer = unsafe extern "C" fn(*mut JSRuntime, JSValue);

/// `JSClassDef`: a class's name and finalizer; the engine's classes set no other hook.
#[repr(C)]
pub(crate) struct JSClassDef {
    pub(crate) class_name: *const c_char,
    pub(crate) finalizer: Option<JSClassFinalizer>,
    pub(crate) gc_mark: *const c_void,
    pub(crate) call: *const c_void,
    pub(crate) exotic: *const c_void,
}

unsafe extern "C" {
    pub(crate) fn JS_GetRuntime(ctx: *mut JSContext) -> *mut JSRuntime;
    pub(crate) fn JS_NewClassID(rt: *mut JSRuntime, pclass_id: *mut JSClassID) -> JSClassID;
    pub(crate) fn JS_NewClass(
        rt: *mut JSRuntime,
        class_id: JSClassID,
        class_def: *const JSClassDef,
    ) -> c_int;
    pub(crate) fn JS_NewObjectClass(ctx: *mut JSContext, class_id: JSClassID) -> JSValue;
    pub(crate) fn JS_SetOpaque(obj: JSValue, opaque: *mut c_void) -> c_int;
    pub(crate) fn JS_GetOpaque(obj: JSValue, class_id: JSClassID) -> *mut c_void;
    pub(crate) fn JS_GetAnyOpaque(obj: JSValue, class_id: *mut JSClassID) -> *mut c_void;
}

unsafe extern "C" {
    #[cfg(any(not(feature = "heap"), feature = "compile"))]
    pub(crate) fn JS_NewRuntime() -> *mut JSRuntime;
    #[cfg(feature = "heap")]
    pub(crate) fn JS_NewRuntime2(
        mf: *const JSMallocFunctions,
        opaque: *mut c_void,
    ) -> *mut JSRuntime;
    pub(crate) fn JS_FreeRuntime(rt: *mut JSRuntime);
    pub(crate) fn JS_UpdateStackTop(rt: *mut JSRuntime);
    pub(crate) fn JS_RunGC(rt: *mut JSRuntime);
    pub(crate) fn JS_ComputeMemoryUsage(rt: *mut JSRuntime, usage: *mut JSMemoryUsage);
    pub(crate) fn JS_SetModuleLoaderFunc(
        rt: *mut JSRuntime,
        normalize: Option<JSModuleNormalize>,
        loader: Option<JSModuleLoader>,
        opaque: *mut c_void,
    );
    pub(crate) fn JS_ExecutePendingJob(rt: *mut JSRuntime, pctx: *mut *mut JSContext) -> c_int;
    pub(crate) fn JS_SetInterruptHandler(
        rt: *mut JSRuntime,
        cb: Option<JSInterruptHandler>,
        opaque: *mut c_void,
    );
    pub(crate) fn JS_GetInterruptCounter(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_SetHostPromiseRejectionTracker(
        rt: *mut JSRuntime,
        cb: Option<JSHostPromiseRejectionTracker>,
        opaque: *mut c_void,
    );
    #[cfg(feature = "compile")]
    pub(crate) fn JS_GetVersion() -> *const c_char;

    pub(crate) fn JS_NewContextRaw(rt: *mut JSRuntime) -> *mut JSContext;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_NewContext(rt: *mut JSRuntime) -> *mut JSContext;
    pub(crate) fn JS_FreeContext(ctx: *mut JSContext);
    pub(crate) fn JS_AddIntrinsicBaseObjects(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicEval(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicDate(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicRegExp(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicJSON(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicProxy(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicMapSet(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicTypedArrays(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicPromise(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicDOMException(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_AddIntrinsicAToB(ctx: *mut JSContext) -> c_int;
    pub(crate) fn JS_SetContextOpaque(ctx: *mut JSContext, opaque: *mut c_void);
    pub(crate) fn JS_GetContextOpaque(ctx: *mut JSContext) -> *mut c_void;

    pub(crate) fn JS_FreeValue(ctx: *mut JSContext, v: JSValue);
    pub(crate) fn JS_DupValue(ctx: *mut JSContext, v: JSValue) -> JSValue;
    pub(crate) fn JS_NewAtomLen(ctx: *mut JSContext, s: *const c_char, len: usize) -> JSAtom;
    pub(crate) fn JS_FreeAtom(ctx: *mut JSContext, atom: JSAtom);
    pub(crate) fn JS_NewAtom(ctx: *mut JSContext, s: *const c_char) -> JSAtom;
    pub(crate) fn JS_DeleteProperty(
        ctx: *mut JSContext,
        obj: JSValue,
        prop: JSAtom,
        flags: c_int,
    ) -> c_int;
    pub(crate) fn JS_IsError(v: JSValue) -> bool;
    pub(crate) fn JS_IsProxy(v: JSValue) -> bool;
    pub(crate) fn JS_AtomToCStringLen(
        ctx: *mut JSContext,
        plen: *mut usize,
        atom: JSAtom,
    ) -> *const c_char;
    pub(crate) fn JS_NewStringLen(ctx: *mut JSContext, s: *const c_char, len: usize) -> JSValue;
    pub(crate) fn JS_ToCStringLen2(
        ctx: *mut JSContext,
        plen: *mut usize,
        v: JSValue,
        cesu8: bool,
    ) -> *const c_char;
    pub(crate) fn JS_FreeCString(ctx: *mut JSContext, s: *const c_char);
    pub(crate) fn JS_NewBigInt64(ctx: *mut JSContext, v: i64) -> JSValue;
    pub(crate) fn JS_ToBigInt64(ctx: *mut JSContext, out: *mut i64, v: JSValue) -> c_int;
    pub(crate) fn JS_ToInt32(ctx: *mut JSContext, out: *mut i32, v: JSValue) -> c_int;
    pub(crate) fn JS_ToFloat64(ctx: *mut JSContext, out: *mut f64, v: JSValue) -> c_int;
    pub(crate) fn JS_ToBool(ctx: *mut JSContext, v: JSValue) -> c_int;
    pub(crate) fn JS_NewObject(ctx: *mut JSContext) -> JSValue;
    pub(crate) fn JS_NewObjectFrom(
        ctx: *mut JSContext,
        count: c_int,
        keys: *const JSAtom,
        values: *const JSValue,
    ) -> JSValue;
    pub(crate) fn JS_GetPrototype(ctx: *mut JSContext, v: JSValue) -> JSValue;
    pub(crate) fn JS_IsStrictEqual(ctx: *mut JSContext, a: JSValue, b: JSValue) -> bool;
    pub(crate) fn JS_NewArrayFrom(
        ctx: *mut JSContext,
        count: c_int,
        values: *const JSValue,
    ) -> JSValue;
    pub(crate) fn JS_NewArrayBufferCopy(ctx: *mut JSContext, buf: *const u8, len: usize)
        -> JSValue;
    pub(crate) fn JS_GetArrayBuffer(ctx: *mut JSContext, size: *mut usize, v: JSValue) -> *mut u8;
    pub(crate) fn JS_IsArrayBuffer(v: JSValue) -> bool;
    pub(crate) fn JS_GetTypedArrayType(v: JSValue) -> c_int;
    pub(crate) fn JS_GetTypedArrayBuffer(
        ctx: *mut JSContext,
        v: JSValue,
        byte_offset: *mut usize,
        byte_length: *mut usize,
        bytes_per_element: *mut usize,
    ) -> JSValue;
    pub(crate) fn JS_NewUint8ArrayCopy(ctx: *mut JSContext, buf: *const u8, len: usize) -> JSValue;
    pub(crate) fn JS_IsArray(v: JSValue) -> bool;
    pub(crate) fn JS_IsFunction(ctx: *mut JSContext, v: JSValue) -> bool;
    pub(crate) fn JS_IsPromise(v: JSValue) -> bool;
    pub(crate) fn JS_GetLength(ctx: *mut JSContext, v: JSValue, out: *mut i64) -> c_int;
    pub(crate) fn JS_GetPropertyUint32(ctx: *mut JSContext, v: JSValue, index: u32) -> JSValue;
    pub(crate) fn JS_GetProperty(ctx: *mut JSContext, v: JSValue, atom: JSAtom) -> JSValue;
    pub(crate) fn JS_GetPropertyStr(
        ctx: *mut JSContext,
        v: JSValue,
        name: *const c_char,
    ) -> JSValue;
    pub(crate) fn JS_DefinePropertyValueStr(
        ctx: *mut JSContext,
        v: JSValue,
        name: *const c_char,
        value: JSValue,
        flags: c_int,
    ) -> c_int;
    pub(crate) fn JS_GetOwnPropertyNames(
        ctx: *mut JSContext,
        tab: *mut *mut JSPropertyEnum,
        len: *mut u32,
        v: JSValue,
        flags: c_int,
    ) -> c_int;
    pub(crate) fn JS_FreePropertyEnum(ctx: *mut JSContext, tab: *mut JSPropertyEnum, len: u32);
    pub(crate) fn JS_GetGlobalObject(ctx: *mut JSContext) -> JSValue;
    pub(crate) fn JS_NewCFunction2(
        ctx: *mut JSContext,
        func: JSCFunction,
        name: *const c_char,
        length: c_int,
        proto: c_int,
        magic: c_int,
    ) -> JSValue;
    pub(crate) fn JS_CallConstructor2(
        ctx: *mut JSContext,
        func: JSValue,
        new_target: JSValue,
        argc: c_int,
        argv: *const JSValue,
    ) -> JSValue;
    pub(crate) fn JS_Call(
        ctx: *mut JSContext,
        func: JSValue,
        this: JSValue,
        argc: c_int,
        argv: *const JSValue,
    ) -> JSValue;
    pub(crate) fn JS_Throw(ctx: *mut JSContext, v: JSValue) -> JSValue;
    pub(crate) fn JS_ThrowTypeError(ctx: *mut JSContext, fmt: *const c_char, ...) -> JSValue;
    pub(crate) fn JS_ThrowRangeError(ctx: *mut JSContext, fmt: *const c_char, ...) -> JSValue;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_ThrowReferenceError(ctx: *mut JSContext, fmt: *const c_char, ...) -> JSValue;
    pub(crate) fn JS_ThrowPlainError(ctx: *mut JSContext, fmt: *const c_char, ...) -> JSValue;
    pub(crate) fn JS_ThrowDOMException(
        ctx: *mut JSContext,
        name: *const c_char,
        fmt: *const c_char,
        ...
    ) -> JSValue;
    pub(crate) fn JS_GetException(ctx: *mut JSContext) -> JSValue;
    pub(crate) fn JS_SetUncatchableError(ctx: *mut JSContext, v: JSValue);
    pub(crate) fn JS_ThrowInternalError(ctx: *mut JSContext, fmt: *const c_char, ...) -> JSValue;
    /// `realloc_func` is a `JSReallocArrayBufferDataFunc`, or null for memory QuickJS must not
    /// manage.
    pub(crate) fn JS_NewArrayBuffer(
        ctx: *mut JSContext,
        buf: *mut u8,
        len: usize,
        max_len: usize,
        realloc_func: *const c_void,
        opaque: *mut c_void,
        is_shared: bool,
    ) -> JSValue;
    pub(crate) fn JS_DetachArrayBuffer(ctx: *mut JSContext, v: JSValue);
    pub(crate) fn JS_NewError(ctx: *mut JSContext) -> JSValue;
    pub(crate) fn JS_NewPromiseCapability(ctx: *mut JSContext, funcs: *mut JSValue) -> JSValue;
    pub(crate) fn JS_PromiseState(ctx: *mut JSContext, v: JSValue) -> c_int;
    pub(crate) fn JS_PromiseResult(ctx: *mut JSContext, v: JSValue) -> JSValue;
    pub(crate) fn JS_GetContinuationData(ctx: *mut JSContext) -> JSValue;
    pub(crate) fn JS_SetContinuationData(ctx: *mut JSContext, value: JSValue);
    pub(crate) fn JS_ReadObject(
        ctx: *mut JSContext,
        buf: *const u8,
        len: usize,
        flags: c_int,
    ) -> JSValue;
    pub(crate) fn JS_EvalFunction(ctx: *mut JSContext, v: JSValue) -> JSValue;
    pub(crate) fn JS_ResolveModule(ctx: *mut JSContext, v: JSValue) -> c_int;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_Eval(
        ctx: *mut JSContext,
        input: *const c_char,
        len: usize,
        filename: *const c_char,
        flags: c_int,
    ) -> JSValue;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_WriteObject(
        ctx: *mut JSContext,
        size: *mut usize,
        v: JSValue,
        flags: c_int,
    ) -> *mut u8;
    #[cfg(feature = "compile")]
    pub(crate) fn js_free(ctx: *mut JSContext, ptr: *mut c_void);
}
