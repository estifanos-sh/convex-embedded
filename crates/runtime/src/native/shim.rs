//! The shim's chunks: modules of the pack's `shim` section the shim does not import, evaluated
//! when their first value is read. Convex's runtime imports `web-streams-polyfill` and
//! `object-inspect` at startup; a device evaluates each only once an application or a global
//! reaches it, and a global it defines is a data property whose value QuickJS computes on its
//! first read, as it computes its own builtins, so no application tells the difference.

use std::ffi::c_int;

use super::{Call, Entry, Fault, Text, entry};
use crate::engine::state;
use crate::modules;
use crate::sys::{self, JSAtom, JSContext, JSLazy, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"chunk", 1, chunk),
    entry(c"held", 1, held),
    entry(c"lazy", 3, lazy),
];

/// One `lazy` call's globals, which the properties it defined point at for the context's life.
#[repr(C)]
struct Lazy {
    /// First, so the `JSLazy` QuickJS hands back is this.
    lazy: JSLazy,
    chunk: String,
}

/// The chunks evaluated so far and the lazy globals defined, for the engine's life.
pub(crate) struct State {
    pack: Box<dyn ::pack::Pack>,
    evaluated: Vec<(String, JSValue)>,
    #[expect(
        clippy::vec_box,
        reason = "each property points at its `Lazy`, which must not move as the vector grows"
    )]
    lazies: Vec<Box<Lazy>>,
}

impl State {
    pub(crate) fn open(pack: Box<dyn ::pack::Pack>) -> Self {
        Self {
            pack,
            evaluated: Vec::new(),
            lazies: Vec::new(),
        }
    }

    /// Frees each chunk's namespace, before the context that made them.
    pub(crate) fn close(&mut self, ctx: *mut JSContext) {
        for (_, namespace) in self.evaluated.drain(..) {
            // SAFETY: each namespace is a reference the state owns, freed once.
            unsafe { sys::JS_FreeValue(ctx, namespace) };
        }
    }
}

/// `chunk(name)`: the namespace of the chunk `shim/<name>.js`, evaluated on its first call.
fn chunk(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let name = call.text(0)?;
    let namespace = namespace(call.ctx, name.str())?;
    // SAFETY: `namespace` is a live value the state holds; the caller takes this reference.
    Ok(unsafe { sys::JS_DupValue(call.ctx, namespace) })
}

/// `held(name)`: the namespace of the chunk `shim/<name>.js` once it has evaluated, `undefined`
/// before, evaluating nothing.
fn held(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let name = call.text(0)?;
    let ctx = call.ctx;
    Ok(state(ctx)
        .natives
        .shim
        .evaluated
        .iter()
        .find(|(held, _)| held == name.str())
        // SAFETY: the namespace is a live value the state holds; the caller takes this reference.
        .map_or(JSValue::UNDEFINED, |(_, namespace)| unsafe {
            sys::JS_DupValue(ctx, *namespace)
        }))
}

/// `lazy(object, chunk, names)`: each of `names` a writable, configurable, non-enumerable
/// property of `object` whose value is the export of that name of `chunk`, read when the
/// property is first read.
fn lazy(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let object = call.arg(0);
    let chunk = call.text(1)?.str().to_owned();
    let names = call.arg(2);
    let mut count = 0;
    // SAFETY: `names` is a live value of the context.
    let array =
        unsafe { sys::JS_IsArray(names) && sys::JS_GetLength(ctx, names, &raw mut count) >= 0 };
    if !array {
        return Err(Fault::kind("lazy takes an array of names"));
    }
    let mut held = Box::new(Lazy {
        lazy: JSLazy { init },
        chunk,
    });
    let pointer: *mut JSLazy = &raw mut held.lazy;
    state(ctx).natives.shim.lazies.push(held);
    for at in 0..u32::try_from(count).unwrap_or(0) {
        // SAFETY: `names` is a live array; the element and the atom made from its text are
        // freed once, and `pointer` stays live in the state as long as the context.
        unsafe {
            let name = sys::JS_GetPropertyUint32(ctx, names, at);
            let text = Text::of(ctx, name);
            let atom = sys::JS_NewAtomLen(ctx, text.str().as_ptr().cast(), text.str().len());
            drop(text);
            sys::JS_FreeValue(ctx, name);
            let defined = sys::JS_DefineLazyProperty(
                ctx,
                object,
                atom,
                pointer,
                sys::JS_PROP_CONFIGURABLE_WRITABLE,
            );
            sys::JS_FreeAtom(ctx, atom);
            if defined < 0 {
                return Err(Fault::Pending);
            }
        }
    }
    Ok(JSValue::UNDEFINED)
}

/// A lazy global's first read: its export of its chunk.
unsafe extern "C" fn init(
    ctx: *mut JSContext,
    _object: JSValue,
    prop: JSAtom,
    lazy: *mut JSLazy,
) -> JSValue {
    // SAFETY: every `JSLazy` the shim defines with is the head of a `Lazy` the state keeps.
    let chunk = unsafe { (*lazy.cast::<Lazy>()).chunk.clone() };
    match namespace(ctx, &chunk) {
        // SAFETY: the namespace is live; the read answers a new reference.
        Ok(namespace) => unsafe { sys::JS_GetProperty(ctx, namespace, prop) },
        Err(fault) => fault.throw(ctx),
    }
}

/// The namespace of the chunk `name`, evaluated on its first use and kept by the state.
fn namespace(ctx: *mut JSContext, name: &str) -> Result<JSValue, Fault> {
    let shim = &mut state(ctx).natives.shim;
    if let Some((_, namespace)) = shim.evaluated.iter().find(|(held, _)| held == name) {
        return Ok(*namespace);
    }
    super::module::linkable(ctx)?;
    let item = format!("{}/{name}.js", modules::SHIM);
    let code = crate::engine::leased(ctx, &item, |held| {
        modules::module(&mut *held.natives.shim.pack, &item)
    })
    .ok_or_else(|| {
        Fault::device(
            super::module::MISSING,
            format!("the pack holds no chunk {name}"),
        )
    })?;
    // SAFETY: the context is live and `code` is the module's bytecode, which its functions use in
    // place while the state keeps it; the module value is taken by `JS_EvalFunction` and the
    // promise it answers is freed once. No borrow of the state is held while the chunk evaluates.
    let namespace = unsafe {
        let module = sys::JS_ReadObject(ctx, code.as_ptr(), code.len(), sys::JS_READ_OBJ_BYTECODE);
        if module.is_exception() {
            return Err(Fault::Pending);
        }
        if module.tag() != sys::JS_TAG_MODULE {
            sys::JS_FreeValue(ctx, module);
            return Err(Fault::device(
                super::module::MISSING,
                format!("the chunk {name} is no module"),
            ));
        }
        let definition = module.ptr().cast();
        if sys::JS_ResolveModule(ctx, module) < 0 {
            sys::JS_FreeValue(ctx, module);
            return Err(super::module::unlinked(ctx));
        }
        let evaluated = sys::JS_EvalFunction(ctx, module);
        if evaluated.is_exception() {
            return Err(Fault::Pending);
        }
        // A chunk awaits nothing: its evaluation settles before `JS_EvalFunction` returns.
        let settled: c_int = sys::JS_PromiseState(ctx, evaluated);
        if settled != sys::JS_PROMISE_FULFILLED {
            let reason = sys::JS_PromiseResult(ctx, evaluated);
            sys::JS_FreeValue(ctx, evaluated);
            sys::JS_Throw(ctx, reason);
            return Err(Fault::Pending);
        }
        sys::JS_FreeValue(ctx, evaluated);
        sys::JS_GetModuleNamespace(ctx, definition)
    };
    if namespace.is_exception() {
        return Err(Fault::Pending);
    }
    state(ctx)
        .natives
        .shim
        .evaluated
        .push((name.to_owned(), namespace));
    Ok(namespace)
}
