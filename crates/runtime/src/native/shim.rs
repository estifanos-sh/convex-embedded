//! docs/spec/runtime/engine.yaml, Chunks

use std::ffi::c_int;

use super::{Call, Entry, Fault, Text, entry};
use crate::engine::state;
use crate::modules;
use crate::sys::{self, JSAtom, JSContext, JSLazy, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"chunk", 1, chunk),
    entry(c"held", 1, held),
    entry(c"lazy", 3, lazy),
    entry(c"read", 2, read),
    entry(c"roots", 1, roots),
];

/// docs/spec/runtime/engine.yaml, Chunks
#[repr(C)]
struct Lazy {
    /// docs/spec/runtime/engine.yaml, Chunks
    lazy: JSLazy,
    chunk: String,
}

/// docs/spec/runtime/engine.yaml, Chunks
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

    /// docs/spec/runtime/engine.yaml, Chunks
    pub(crate) fn close(&mut self, ctx: *mut JSContext) {
        for (_, namespace) in self.evaluated.drain(..) {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, namespace) };
        }
    }
}

/// docs/spec/runtime/engine.yaml, Chunks
fn chunk(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let name = call.text(0)?;
    let namespace = namespace(call.ctx, name.str())?;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    Ok(unsafe { sys::JS_DupValue(call.ctx, namespace) })
}

/// docs/spec/runtime/engine.yaml, Chunks
fn held(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let name = call.text(0)?;
    let ctx = call.ctx;
    Ok(state(ctx)
        .natives
        .shim
        .evaluated
        .iter()
        .find(|(held, _)| held == name.str())
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        .map_or(JSValue::UNDEFINED, |(_, namespace)| unsafe {
            sys::JS_DupValue(ctx, *namespace)
        }))
}

/// docs/spec/sync/pages.yaml, Unreturned
fn read(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let root = call.text(1)?;
    Ok(crate::disclosure::read(call.ctx, call.arg(0), root.str()))
}

/// docs/spec/sync/pages.yaml, Unreturned
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn roots(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    Ok(crate::disclosure::roots(call.ctx, call.arg(0)))
}

/// docs/spec/runtime/engine.yaml, Chunks
fn lazy(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let object = call.arg(0);
    let chunk = call.text(1)?.str().to_owned();
    let names = call.arg(2);
    let mut count = 0;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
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
        // SAFETY: docs/spec/runtime/engine.yaml, Chunks, Freed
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
                return Err(Fault::Thrown);
            }
        }
    }
    Ok(JSValue::UNDEFINED)
}

/// docs/spec/runtime/engine.yaml, Chunks
unsafe extern "C" fn init(
    ctx: *mut JSContext,
    _object: JSValue,
    prop: JSAtom,
    lazy: *mut JSLazy,
) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Chunks, Freed
    let chunk = unsafe { (*lazy.cast::<Lazy>()).chunk.clone() };
    match namespace(ctx, &chunk) {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        Ok(namespace) => unsafe { sys::JS_GetProperty(ctx, namespace, prop) },
        Err(fault) => fault.throw(ctx),
    }
}

/// docs/spec/runtime/engine.yaml, Chunks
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
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let namespace = unsafe {
        let module = sys::JS_ReadObject(ctx, code.as_ptr(), code.len(), sys::JS_READ_OBJ_BYTECODE);
        if module.is_exception() {
            return Err(Fault::Thrown);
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
            return Err(Fault::Thrown);
        }
        // docs/spec/runtime/engine.yaml, Chunks
        let settled: c_int = sys::JS_PromiseState(ctx, evaluated);
        if settled != sys::JS_PROMISE_FULFILLED {
            let reason = sys::JS_PromiseResult(ctx, evaluated);
            sys::JS_FreeValue(ctx, evaluated);
            sys::JS_Throw(ctx, reason);
            return Err(Fault::Thrown);
        }
        sys::JS_FreeValue(ctx, evaluated);
        sys::JS_GetModuleNamespace(ctx, definition)
    };
    if namespace.is_exception() {
        return Err(Fault::Thrown);
    }
    state(ctx)
        .natives
        .shim
        .evaluated
        .push((name.to_owned(), namespace));
    Ok(namespace)
}
