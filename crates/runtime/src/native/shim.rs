//! docs/spec/runtime/engine.yaml, Chunks

use super::{Call, Entry, Fault, entry};
use crate::modules;
use crate::value::{Context, Held, Lazy, PromiseState};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"chunk", 1, chunk),
    entry(c"held", 1, held),
    entry(c"lazy", 3, lazy),
];

/// docs/spec/runtime/engine.yaml, Chunks
pub(crate) struct State {
    pack: Box<dyn ::pack::Pack>,
    evaluated: Vec<(String, Held<'static>)>,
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
    pub(crate) fn close(&mut self) {
        self.evaluated.clear();
    }
}

/// docs/spec/runtime/engine.yaml, Chunks
fn chunk<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let name = call.text(0)?;
    namespace(call.ctx, name.str())
}

/// docs/spec/runtime/engine.yaml, Chunks
fn held<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let name = call.text(0)?;
    let ctx = call.ctx;
    Ok(
        match ctx
            .state()
            .natives
            .shim
            .evaluated
            .iter()
            .find(|(held, _)| held == name.str())
        {
            Some((_, namespace)) => namespace.dup(),
            None => ctx.undefined(),
        },
    )
}

/// docs/spec/runtime/engine.yaml, Chunks
fn lazy<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let object = call.arg(0);
    let chunk = call.text(1)?.str().to_owned();
    let names = call.arg(2);
    if !names.is_array() {
        return Err(unnamed());
    }
    let count = names.length().map_err(|_| unnamed())?;
    let lazy = Lazy::new(chunk);
    let defined = define(&object, &names, count, &lazy);
    call.state().natives.shim.lazies.push(lazy);
    defined?;
    Ok(call.ctx.undefined())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed() -> Fault {
    Fault::kind("lazy takes an array of names")
}

/// docs/spec/runtime/engine.yaml, Chunks
fn define(object: &Held<'_>, names: &Held<'_>, count: i64, lazy: &Lazy) -> Result<(), Fault> {
    let ctx = object.ctx();
    for at in 0..u32::try_from(count).unwrap_or(0) {
        let name = names.index(at)?;
        let text = (!name.is_undefined()).then(|| name.text()).flatten();
        let atom = ctx
            .atom(text.as_ref().map_or_default(crate::value::Text::str))
            .ok_or(Fault::Thrown)?;
        object.define_lazy(&atom, lazy)?;
    }
    Ok(())
}

/// docs/spec/runtime/engine.yaml, Chunks
pub(crate) fn namespace<'c>(ctx: &'c Context, name: &str) -> Result<Held<'c>, Fault> {
    if let Some((_, namespace)) = ctx
        .state()
        .natives
        .shim
        .evaluated
        .iter()
        .find(|(held, _)| held == name)
    {
        return Ok(namespace.dup());
    }
    super::module::linkable(ctx)?;
    let item = format!("{}/{name}.js", modules::SHIM);
    let code = ctx
        .state()
        .leased(&item, |state| {
            modules::module(&mut *state.natives.shim.pack, &item)
        })
        .ok_or_else(|| {
            Fault::device(
                super::module::MISSING,
                format!("the pack holds no chunk {name}"),
            )
        })?;
    let module = ctx.read_bytecode(code)?;
    let Some(definition) = module.module() else {
        return Err(Fault::device(
            super::module::MISSING,
            format!("the chunk {name} is no module"),
        ));
    };
    if ctx.resolve(&module).is_err() {
        drop(module);
        return Err(super::module::unlinked(ctx));
    }
    let evaluated = ctx.evaluate(module)?;
    // docs/spec/runtime/engine.yaml, Chunks
    if evaluated.promise_state() != PromiseState::Fulfilled {
        let reason = evaluated.promise_result();
        drop(evaluated);
        return Err(ctx.throw(reason).into());
    }
    drop(evaluated);
    let namespace = ctx.namespace(definition)?;
    ctx.state()
        .natives
        .shim
        .evaluated
        .push((name.to_owned(), namespace.dup().keep()));
    Ok(namespace)
}
