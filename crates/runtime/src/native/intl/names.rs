//! docs/spec/runtime/icu.yaml, Named; docs/spec/runtime/engine.yaml, Natives

use icu::names::Kind;

use super::{fault, index, small};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/icu.yaml, Named; docs/spec/runtime/engine.yaml, Natives
pub(super) fn names<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let locale = call.text(0)?;
    let spec = call.text(1)?;
    let at = call
        .state()
        .natives
        .intl
        .names_open(locale.str(), spec.str())
        .map_err(fault)?;
    Ok(call.ctx.number(f64::from(at)))
}

/// docs/spec/runtime/icu.yaml, Named
const KINDS: [Kind; 6] = [
    Kind::Language,
    Kind::Region,
    Kind::Script,
    Kind::Currency,
    Kind::Calendar,
    Kind::Field,
];

/// docs/spec/runtime/icu.yaml, Named; docs/spec/runtime/engine.yaml, Natives
pub(super) fn of<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let at = index(call, 0)?;
    let kind = usize::try_from(small(call, 1)?)
        .ok()
        .and_then(|kind| KINDS.get(kind))
        .copied()
        .unwrap_or(Kind::Field);
    let code = call.text(2)?;
    let style = small(call, 3)?;
    let substitute = call.boolean(4);
    let answer = call
        .state()
        .natives
        .intl
        .name_of(at, kind, code.str(), style, substitute)
        .map_err(fault)?;
    let name = answer.strings().next();
    Ok(match name {
        Some(name) => call.ctx.string(name)?,
        None => call.ctx.null(),
    })
}
