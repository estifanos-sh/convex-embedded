//! `Intl.DateTimeFormat`.

use icu::date::Spec as Format;

use super::{fault, flat, index, text};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// The options string the shim hands `dateFormat`: `key=value` pairs joined by `;`.
struct Spec<'a>(&'a str);

impl<'a> Spec<'a> {
    fn get(&self, key: &str) -> &'a str {
        self.0
            .split(';')
            .find_map(|pair| {
                pair.strip_prefix(key)
                    .and_then(|rest| rest.strip_prefix('='))
            })
            .unwrap_or_default()
    }

    fn style(&self, key: &str) -> i32 {
        match self.get(key) {
            "full" => 0,
            "long" => 1,
            "medium" => 2,
            "short" => 3,
            _ => -1,
        }
    }
}

/// `timeZone(name)`: the time zone's id as `resolvedOptions` answers it, or `""` for one V8
/// refuses.
pub(super) fn zone(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let name = text(call, 0)?;
    let id = call.state().natives.intl.date.zone(&name).map_err(fault)?;
    Ok(call.string(id.as_deref().unwrap_or_default()))
}

/// `timeSeparator(tag)`: the separator a locale's duration clock fields are joined with.
pub(super) fn time_separator(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let separator = call
        .state()
        .natives
        .intl
        .date
        .time_separator(&tag)
        .map_err(fault)?;
    Ok(call.string(&separator))
}

/// `cycle(tag)`: the hour cycle of a locale's times.
pub(super) fn cycle(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let cycle = call.state().natives.intl.date.cycle(&tag).map_err(fault)?;
    Ok(call.string(&cycle))
}

/// `dateFormat(tag, spec)`: the index of a formatter for the locale `tag` and the options of
/// `spec` (`skeleton`, or `date` and `time` styles; `cycle`, `zone`; `plain=1` to match a
/// skeleton as `DateFormat::createInstanceForSkeleton` does), then its pattern, calendar and
/// numbering system, and the skeleton of its pattern.
pub(super) fn date_format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let tag = text(call, 0)?;
    let spec_text = text(call, 1)?;
    let spec = Spec(&spec_text);
    let format = Format {
        skeleton: spec.get("skeleton").to_owned(),
        date_style: spec.style("date"),
        time_style: spec.style("time"),
        cycle: spec.get("cycle").to_owned(),
        zone: spec.get("zone").to_owned(),
        simple: spec.get("plain") == "1",
    };
    let dates = &mut call.state().natives.intl.date;
    let at = dates.open(&tag, &format).map_err(fault)?;
    let resolved = dates.resolved(at).map_err(fault)?.clone();
    let out = [
        JSValue::number(f64::from(at)),
        call.string(&resolved.pattern),
        call.string(&resolved.calendar),
        call.string(&resolved.numbering),
        call.string(&resolved.skeleton),
    ];
    Ok(call.array(&out))
}

/// `formatDate(formatter, ms)`: the parts of the instant, flat as `[type, value, …]`.
pub(super) fn format(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let ms = call.number(1)?;
    let parts = call
        .state()
        .natives
        .intl
        .date
        .format(at, ms)
        .map_err(fault)?;
    Ok(parts_of(call, &parts))
}

/// `formatDateRange(formatter, x, y)`: the parts of the range, flat as `[type, value, source, …]`.
pub(super) fn range(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let at = index(call, 0)?;
    let x = call.number(1)?;
    let y = call.number(2)?;
    let parts = call
        .state()
        .natives
        .intl
        .date
        .range(at, x, y)
        .map_err(fault)?;
    Ok(parts_of(call, &parts))
}

fn parts_of(call: &Call<'_>, parts: &[icu::date::Part]) -> JSValue {
    let pairs: Vec<(&str, &str, Option<&str>)> = parts
        .iter()
        .map(|part| {
            (
                part.kind.as_str(),
                part.value.as_str(),
                part.source.as_deref(),
            )
        })
        .collect();
    flat(call, &pairs)
}
