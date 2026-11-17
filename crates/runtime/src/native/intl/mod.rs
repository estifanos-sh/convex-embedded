//! `Intl` for the shim (`globals/intl.ts`): ICU4C over Convex's ICU data (`crates/icu`), adapted
//! to JavaScript. The shim implements ECMA-402's option processing and object model as V8 does
//! (`src/objects/js-*.cc` in V8 14.9) and hands each native plain, resolved values; a formatter
//! is an index its service answers once per locale and options and takes back on each use.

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
use crate::native::{Call, Entry, Fault, Text, entry};
use crate::sys::{self, JSValue};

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
    entry(c"temporalMake", 2, temporal::make),
    entry(c"temporalParse", 3, temporal::parse),
    entry(c"temporalGet", 2, temporal::get),
    entry(c"temporalCall", 5, temporal::call),
    entry(c"temporalIso", 1, temporal::iso),
];

/// A small whole number the shim chose: a style, a unit, a granularity or a kind.
fn small(call: &Call<'_>, at: usize) -> Result<i32, Fault> {
    let number = call.number(at)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a small index the shim chose among a few"
    )]
    Ok(number as i32)
}

/// A formatter's index the shim had from its service.
fn index(call: &Call<'_>, at: usize) -> Result<u32, Fault> {
    let number = call.number(at)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an index the shim had from a service; anything else misses in the service"
    )]
    Ok(number as u32)
}

/// What a call into ICU that failed throws: V8's error where ICU fails, and the end of the run
/// where the device's pack failed to answer ICU's data.
#[cold]
#[optimize(size)]
#[inline(never)]
fn fault(error: Error) -> Fault {
    match error {
        Error::Pack(failed) => Fault::device(failed.code(), failed.to_string()),
        Error::Icu(_) => Fault::range("Internal error. Icu error."),
    }
}

/// `head`, then the strings of an answer, as a JavaScript array.
fn array(call: &Call<'_>, head: &[JSValue], strings: Strings<'_>) -> JSValue {
    let mut items = head.to_vec();
    items.extend(strings.map(|text| call.string(text)));
    call.array(&items)
}

/// The first string of an answer.
fn first(call: &Call<'_>, answer: &Bytes) -> JSValue {
    call.string(answer.strings().next().unwrap_or_default())
}

/// The strings of the array argument at `at`.
fn string_array(call: &Call<'_>, at: usize) -> Result<Vec<Text>, Fault> {
    let ctx = call.ctx;
    let array = call.arg(at);
    // SAFETY: `array` is a live value of the context.
    if !unsafe { sys::JS_IsArray(array) } {
        return Err(Fault::kind("a native takes an array of strings"));
    }
    let mut len = 0i64;
    // SAFETY: `array` is a live value of the context.
    if unsafe { sys::JS_GetLength(ctx, array, &raw mut len) } < 0 {
        return Err(Fault::Pending);
    }
    let count = u32::try_from(len).map_err(|_| Fault::range("too many strings"))?;
    let mut out = Vec::with_capacity(usize::try_from(count).unwrap_or_default());
    for item in 0..count {
        // SAFETY: `array` is live; the element answered is owned here and freed below.
        let value = unsafe { sys::JS_GetPropertyUint32(ctx, array, item) };
        if value.is_exception() {
            return Err(Fault::Pending);
        }
        out.push(Text::of(ctx, value));
        // SAFETY: `value` is owned here and freed once.
        unsafe { sys::JS_FreeValue(ctx, value) };
    }
    Ok(out)
}
