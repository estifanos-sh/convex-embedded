//! docs/spec/runtime/engine.yaml, Entropy; docs/spec/runtime/globals.yaml, Drawn

use crate::engine::draw;
use crate::native::{Call, Entry, Fault, context, entry};
use crate::value::Held;

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"bytes", 1, bytes),
    entry(c"uuid", 0, uuid),
    entry(c"enter", 1, enter),
    entry(c"leave", 1, leave),
];

/// docs/spec/runtime/globals.yaml, Drawn
pub(crate) const MATH: &[Entry] = &[entry(c"random", 0, random)];

/// docs/spec/runtime/engine.yaml, Entropy
const MOST: usize = 65_536;

/// docs/spec/runtime/engine.yaml, Entropy
fn bytes<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let count = call.number(0)?;
    if !(0.0..=f64::from(u32::MAX)).contains(&count) {
        return Err(Fault::range("a byte count out of range"));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the count was checked to be a u32 above"
    )]
    let count = count as usize;
    if count > MOST {
        return Err(Fault::Type(format!(
            "Byte length ({count}) exceeds the number of bytes of entropy available via this API ({MOST})"
        )));
    }
    let mut out = vec![0u8; count];
    draw(call.ctx, &mut |random| random.fill(&mut out));
    Ok(call.ctx.buffer(&out)?)
}

/// docs/spec/runtime/engine.yaml, Entropy
fn uuid<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let mut raw = [0u8; 16];
    draw(call.ctx, &mut |random| random.fill(&mut raw));
    raw[6] = (raw[6] & 0x0f) | 0x40;
    raw[8] = (raw[8] & 0x3f) | 0x80;
    let mut text = String::with_capacity(36);
    for (at, byte) in raw.iter().enumerate() {
        if matches!(at, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
    }
    Ok(call.ctx.string(&text)?)
}

/// docs/spec/runtime/globals.yaml, Drawn
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn random<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let mut unit = 0.0;
    draw(call.ctx, &mut |random| unit = random.unit());
    Ok(call.ctx.number(unit))
}

/// docs/spec/mutations/nested.yaml, Random
fn enter<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let seed = state(call)?;
    let ctx = call.ctx;
    let generator = ctx.buffer(&seed.to_le_bytes())?;
    let stores = context::part(ctx, 0);
    let caller = ctx.continuation();
    context::hold(ctx, &stores, &generator);
    Ok(caller)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn leave<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    call.ctx.set_continuation(&call.arg(0));
    Ok(call.ctx.undefined())
}

/// docs/spec/runtime/engine.yaml, Entropy
fn state(call: &Call<'_>) -> Result<u32, Fault> {
    let state = call.number(0)?;
    if !(0.0..=f64::from(u32::MAX)).contains(&state) || state.fract() != 0.0 {
        return Err(Fault::range("a generator state out of range"));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the state was checked to be a u32 above"
    )]
    Ok(state as u32)
}
