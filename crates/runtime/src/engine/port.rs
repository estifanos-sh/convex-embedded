use super::runs::{Awaited, Coded, Deferred};
use super::{made, raise, scripted, texted};
use crate::disclosure::Disclosure;
use crate::native::{Call, Entry, Fault, entry};
use crate::port::{Answer, Answered, Port, Rejected};
use crate::value::{Context, Held, Thrown};

/// docs/spec/runtime/engine.yaml, Port
pub(crate) const PORT: &[Entry] = &[
    entry(c"read", 2, read),
    entry(c"write", 2, write),
    entry(c"effect", 2, effect),
    entry(c"sync", 2, sync),
];

/// docs/spec/runtime/engine.yaml, Port
type Ported<'p> = (u32, &'p mut dyn Port, Vec<u8>);

/// docs/spec/runtime/engine.yaml, Port
pub(crate) fn refused<'c>(ctx: &'c Context, rejected: &Rejected<'_>) -> Held<'c> {
    let string = |text: &str| made(ctx, ctx.string(text));
    let kept = rejected.data.and_then(|data| {
        let placeholder = scripted(ctx, |script| &script.placeholder);
        ctx.state().builder.build(ctx, data, &placeholder).ok()
    });
    let name = rejected.name.unwrap_or("Error");
    // docs/spec/errors/names.yaml, Embedded, Convex
    let value = if let Some(code) = rejected.code.filter(|_| name != "Error") {
        let data = made(ctx, ctx.object());
        data.set(c"code", string(code));
        if let Some(refusal) = rejected.refusal {
            data.set(c"refusal", string(refusal));
        }
        if let Some(kept) = kept {
            data.set(c"data", kept);
        }
        let message = string(rejected.message);
        let refused = scripted(ctx, |script| &script.refused);
        let Ok(built) = refused.call(&ctx.undefined(), [&message, &data]) else {
            return ctx.exception();
        };
        built
    } else {
        let value = made(ctx, ctx.error(rejected.message));
        value.define(c"name", string(name));
        if let Some(kept) = kept {
            value.define(c"data", kept);
        }
        value
    };
    if let Some(code) = rejected.code {
        // docs/spec/errors/codes.yaml, Rethrown
        let message = (!rejected.message.is_empty()).then(|| value.property(c"message"));
        let state = ctx.state();
        state.runs.code(
            state.segment.run,
            Coded {
                error: value.dup().keep(),
                message: message.map(Held::keep),
                name: name.into(),
                code: code.into(),
                refusal: rejected
                    .refusal
                    .filter(|refusal| !refusal.is_empty())
                    .map(Into::into),
            },
        );
    }
    value
}

/// docs/spec/runtime/engine.yaml, Port, Ended
fn live<'p>(ctx: &Context) -> Option<&'p mut dyn Port> {
    let state = ctx.state();
    state.port.port().filter(|_| !state.ended())
}

/// docs/spec/runtime/engine.yaml, Port
fn ported<'p>(call: &Call<'_>) -> Result<Ported<'p>, Fault> {
    let ctx = call.ctx;
    let op = call.arg(0).to_int32()?;
    let Some(port) = live(ctx) else {
        return Err(raise(ctx, "the port is called outside a run").into());
    };
    let mut out = std::mem::take(&mut ctx.state().out);
    if let Err(unspelled) = texted(&call.arg(1), &mut out) {
        ctx.state().out = out;
        return Err(raise(ctx, unspelled.message()).into());
    }
    Ok((op.cast_unsigned(), port, out))
}

/// docs/spec/runtime/engine.yaml, Port
fn replied<'c>(ctx: &'c Context, answer: Answer<'_>) -> Result<Held<'c>, Held<'c>> {
    match answer {
        Ok(answered) => built(ctx, &answered).ok_or_else(|| {
            made(
                ctx,
                ctx.error("the port answered bytes that are not a value"),
            )
        }),
        Err(rejected) => Err(refused(ctx, &rejected)),
    }
}

/// docs/spec/runtime/engine.yaml, Port, Batched
fn batched<'c>(ctx: &'c Context, answered: Result<Held<'c>, Held<'c>>) -> Result<Held<'c>, Fault> {
    let (promise, [resolve, reject]) = ctx.promise()?;
    let (settle, value) = match answered {
        Ok(value) => (resolve, value),
        Err(thrown) => (reject, thrown),
    };
    ctx.state().runs.defer(Deferred {
        settle: settle.keep(),
        value: value.keep(),
    });
    Ok(promise)
}

/// docs/spec/runtime/engine.yaml, Port, Built; docs/spec/fields/disclosure.yaml, Accessors
fn built<'c>(ctx: &'c Context, answered: &Answered<'_>) -> Option<Held<'c>> {
    let placeholder = scripted(ctx, |script| &script.placeholder);
    let build = |bytes: &[u8]| ctx.state().builder.build(ctx, bytes, &placeholder).ok();
    let value = build(answered.value)?;
    if let Some(row) = answered.row {
        value.set(c"row", build(row)?);
    }
    if let Some((handed, under)) = answered.handed
        && Disclosure::hand(ctx, &value, handed, under).is_err()
    {
        return None;
    }
    Some(value)
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
pub(crate) fn asked<'c>(ctx: &'c Context, op: u32, args: &[u8]) -> Result<Held<'c>, Thrown> {
    let Some(port) = live(ctx) else {
        return Err(raise(ctx, "the port is called outside a run"));
    };
    match port.read(op, args) {
        Ok(answered) => {
            let placeholder = scripted(ctx, |script| &script.placeholder);
            ctx.state()
                .builder
                .build(ctx, answered.value, &placeholder)
                .map_err(|_| raise(ctx, "the port answered bytes that are not a value"))
        }
        Err(rejected) => Err(ctx.throw(refused(ctx, &rejected))),
    }
}

fn read<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let (op, port, out) = ported(call)?;
    let answered = replied(ctx, port.read(op, &out));
    ctx.state().out = out;
    batched(ctx, answered)
}

fn write<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let (op, port, out) = ported(call)?;
    let answered = replied(ctx, port.write(op, &out));
    ctx.state().out = out;
    batched(ctx, answered)
}

fn sync<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let (op, port, out) = ported(call)?;
    let answered = replied(ctx, port.read(op, &out));
    ctx.state().out = out;
    answered.map_err(|thrown| ctx.throw(thrown).into())
}

/// docs/spec/runtime/engine.yaml, Port
fn effect<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    let (op, port, out) = ported(call)?;
    ctx.state().out = out;
    let (promise, [resolve, reject]) = ctx.promise()?;
    let state = ctx.state();
    let id = state.runs.reserve();
    match port.effect(op, &state.out, id) {
        Ok(()) => {
            state.runs.wait(
                id,
                Awaited {
                    run: state.segment.run,
                    resolve: resolve.keep(),
                    reject: reject.keep(),
                },
            );
            Ok(promise)
        }
        Err(rejected) => {
            drop((promise, resolve, reject));
            Err(ctx.throw(refused(ctx, &rejected)).into())
        }
    }
}
