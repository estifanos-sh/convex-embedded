//! docs/spec/runtime/icu.yaml, Listed; docs/spec/runtime/engine.yaml, Natives

use super::{array, fault, index, small};
use crate::native::{Call, Fault, Text};
use crate::sys::JSValue;

/// docs/spec/runtime/icu.yaml, Listed; docs/spec/runtime/engine.yaml, Natives
pub(super) fn list(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let locale = call.text(0)?;
    let kind = small(call, 1)?;
    let style = small(call, 2)?;
    let at = call
        .state()
        .natives
        .intl
        .list
        .open(locale.str(), kind, style)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// docs/spec/runtime/icu.yaml, Listed; docs/spec/runtime/engine.yaml, Natives
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let items = super::string_array(call, 1)?;
    let borrowed: Vec<&str> = items.iter().map(Text::str).collect();
    let answer = call
        .state()
        .natives
        .intl
        .list
        .format(at, &borrowed)
        .map_err(fault)?;
    Ok(array(call, &[], answer.strings()))
}
