//! `performance`'s clock for the shim's `Performance`: `now()` and `timeOrigin`, the run's as
//! [`crate::Now`] gives them.

use crate::native::{Call, Entry, Fault};
use crate::sys::JSValue;

pub(crate) const ENTRIES: &[Entry] = &[
    Entry {
        name: c"now",
        length: 0,
        native: now,
    },
    Entry {
        name: c"origin",
        length: 0,
        native: origin,
    },
];

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn now(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    Ok(JSValue::number(call.state().monotonic(ctx)))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn origin(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    Ok(JSValue::number(call.state().origin))
}
