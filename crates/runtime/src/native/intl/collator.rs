//! `Intl.Collator`.

use icu::Strings;

use super::{array, fault, index};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `collator(tag, spec)`: the index of a collator for `tag` (its `co`, `kn` and `kf` keywords
/// resolved) with the options of `spec`, then what it resolved to: whether it ignores
/// punctuation and whether it is numeric (`"1"` or `"0"`), its case first and its sensitivity.
pub(super) fn collator(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let spec = call.text(1)?;
    let (at, answer) = call
        .state()
        .natives
        .intl
        .collator
        .open(tag.str(), spec.str())
        .map_err(fault)?;
    let answer = answer.to_vec();
    Ok(array(
        call,
        &[JSValue::number(f64::from(at))],
        Strings(&answer),
    ))
}

/// `compare(collator, left, right)`: `-1`, `0` or `1`.
pub(super) fn compare(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let left = call.text(1)?;
    let right = call.text(2)?;
    let order = call
        .state()
        .natives
        .intl
        .collator
        .compare(at, left.str(), right.str())
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(order)))
}
