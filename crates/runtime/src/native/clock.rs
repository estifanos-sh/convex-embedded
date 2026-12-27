//! docs/spec/runtime/engine.yaml, Clock

use crate::native::{Call, Entry, Fault, entry};
use crate::value::Held;

pub(crate) const ENTRIES: &[Entry] = &[entry(c"now", 0, now), entry(c"origin", 0, origin)];

/// docs/spec/runtime/engine.yaml, Clock
pub(crate) const DATE: &[Entry] = &[entry(c"now", 0, wall)];

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn now<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    Ok(ctx.number(call.state().monotonic(ctx)))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn origin<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    Ok(ctx.number(call.state().origin()))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn wall<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let ctx = call.ctx;
    Ok(ctx.number(call.state().wall()))
}
