//! `Intl.Collator`.

use super::{fault, index, small};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `collator(tag, sensitivity, punctuation)`: the index of a collator for `tag` (its `co`,
/// `kn` and `kf` keywords resolved), then what it resolved to: whether it ignores punctuation,
/// whether it is numeric, its case first and its sensitivity.
pub(super) fn collator(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = call.text(0)?;
    let sensitivity = call.text(1)?;
    let punctuation = small(call, 2)?;
    let collators = &mut call.state().natives.intl.collator;
    let at = collators
        .open(tag.str(), sensitivity.str(), punctuation)
        .map_err(fault)?;
    let resolved = collators.resolved(at).map_err(fault)?.clone();
    let out = [
        JSValue::number(f64::from(at)),
        Call::boolean_value(resolved.ignore_punctuation),
        Call::boolean_value(resolved.numeric),
        call.string(&resolved.case_first),
        call.string(&resolved.sensitivity),
    ];
    Ok(call.array(&out))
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
