use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::rc::Rc;

use ::pack::{Digest, Installed, Manifest, Memory, Place, Section, Source};

use crate::modules::{self, ENGINE};
use crate::port::Now;
use crate::sys::{self, JSContext, JSModuleDef, JSValue};
use crate::{Engine, ScriptError};
use value::Value;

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

/// A pack whose sections the compiler holds in memory beside the ICU data file it links, read
/// by an engine the compiler opens to record what the modules register.
struct Staged {
    manifest: Vec<u8>,
    sections: Vec<(String, Vec<u8>)>,
    icu: (String, PathBuf),
}

impl Place for Staged {
    fn read(&self, _file: &str) -> Result<Vec<u8>, ::pack::Error> {
        Ok(self.manifest.clone())
    }

    fn size(&self, file: &str) -> Result<u64, ::pack::Error> {
        self.open(file, 0)?.size()
    }

    fn open(&self, file: &str, _size: u64) -> Result<Box<dyn Source>, ::pack::Error> {
        if file == self.icu.0 {
            let path = self.icu.1.to_str().unwrap_or_default();
            let size = std::fs::metadata(path)
                .map_err(|_| ::pack::Error::Incomplete(file.to_owned()))?
                .len();
            return Ok(Box::new(::pack::Mapped::open(path, 0, size)?));
        }
        self.sections
            .iter()
            .find(|(held, _)| held == file)
            .map(|(_, bytes)| Box::new(Memory::new(bytes.clone())) as Box<dyn Source>)
            .ok_or_else(|| ::pack::Error::Incomplete(file.to_owned()))
    }
}

impl Compiler {
    /// The `app` and `shim` sections of `sources`, each a module's name and its text, entered at
    /// `entry`, the application's further `items` beside its modules. The modules are evaluated
    /// once here, over the ICU data file `icu`, and what they register is the `app` section's
    /// `functions`, which a device reads instead of asking its engine, as Convex's deployment
    /// records a module's functions when it is pushed rather than at each call.
    pub fn sections(
        entry: &str,
        sources: &[(String, String)],
        items: Vec<(String, Vec<u8>)>,
        icu: &Path,
    ) -> Result<[(&'static str, Vec<u8>); 2], ScriptError> {
        let modules = Self::compile(sources)?;
        if !modules.iter().any(|(name, _)| name == entry) {
            return Err(ScriptError::load(format!("no entry module {entry}")));
        }
        let staged = modules::encode(entry, modules.clone(), items.clone(), None)?;
        let functions = Self::functions(staged, icu)?;
        Self::validators(&functions)?;
        modules::encode(entry, modules, items, Some(functions))
    }

    /// Refuses the pack whose `functions` declare a validator a deployment refuses to analyze.
    fn validators(functions: &[u8]) -> Result<(), ScriptError> {
        let Ok(Value::Array(described)) = Value::decode(functions) else {
            return Err(ScriptError::pack(
                "functions described in a shape the compiler does not read",
            ));
        };
        for item in &described {
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
            for (field, export) in [("args", "exportArgs"), ("returns", "exportReturns")] {
                if let Some(text) = item.get(field).and_then(Value::as_str) {
                    modules::validator(name, export, text)?;
                }
            }
        }
        Ok(())
    }

    /// What the pack of the `app` and `shim` sections `staged` registers once its modules have
    /// evaluated, at a fixed clock and seed.
    fn functions(staged: [(&'static str, Vec<u8>); 2], icu: &Path) -> Result<Vec<u8>, ScriptError> {
        let failed = |error: ::pack::Error| ScriptError::load(error.to_string());
        let mut sections = Vec::with_capacity(staged.len());
        let mut files = Vec::with_capacity(staged.len());
        for (name, bytes) in staged {
            let size =
                u64::try_from(bytes.len()).map_err(|_| ScriptError::pack("a long section"))?;
            let section = Section::new(name, Digest::of(&bytes), size)
                .ok_or_else(|| ScriptError::pack("a section's name"))?;
            files.push((section.file(), bytes));
            sections.push(section);
        }
        let size = std::fs::metadata(icu)
            .map_err(|error| ScriptError::load(format!("{}: {error}", icu.display())))?
            .len();
        let icu_section = Section::new("icu", ::icu::DATA, size)
            .ok_or_else(|| ScriptError::pack("no icu section"))?;
        let icu_file = icu_section.file();
        sections.push(icu_section);
        let manifest =
            Manifest::new(ENGINE, Digest([0; 32]), Digest([0; 32]), sections).map_err(failed)?;
        let place = Staged {
            manifest: manifest.encode(),
            sections: files,
            icu: (icu_file, icu.to_path_buf()),
        };
        let pack = Installed::open(Rc::new(place), "manifest", &ENGINE).map_err(failed)?;
        let now = Now {
            wall_ms: 0.0,
            mono_ms: 0.0,
        };
        Engine::open(pack, now, [0; 16])?.functions()
    }

    /// Each of `sources` compiled: its name and its bytecode, the shim's modules first, each written
    /// against one atom table, which follows them as the item [`modules::ATOMS`], indexed by text.
    /// A device installs the table before any other atom, reserving each atom's index and interning
    /// one the first time it is named, so every atom a module names is the runtime's own and a
    /// function's bytecode, line table, call sites and source are used where the pack holds them;
    /// the shim's atoms come first, so its section is the same in every pack.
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
        let shim = |name: &str| {
            name.strip_prefix(modules::SHIM)
                .is_some_and(|rest| rest.starts_with('/'))
        };
        let mut order: Vec<usize> = (0..held.sources.len()).collect();
        order.sort_by_key(|at| !shim(&held.sources[*at].0));
        // SAFETY: the context is live and holds every module compiled above; each buffer the
        // writer answers is copied and freed once, and the writer is freed.
        unsafe {
            let writer = sys::JS_NewPackWriter(ctx);
            if writer.is_null() {
                return Err(ScriptError::engine("no pack writer"));
            }
            let mut modules = Vec::with_capacity(order.len() + 1);
            let mut written = Ok(());
            for at in order {
                let (name, _) = &held.sources[at];
                let Some(definition) = held.compiled[at] else {
                    continue;
                };
                let flags = if shim(name) {
                    sys::JS_WRITE_OBJ_STRIP_SOURCE
                } else {
                    0
                };
                let mut size = 0;
                let value = JSValue::module(definition);
                let bytes = sys::JS_PackWriteObject(writer, &raw mut size, value, flags);
                if bytes.is_null() {
                    written = Err(ScriptError::load(message(ctx)));
                    break;
                }
                modules.push((
                    name.clone(),
                    std::slice::from_raw_parts(bytes, size).to_vec(),
                ));
                sys::js_free(ctx, bytes.cast());
            }
            if written.is_ok() {
                let mut size = 0;
                let bytes = sys::JS_PackWriteAtoms(writer, &raw mut size);
                if bytes.is_null() {
                    written = Err(ScriptError::engine("no atom table"));
                } else {
                    let atoms = std::slice::from_raw_parts(bytes, size).to_vec();
                    modules.push((modules::ATOMS.to_owned(), atoms));
                    sys::js_free(ctx, bytes.cast());
                }
            }
            sys::JS_FreePackWriter(writer);
            written.map(|()| modules)
        }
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
#[optimize(size)]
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
