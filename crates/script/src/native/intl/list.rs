//! `Intl.ListFormat`.

use super::{fault, flat, index, small, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `list(locale, type, style)`: the index of a list formatter (`type` `0` conjunction, `1`
/// disjunction, `2` unit; `style` `0` long, `1` short, `2` narrow).
pub(super) fn list(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let locale = text(call, 0)?;
    let kind = small(call, 1)?;
    let style = small(call, 2)?;
    let at = call
        .state()
        .natives
        .intl
        .list
        .open(&locale, kind, style)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// `formatList(formatter, items)`: the parts of the strings, flat as `[type, value, …]`.
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let items = super::string_array(call, 1)?;
    let borrowed: Vec<&str> = items.iter().map(String::as_str).collect();
    let parts = call
        .state()
        .natives
        .intl
        .list
        .format(at, &borrowed)
        .map_err(fault)?;
    let pairs: Vec<(&str, &str, Option<&str>)> = parts
        .iter()
        .map(|part| (part.kind.as_str(), part.value.as_str(), None))
        .collect();
    Ok(flat(call, &pairs))
}
