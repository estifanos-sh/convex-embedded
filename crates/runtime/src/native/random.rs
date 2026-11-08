//! `crypto.getRandomValues` and `crypto.randomUUID`, drawn from the run's seeded generator as
//! `Math.random` is: Convex draws them from its per-run seeded generator, so a query's answer
//! stays a function of its inputs.

use crate::native::{entry, Call, Entry, Fault};
use crate::sys::JSValue;

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"bytes", 1, bytes),
    entry(c"uuid", 0, uuid),
    entry(c"enter", 1, enter),
    entry(c"leave", 1, leave),
];

/// The most bytes one call may draw, Convex's (`op_crypto_get_random_values`).
const MOST: usize = 65_536;

/// `bytes(n)`: an `ArrayBuffer` of `n` drawn bytes.
fn bytes(call: &mut Call<'_>) -> Result<JSValue, Fault> {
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
    call.state().random.fill(&mut out);
    Ok(call.buffer(&out))
}

/// `uuid()`: a version 4 UUID of drawn bytes, as `crypto.randomUUID()` spells it.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn uuid(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let mut raw = [0u8; 16];
    call.state().random.fill(&mut raw);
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
    Ok(call.string(&text))
}

/// `enter(seed)`: a nested call's generator, seeded by the word its caller drew at the call as
/// Convex seeds a nested function's (`start_nested_udf`); answers the caller's state, which `leave`
/// restores. The caller's generator moved that one draw whatever the call does, so a replay's caller
/// draws the same after a nested call however many draws it made and whether it threw.
fn enter(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let seed = state(call)?;
    let random = &mut call.state().random;
    let caller = random.state;
    random.state = seed;
    Ok(JSValue::number(f64::from(caller)))
}

/// `leave(state)`: the caller's generator again, as `enter` answered it.
fn leave(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    call.state().random.state = state(call)?;
    Ok(JSValue::UNDEFINED)
}

/// The call's first argument as a generator state.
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
