//! docs/spec/runtime/intl.yaml, Data; docs/spec/runtime/icu.yaml, Kept; docs/spec/runtime/engine.yaml, Natives

mod collator;
mod date;
mod list;
mod locale;
mod names;
mod number;
mod relative;
mod segment;
mod temporal;

use icu::{Bytes, Error, Strings};

pub(crate) use self::temporal::State as TemporalState;
use crate::native::{Call, Entry, Fault, entry};
use crate::value::{Held, Spare, Stack, Text};

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"canonical", 1, locale::canonical),
    entry(c"available", 2, locale::available),
    entry(c"valid", 3, locale::valid),
    entry(c"number", 2, number::number),
    entry(c"format", 2, number::format),
    entry(c"range", 3, number::range),
    entry(c"currencyDigits", 1, number::currency_digits),
    entry(c"plurals", 3, number::plurals),
    entry(c"select", 2, number::select),
    entry(c"selectRange", 3, number::select_range),
    entry(c"maximize", 1, locale::maximize),
    entry(c"minimize", 1, locale::minimize),
    entry(c"values", 1, locale::values),
    entry(c"calendars", 1, locale::calendars),
    entry(c"collations", 1, locale::collations),
    entry(c"numbering", 1, locale::numbering),
    entry(c"direction", 1, locale::direction),
    entry(c"week", 1, locale::week),
    entry(c"zones", 1, locale::zones),
    entry(c"cycle", 1, date::cycle),
    entry(c"timeZone", 1, date::zone),
    entry(c"collator", 2, collator::collator),
    entry(c"compare", 3, collator::compare),
    entry(c"dateFormat", 2, date::date_format),
    entry(c"formatDate", 2, date::format),
    entry(c"formatDateRange", 3, date::range),
    entry(c"list", 3, list::list),
    entry(c"formatList", 2, list::format),
    entry(c"relative", 2, relative::relative),
    entry(c"formatRelative", 4, relative::format),
    entry(c"names", 2, names::names),
    entry(c"nameOf", 5, names::of),
    entry(c"segmenter", 2, segment::segmenter),
    entry(c"segments", 2, segment::segments),
    entry(c"timeSeparator", 1, date::time_separator),
    entry(c"temporalMake", 1, temporal::make),
    entry(c"temporalParse", 4, temporal::parse),
    entry(c"temporalGet", 2, temporal::get),
    entry(c"temporalCall", 4, temporal::call),
    entry(c"temporalIso", 1, temporal::iso),
];

/// docs/spec/runtime/engine.yaml, Natives
fn small(call: &Call<'_>, at: usize) -> Result<i32, Fault> {
    let number = call.number(at)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a small index the shim chose among a few"
    )]
    Ok(number as i32)
}

/// docs/spec/runtime/icu.yaml, Kept; docs/spec/runtime/engine.yaml, Natives
fn index(call: &Call<'_>, at: usize) -> Result<u32, Fault> {
    let number = call.number(at)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an index the shim had from a service; anything else misses in the service"
    )]
    Ok(number as u32)
}

/// docs/spec/runtime/icu.yaml, Called; docs/spec/runtime/intl.yaml, Absent
#[cold]
#[optimize(size)]
#[inline(never)]
fn fault(error: Error) -> Fault {
    match error {
        Error::Pack(failed) => Fault::device(failed.code(), failed.to_string()),
        Error::Icu(_) => Fault::range("Internal error. Icu error."),
    }
}

/// docs/spec/runtime/engine.yaml, Natives
fn array<'c>(
    call: &Call<'c>,
    head: Option<Held<'c>>,
    strings: Strings<'_>,
) -> Result<Held<'c>, Fault> {
    let mut items = Stack::new(call.ctx, Spare::default());
    if let Some(head) = head {
        items.push(head);
    }
    for text in strings {
        items.push(call.ctx.string(text)?);
    }
    Ok(items.array(0)?)
}

/// docs/spec/runtime/engine.yaml, Natives
fn first<'c>(call: &Call<'c>, answer: &Bytes) -> Result<Held<'c>, Fault> {
    Ok(call
        .ctx
        .string(answer.strings().next().unwrap_or_default())?)
}

/// docs/spec/runtime/engine.yaml, Natives
fn string_array<'c>(call: &Call<'c>, at: usize) -> Result<Vec<Option<Text<'c>>>, Fault> {
    let array = call.arg(at);
    if !array.is_array() {
        return Err(Fault::kind("a native takes an array of strings"));
    }
    let count = u32::try_from(array.length()?).map_err(|_| Fault::range("too many strings"))?;
    let mut out = Vec::with_capacity(usize::try_from(count).unwrap_or_default());
    for item in 0..count {
        let value = array.index(item)?;
        out.push((!value.is_undefined()).then(|| value.text()).flatten());
    }
    Ok(out)
}
