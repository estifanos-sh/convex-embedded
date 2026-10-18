//! `crypto.getRandomValues` and `crypto.randomUUID`, drawn from the run's seeded generator as
//! `Math.random` is: Convex draws them from its per-run seeded generator, so a query's answer
//! stays a function of its inputs.

use crate::native::{Call, Entry, Fault};
use crate::sys::JSValue;

pub(crate) const ENTRIES: &[Entry] = &[
    Entry {
        name: c"bytes",
        length: 1,
        native: bytes,
    },
    Entry {
        name: c"uuid",
        length: 0,
        native: uuid,
    },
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
