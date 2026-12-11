//! docs/spec/runtime/icu.yaml, Named; docs/spec/runtime/engine.yaml, Natives

use icu::names::Kind;

use super::{fault, index, small};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// docs/spec/runtime/icu.yaml, Named; docs/spec/runtime/engine.yaml, Natives
pub(super) fn names(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let locale = call.text(0)?;
    let spec = call.text(1)?;
    let at = call
        .state()
        .natives
        .intl
        .names
        .open(locale.str(), spec.str())
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// docs/spec/runtime/icu.yaml, Named; docs/spec/runtime/engine.yaml, Natives
pub(super) fn of(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let kind = match small(call, 1)? {
        0 => Kind::Language,
        1 => Kind::Region,
        2 => Kind::Script,
        3 => Kind::Currency,
        4 => Kind::Calendar,
        _ => Kind::Field,
    };
    let code = call.text(2)?;
    let style = small(call, 3)?;
    let substitute = call.boolean(4);
    let answer = call
        .state()
        .natives
        .intl
        .names
        .of(at, kind, code.str(), style, substitute)
        .map_err(fault)?;
    Ok(answer
        .strings()
        .next()
        .map_or(JSValue::NULL, |name| call.string(name)))
}
