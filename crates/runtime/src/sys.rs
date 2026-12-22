//! docs/spec/runtime/engine.yaml, Declared

use std::ffi::{c_char, c_int, c_void};

pub(crate) enum JSRuntime {}
pub(crate) enum JSContext {}
pub(crate) enum JSModuleDef {}
pub(crate) enum JSShape {}
pub(crate) type JSAtom = u32;

pub(crate) const JS_TAG_BIG_INT: i64 = -9;
pub(crate) const JS_TAG_SYMBOL: i64 = -8;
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
pub(crate) const JS_PROP_CONFIGURABLE_ENUMERABLE: c_int = 0b101;
pub(crate) const JS_PROP_GETSET: c_int = 1 << 4;
pub(crate) const JS_PROP_ENUMERABLE: c_int = 1 << 2;
pub(crate) const JS_GPN_STRING_MASK: c_int = 1;
pub(crate) const JS_CFUNC_GENERIC: c_int = 0;
pub(crate) const JS_CFUNC_GENERIC_MAGIC: c_int = 1;
pub(crate) const JS_CFUNC_CONSTRUCTOR_OR_FUNC: c_int = 4;
pub(crate) const JS_READ_OBJ_BYTECODE: c_int = 1;
#[cfg(feature = "compile")]
pub(crate) const JS_WRITE_OBJ_STRIP_SOURCE: c_int = 1 << 4;
#[cfg(feature = "compile")]
pub(crate) const JS_EVAL_TYPE_MODULE: c_int = 1;
#[cfg(feature = "compile")]
pub(crate) const JS_EVAL_FLAG_COMPILE_ONLY: c_int = 1 << 5;
pub(crate) const JS_PROMISE_PENDING: c_int = 0;
pub(crate) const JS_PROMISE_FULFILLED: c_int = 1;

#[repr(C)]
pub(crate) struct JSPropertyDescriptor {
    pub(crate) flags: c_int,
    pub(crate) value: JSValue,
    pub(crate) getter: JSValue,
    pub(crate) setter: JSValue,
}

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

    /// docs/spec/runtime/engine.yaml, Declared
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
        // SAFETY: docs/spec/runtime/engine.yaml, Declared
        unsafe { self.u.int32 }
    }

    pub(crate) fn float64(self) -> f64 {
        // SAFETY: docs/spec/runtime/engine.yaml, Declared
        unsafe { self.u.float64 }
    }

    pub(crate) fn ptr(self) -> *mut c_void {
        // SAFETY: docs/spec/runtime/engine.yaml, Declared
        unsafe { self.u.ptr }
    }
}

#[repr(C)]
pub(crate) struct JSPropertyEnum {
    pub(crate) is_enumerable: bool,
    pub(crate) atom: JSAtom,
}

#[repr(C)]
pub(crate) struct JSMallocFunctions {
    pub(crate) calloc: Option<unsafe extern "C" fn(*mut c_void, usize, usize) -> *mut c_void>,
    pub(crate) malloc: Option<unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void>,
    pub(crate) free: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    pub(crate) realloc:
        Option<unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void>,
    pub(crate) usable: Option<unsafe extern "C" fn(*const c_void) -> usize>,
}

pub(crate) type JSCFunction =
    unsafe extern "C" fn(*mut JSContext, JSValue, c_int, *mut JSValue) -> JSValue;
pub(crate) type JSCFunctionMagic =
    unsafe extern "C" fn(*mut JSContext, JSValue, c_int, *mut JSValue, c_int) -> JSValue;
pub(crate) type JSCFunctionData = unsafe extern "C" fn(
    *mut JSContext,
    JSValue,
    c_int,
    *mut JSValue,
    c_int,
    *mut JSValue,
) -> JSValue;
pub(crate) type JSPackRefusal = unsafe extern "C" fn(*mut JSContext, *const c_char);
pub(crate) type JSInterruptHandler = unsafe extern "C" fn(*mut JSRuntime, *mut c_void) -> c_int;
pub(crate) type JSHostPromiseRejectionTracker =
    unsafe extern "C" fn(*mut JSContext, JSValue, JSValue, bool, *mut c_void);
pub(crate) type JSModuleLoader =
    unsafe extern "C" fn(*mut JSContext, *const c_char, *mut c_void) -> *mut JSModuleDef;
pub(crate) type JSModuleNormalize =
    unsafe extern "C" fn(*mut JSContext, *const c_char, *const c_char, *mut c_void) -> *mut c_char;
pub(crate) type JSClassID = u32;
pub(crate) type JSClassFinalizer = unsafe extern "C" fn(*mut JSRuntime, JSValue);

/// docs/spec/runtime/engine.yaml, Declared, Chunks
#[repr(C)]
pub(crate) struct JSLazy {
    pub(crate) init: unsafe extern "C" fn(
        ctx: *mut JSContext,
        obj: JSValue,
        prop: JSAtom,
        lazy: *mut JSLazy,
    ) -> JSValue,
}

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

/// docs/spec/runtime/engine.yaml, Declared
#[cfg(feature = "counters")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Memory {
    pub malloc_size: i64,
    pub malloc_limit: i64,
    pub memory_used_size: i64,
    pub malloc_count: i64,
    pub memory_used_count: i64,
    pub atom_count: i64,
    pub atom_size: i64,
    pub str_count: i64,
    pub str_size: i64,
    pub obj_count: i64,
    pub obj_size: i64,
    pub prop_count: i64,
    pub prop_size: i64,
    pub shape_count: i64,
    pub shape_size: i64,
    pub js_func_count: i64,
    pub js_func_size: i64,
    pub js_func_code_size: i64,
    pub js_func_pc2line_count: i64,
    pub js_func_pc2line_size: i64,
    pub c_func_count: i64,
    pub array_count: i64,
    pub fast_array_count: i64,
    pub fast_array_elements: i64,
    pub binary_object_count: i64,
    pub binary_object_size: i64,
}

unsafe extern "C" {
    #[cfg(feature = "counters")]
    pub(crate) fn JS_ComputeMemoryUsage(rt: *mut JSRuntime, s: *mut Memory);
    #[cfg(feature = "compile")]
    pub(crate) fn JS_NewRuntime() -> *mut JSRuntime;
    pub(crate) fn JS_NewRuntime2(
        mf: *const JSMallocFunctions,
        opaque: *mut c_void,
    ) -> *mut JSRuntime;
    pub(crate) fn JS_FreeRuntime(rt: *mut JSRuntime);
    pub(crate) fn JS_UpdateStackTop(rt: *mut JSRuntime);
    pub(crate) fn JS_RunGC(rt: *mut JSRuntime);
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
    pub(crate) fn JS_GetProxyTarget(ctx: *mut JSContext, proxy: JSValue) -> JSValue;
    pub(crate) fn JS_IsDate(v: JSValue) -> bool;
    pub(crate) fn JS_IsRegExp(v: JSValue) -> bool;
    pub(crate) fn JS_IsMap(v: JSValue) -> bool;
    pub(crate) fn JS_IsSet(v: JSValue) -> bool;
    pub(crate) fn JS_IsWeakMap(v: JSValue) -> bool;
    pub(crate) fn JS_IsWeakSet(v: JSValue) -> bool;
    pub(crate) fn JS_GetClassID(v: JSValue) -> JSClassID;
    pub(crate) fn JS_ToObject(ctx: *mut JSContext, v: JSValue) -> JSValue;
    pub(crate) fn JS_NewSymbol(
        ctx: *mut JSContext,
        description: *const c_char,
        is_global: bool,
    ) -> JSValue;
    pub(crate) fn JS_NewAtomUInt32(ctx: *mut JSContext, n: u32) -> JSAtom;
    pub(crate) fn JS_HasProperty(ctx: *mut JSContext, obj: JSValue, prop: JSAtom) -> c_int;
    pub(crate) fn JS_ValueToAtom(ctx: *mut JSContext, v: JSValue) -> JSAtom;
    pub(crate) fn JS_GetOwnProperty(
        ctx: *mut JSContext,
        desc: *mut JSPropertyDescriptor,
        obj: JSValue,
        prop: JSAtom,
    ) -> c_int;
    pub(crate) fn JS_AtomToString(ctx: *mut JSContext, atom: JSAtom) -> JSValue;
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
    pub(crate) fn JS_GetShapeRef(ctx: *mut JSContext, obj: JSValue, count: c_int) -> *mut JSShape;
    pub(crate) fn JS_FreeShapeRef(ctx: *mut JSContext, sh: *mut JSShape);
    pub(crate) fn JS_GetShapeId(obj: JSValue) -> *const JSShape;
    pub(crate) fn JS_NewObjectFromShapeRef(
        ctx: *mut JSContext,
        sh: *mut JSShape,
        values: *mut JSValue,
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
    pub(crate) fn JS_DefinePropertyValue(
        ctx: *mut JSContext,
        v: JSValue,
        atom: JSAtom,
        value: JSValue,
        flags: c_int,
    ) -> c_int;
    pub(crate) fn JS_DefinePropertyGetSet(
        ctx: *mut JSContext,
        v: JSValue,
        atom: JSAtom,
        getter: JSValue,
        setter: JSValue,
        flags: c_int,
    ) -> c_int;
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
    pub(crate) fn JS_ThrowSyntaxError(ctx: *mut JSContext, fmt: *const c_char, ...) -> JSValue;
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
    pub(crate) fn JS_NewError(ctx: *mut JSContext) -> JSValue;
    pub(crate) fn JS_NewPromiseCapability(ctx: *mut JSContext, funcs: *mut JSValue) -> JSValue;
    pub(crate) fn JS_PromiseThen(
        ctx: *mut JSContext,
        promise: JSValue,
        on_fulfilled: JSValue,
        on_rejected: JSValue,
    ) -> JSValue;
    pub(crate) fn JS_NewCFunctionData(
        ctx: *mut JSContext,
        func: JSCFunctionData,
        length: c_int,
        magic: c_int,
        data_len: c_int,
        data: *mut JSValue,
    ) -> JSValue;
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
    pub(crate) fn JS_GetModuleNamespace(ctx: *mut JSContext, m: *mut JSModuleDef) -> JSValue;
    pub(crate) fn JS_DefineLazyProperty(
        ctx: *mut JSContext,
        obj: JSValue,
        prop: JSAtom,
        lazy: *mut JSLazy,
        flags: c_int,
    ) -> c_int;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_Eval(
        ctx: *mut JSContext,
        input: *const c_char,
        len: usize,
        filename: *const c_char,
        flags: c_int,
    ) -> JSValue;
    #[cfg(feature = "compile")]
    pub(crate) fn js_free(ctx: *mut JSContext, ptr: *mut c_void);
    #[cfg(feature = "compile")]
    pub(crate) fn JS_NewPackWriter(ctx: *mut JSContext) -> *mut JSPackWriter;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_PackWriteObject(
        w: *mut JSPackWriter,
        size: *mut usize,
        v: JSValue,
        flags: c_int,
    ) -> *mut u8;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_PackWriteAtoms(w: *mut JSPackWriter, size: *mut usize) -> *mut u8;
    #[cfg(feature = "compile")]
    pub(crate) fn JS_FreePackWriter(w: *mut JSPackWriter);
    pub(crate) fn JS_InstallPackAtoms(rt: *mut JSRuntime, buf: *const u8, len: usize) -> c_int;
    pub(crate) fn JS_SetPackRefusal(rt: *mut JSRuntime, refused: Option<JSPackRefusal>);
}

/// docs/spec/runtime/engine.yaml, Compiled
#[cfg(feature = "compile")]
#[repr(C)]
pub(crate) struct JSPackWriter {
    _private: [u8; 0],
}
