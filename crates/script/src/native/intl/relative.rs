//! `Intl.RelativeTimeFormat`.

use super::{fault, flat, index, small, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `relative(tag, style)`: the index of a formatter for the resolved `tag` (`style` `0` long,
/// `1` short, `2` narrow).
pub(super) fn relative(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let style = small(call, 1)?;
    let at = call
        .state()
        .natives
        .intl
        .relative
        .open(&tag, style)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// `formatRelative(formatter, value, unit, automatic)`: the parts, flat as
/// `[type, value, unit, …]` (`unit` `0` second to `7` year).
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let value = call.number(1)?;
    let unit = small(call, 2)?;
    let automatic = call.boolean(3);
    let parts = call
        .state()
        .natives
        .intl
        .relative
        .format(at, value, unit, automatic)
        .map_err(fault)?;
    let rows: Vec<_> = parts
        .iter()
        .map(|part| {
            (
                part.kind.as_str(),
                part.value.as_str(),
                Some(part.unit.as_str()),
            )
        })
        .collect();
    Ok(flat(call, &rows))
}
