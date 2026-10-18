//! `Intl.DisplayNames`.

use icu::names::Kind;

use super::{fault, index, small, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// `names(locale, style, dialect, substitute)`: the index of the names in the resolved locale.
pub(super) fn names(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let locale = text(call, 0)?;
    let style = call.number(1)?;
    let dialect = call.boolean(2);
    let substitute = call.boolean(3);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the shim's index of a style"
    )]
    let at = call
        .state()
        .natives
        .intl
        .names
        .open(&locale, style as i32, dialect, substitute)
        .map_err(fault)?;
    Ok(JSValue::number(f64::from(at)))
}

/// `nameOf(names, type, code, style, substitute)`: the name of a canonical code, or `null`.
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
    let code = text(call, 2)?;
    let style = small(call, 3)?;
    let substitute = call.boolean(4);
    let name = call
        .state()
        .natives
        .intl
        .names
        .of(at, kind, &code, style, substitute)
        .map_err(fault)?;
    Ok(name.map_or(JSValue::NULL, |name| call.string(&name)))
}
