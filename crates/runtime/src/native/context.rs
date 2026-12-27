//! docs/spec/runtime/engine.yaml, Continued

use crate::native::{Call, Entry, Fault, entry};
use crate::value::{Context, Held, Thrown};

pub(crate) const ENTRIES: &[Entry] = &[entry(c"get", 0, get), entry(c"set", 1, set)];

/// docs/spec/runtime/engine.yaml, Continued
pub(crate) fn part(ctx: &Context, at: u32) -> Held<'_> {
    let slot = ctx.continuation();
    if slot.is_array() {
        slot.index(at).unwrap_or_else(|Thrown| ctx.undefined())
    } else {
        ctx.undefined()
    }
}

/// docs/spec/runtime/engine.yaml, Continued
pub(crate) fn hold(ctx: &Context, stores: &Held<'_>, generator: &Held<'_>) {
    if stores.is_undefined() && generator.is_undefined() {
        ctx.set_continuation(&ctx.undefined());
        return;
    }
    if let Ok(slot) = ctx.tuple([stores.dup(), generator.dup()]) {
        ctx.set_continuation(&slot);
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn get<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    Ok(part(call.ctx, 0))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn set<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let generator = part(call.ctx, 1);
    hold(call.ctx, &call.arg(0), &generator);
    Ok(call.ctx.undefined())
}
