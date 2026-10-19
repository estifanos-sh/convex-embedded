use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

use crate::modules;
use crate::sys::{self, JSContext, JSModuleDef, JSValue};
use crate::ScriptError;

/// Compiles an application's ES modules into a pack: each module once, with its file name and
/// line table kept: `import()` resolves against the calling function's file name and an error's
/// stack names its lines. An application module keeps its source text, so
/// `Function.prototype.toString` answers a function's source, as V8 answers it; a shim module
/// (`shim/…`) keeps none, so a global the shim defines prints as V8's own do, `[native code]`.
pub struct Compiler;

struct Graph<'a> {
    sources: &'a [(String, String)],
    at: HashMap<&'a str, usize>,
    compiled: Vec<Option<*mut JSModuleDef>>,
}

impl Compiler {
    /// The `app` and `shim` sections of `sources`, each a module's name and its text, entered at
    /// `entry`, the application's further `items` beside its modules.
    pub fn sections(
        entry: &str,
        sources: &[(String, String)],
        items: Vec<(String, Vec<u8>)>,
    ) -> Result<[(&'static str, Vec<u8>); 2], ScriptError> {
        let modules = Self::compile(sources)?;
        if !modules.iter().any(|(name, _)| name == entry) {
            return Err(ScriptError::load(format!("no entry module {entry}")));
        }
        modules::encode(entry, modules, items)
    }

    /// Each of `sources` compiled: its name and its bytecode, in the order they were given.
    pub fn compile(sources: &[(String, String)]) -> Result<Vec<(String, Vec<u8>)>, ScriptError> {
        let mut at = HashMap::with_capacity(sources.len());
        for (index, (name, _)) in sources.iter().enumerate() {
            at.entry(name.as_str()).or_insert(index);
        }
        let mut held = Graph {
            sources,
            at,
            compiled: vec![None; sources.len()],
        };
        // SAFETY: the runtime and context are made, used and freed here; the loader's opaque is
        // `held`, which outlives the runtime; every module value is released once its definition,
        // which the context keeps until it is freed, is taken.
        unsafe {
            let rt = sys::JS_NewRuntime();
            if rt.is_null() {
                return Err(ScriptError::engine("no runtime"));
            }
            sys::JS_SetModuleLoaderFunc(rt, None, Some(compile), (&raw mut held).cast());
            let ctx = sys::JS_NewContext(rt);
            let written = Self::write(ctx, &mut held);
            sys::JS_FreeContext(ctx);
            sys::JS_FreeRuntime(rt);
            written
        }
    }

    unsafe fn write(
        ctx: *mut JSContext,
        held: &mut Graph<'_>,
    ) -> Result<Vec<(String, Vec<u8>)>, ScriptError> {
        for (index, (name, _)) in held.sources.iter().enumerate() {
            if held.compiled[index].is_some() || held.at[name.as_str()] != index {
                continue;
            }
            // SAFETY: as in `pack`.
            if unsafe { module(ctx, held, name) }.is_null() {
                // SAFETY: the context holds the exception the compile threw.
                return Err(ScriptError::load(unsafe { message(ctx) }));
            }
        }
        let mut modules = Vec::with_capacity(held.compiled.len());
        for ((name, _), definition) in held.sources.iter().zip(&held.compiled) {
            let Some(definition) = definition else {
                continue;
            };
            let shim = name
                .strip_prefix(modules::SHIM)
                .is_some_and(|rest| rest.starts_with('/'));
            let flags = if shim {
                sys::JS_WRITE_OBJ_BYTECODE | sys::JS_WRITE_OBJ_STRIP_SOURCE
            } else {
                sys::JS_WRITE_OBJ_BYTECODE
            };
            let value = JSValue::module(*definition);
            let mut size = 0;
            // SAFETY: `definition` is a module the context holds; the written buffer is copied and
            // freed once.
            let bytes = unsafe {
                let written = sys::JS_WriteObject(ctx, &raw mut size, value, flags);
                if written.is_null() {
                    return Err(ScriptError::load(message(ctx)));
                }
                let bytes = std::slice::from_raw_parts(written, size).to_vec();
                sys::js_free(ctx, written.cast());
                bytes
            };
            modules.push((name.clone(), bytes));
        }
        Ok(modules)
    }

    /// The QuickJS-ng this crate vendors, as it names itself.
    #[must_use]
    pub fn version() -> &'static str {
        // SAFETY: QuickJS answers a static NUL-terminated string.
        unsafe { CStr::from_ptr(sys::JS_GetVersion()) }
            .to_str()
            .unwrap_or_default()
    }
}

/// Compiles the module `name` from the sources, once.
unsafe fn module(ctx: *mut JSContext, held: &mut Graph<'_>, name: &str) -> *mut JSModuleDef {
    let Some(&index) = held.at.get(name) else {
        let message = format!("an import names {name}, which is no module of the pack");
        if let Ok(message) = CString::new(message) {
            // SAFETY: the context is live; the format names the one NUL-terminated argument.
            unsafe { sys::JS_ThrowReferenceError(ctx, c"%s".as_ptr(), message.as_ptr()) };
        }
        return ptr::null_mut();
    };
    if let Some(definition) = held.compiled[index] {
        return definition;
    }
    let source = &held.sources[index].1;
    let (Ok(file), Ok(text)) = (CString::new(name), CString::new(source.as_str())) else {
        return ptr::null_mut();
    };
    let flags = sys::JS_EVAL_TYPE_MODULE | sys::JS_EVAL_FLAG_COMPILE_ONLY;
    // SAFETY: `text` is NUL-terminated and `len` bytes long; the module value is released once its
    // definition is taken.
    unsafe {
        let value = sys::JS_Eval(ctx, text.as_ptr(), source.len(), file.as_ptr(), flags);
        if value.is_exception() {
            return ptr::null_mut();
        }
        let definition = value.ptr().cast::<JSModuleDef>();
        sys::JS_FreeValue(ctx, value);
        held.compiled[index] = Some(definition);
        definition
    }
}

/// The loader while compiling: QuickJS resolves a module's imports as it compiles it.
unsafe extern "C" fn compile(
    ctx: *mut JSContext,
    name: *const c_char,
    opaque: *mut c_void,
) -> *mut JSModuleDef {
    // SAFETY: the opaque is the compiler's `Graph`, live while it compiles; QuickJS passes a
    // NUL-terminated name.
    let (held, name) = unsafe { (&mut *opaque.cast::<Graph<'_>>(), CStr::from_ptr(name)) };
    let Ok(name) = name.to_str() else {
        return ptr::null_mut();
    };
    // SAFETY: as above.
    unsafe { module(ctx, held, name) }
}

/// The pending exception's message.
#[cold]
#[inline(never)]
unsafe fn message(ctx: *mut JSContext) -> String {
    // SAFETY: the context is live; the exception and its text are freed here.
    unsafe {
        let thrown = sys::JS_GetException(ctx);
        let mut len = 0;
        let text = sys::JS_ToCStringLen2(ctx, &raw mut len, thrown, false);
        let message = if text.is_null() {
            String::from("an exception")
        } else {
            let bytes = std::slice::from_raw_parts(text.cast::<u8>(), len);
            let message = String::from_utf8_lossy(bytes).into_owned();
            sys::JS_FreeCString(ctx, text);
            message
        };
        sys::JS_FreeValue(ctx, thrown);
        message
    }
}
