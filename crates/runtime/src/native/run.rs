//! docs/spec/runtime/engine.yaml, Ended; docs/spec/runtime/modules.yaml, Kind

use crate::engine::{Abort, Body, Failed, refused};
use crate::native::{Call, Entry, Fault, entry};
use crate::port::{Kind, Rejected};
use crate::value::{Context, Held, Thrown};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"kind", 0, kind),
    entry(c"importing", 0, importing),
    entry(c"fail", 1, end),
    entry(c"unsupported", 1, unsupported),
    entry(c"proxy", 1, proxy),
    entry(c"hold", 2, hold),
    entry(c"held", 1, held),
    entry(c"release", 1, release),
];

fn kind<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let kind = match call.state().segment.kind {
        Kind::Query => "query",
        Kind::Mutation => "mutation",
        Kind::Action => "action",
    };
    Ok(call.ctx.string(kind)?)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn importing<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    Ok(ctx.boolean(call.state().segment.body == Body::Import))
}

/// docs/spec/runtime/engine.yaml, Ended
fn end<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let message = call.text(0)?.str().to_owned();
    Err(Fault::Failed(Abort {
        code: None,
        message,
    }))
}

/// docs/spec/errors/unsupported.yaml, Syscalls; docs/spec/errors/codes.yaml, Forged
fn unsupported<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let message = call.text(0)?;
    let error = refused(
        call.ctx,
        &Rejected {
            name: Some("ConvexEmbeddedError"),
            code: Some("EMBEDDED_UNSUPPORTED"),
            refusal: None,
            message: message.str(),
            data: None,
        },
    );
    Err(call.ctx.throw(error).into())
}

/// docs/spec/runtime/shim.yaml, Timed
fn hold<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let id = call.number(0)?;
    let task = call.arg(1);
    call.state().hold(id, &task);
    Ok(call.ctx.undefined())
}

/// docs/spec/runtime/shim.yaml, Timed
fn held<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let id = call.number(0)?;
    let ctx = call.ctx;
    Ok(call.state().held(ctx, id))
}

/// docs/spec/runtime/shim.yaml, Timed
fn release<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let id = call.number(0)?;
    call.state().release(id);
    Ok(call.ctx.undefined())
}

/// docs/spec/runtime/engine.yaml, Ended
pub(crate) fn fail(ctx: &Context, ending: Abort) -> Thrown {
    ctx.state().segment.end(Failed::Ended(ending));
    ctx.throw_uncatchable()
}

/// docs/spec/runtime/engine.yaml, Ended
pub(crate) fn exceed(ctx: &Context, message: &'static str) -> Thrown {
    ctx.state().segment.end(Failed::Exceeded(message));
    ctx.throw_uncatchable()
}

/// docs/spec/runtime/globals.yaml, Clone
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn proxy<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    Ok(call.ctx.boolean(call.arg(0).is_proxy()))
}
