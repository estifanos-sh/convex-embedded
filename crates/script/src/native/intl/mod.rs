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

use icu::Error;

pub(crate) use self::temporal::State as TemporalState;
use crate::native::{Call, Entry, Fault, Text};
use crate::sys::{self, JSValue};

pub(crate) const ENTRIES: &[Entry] = &[
    Entry {
        name: c"canonical",
        length: 1,
        native: locale::canonical,
    },
    Entry {
        name: c"available",
        length: 2,
        native: locale::available,
    },
    Entry {
        name: c"valid",
        length: 3,
        native: locale::valid,
    },
    Entry {
        name: c"number",
        length: 2,
        native: number::number,
    },
    Entry {
        name: c"format",
        length: 2,
        native: number::format,
    },
    Entry {
        name: c"range",
        length: 3,
        native: number::range,
    },
    Entry {
        name: c"currencyDigits",
        length: 1,
        native: number::currency_digits,
    },
    Entry {
        name: c"plurals",
        length: 3,
        native: number::plurals,
    },
    Entry {
        name: c"select",
        length: 2,
        native: number::select,
    },
    Entry {
        name: c"selectRange",
        length: 3,
        native: number::select_range,
    },
    Entry {
        name: c"maximize",
        length: 1,
        native: locale::maximize,
    },
    Entry {
        name: c"minimize",
        length: 1,
        native: locale::minimize,
    },
    Entry {
        name: c"values",
        length: 1,
        native: locale::values,
    },
    Entry {
        name: c"calendars",
        length: 1,
        native: locale::calendars,
    },
    Entry {
        name: c"collations",
        length: 1,
        native: locale::collations,
    },
    Entry {
        name: c"numbering",
        length: 1,
        native: locale::numbering,
    },
    Entry {
        name: c"direction",
        length: 1,
        native: locale::direction,
    },
    Entry {
        name: c"week",
        length: 1,
        native: locale::week,
    },
    Entry {
        name: c"zones",
        length: 1,
        native: locale::zones,
    },
    Entry {
        name: c"cycle",
        length: 1,
        native: date::cycle,
    },
    Entry {
        name: c"timeZone",
        length: 1,
        native: date::zone,
    },
    Entry {
        name: c"collator",
        length: 3,
        native: collator::collator,
    },
    Entry {
        name: c"compare",
        length: 3,
        native: collator::compare,
    },
    Entry {
        name: c"dateFormat",
        length: 2,
        native: date::date_format,
    },
    Entry {
        name: c"formatDate",
        length: 2,
        native: date::format,
    },
    Entry {
        name: c"formatDateRange",
        length: 3,
        native: date::range,
    },
    Entry {
        name: c"list",
        length: 3,
        native: list::list,
    },
    Entry {
        name: c"formatList",
        length: 2,
        native: list::format,
    },
    Entry {
        name: c"relative",
        length: 2,
        native: relative::relative,
    },
    Entry {
        name: c"formatRelative",
        length: 4,
        native: relative::format,
    },
    Entry {
        name: c"names",
        length: 4,
        native: names::names,
    },
    Entry {
        name: c"nameOf",
        length: 5,
        native: names::of,
    },
    Entry {
        name: c"segmenter",
        length: 2,
        native: segment::segmenter,
    },
    Entry {
        name: c"segments",
        length: 2,
        native: segment::segments,
    },
    Entry {
        name: c"timeSeparator",
        length: 1,
        native: date::time_separator,
    },
    Entry {
        name: c"temporalMake",
        length: 2,
        native: temporal::make,
    },
    Entry {
        name: c"temporalParse",
        length: 3,
        native: temporal::parse,
    },
    Entry {
        name: c"temporalGet",
        length: 2,
        native: temporal::get,
    },
    Entry {
        name: c"temporalCall",
        length: 5,
        native: temporal::call,
    },
    Entry {
        name: c"temporalIso",
        length: 1,
        native: temporal::iso,
    },
];

/// The string argument at `at`, owned.
fn text(call: &Call<'_>, at: usize) -> Result<String, Fault> {
    Ok(call.text(at)?.str().to_owned())
}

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
#[inline(never)]
fn fault(error: Error) -> Fault {
    match error {
        Error::Pack(failed) => Fault::Failed(format!("{}: {failed}", failed.code())),
        Error::Icu(_) => Fault::range("Internal error. Icu error."),
    }
}

/// An array of strings as a JavaScript array.
fn strings(call: &Call<'_>, values: &[String]) -> JSValue {
    let items: Vec<JSValue> = values.iter().map(|value| call.string(value)).collect();
    call.array(&items)
}

/// The strings of the array argument at `at`.
fn string_array(call: &Call<'_>, at: usize) -> Result<Vec<String>, Fault> {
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
        out.push(Text::of(ctx, value).str().to_owned());
        // SAFETY: `value` is owned here and freed once.
        unsafe { sys::JS_FreeValue(ctx, value) };
    }
    Ok(out)
}

/// Parts as the flat array the shim reads: type and value, then the source where there is one.
fn flat(call: &Call<'_>, parts: &[(&str, &str, Option<&str>)]) -> JSValue {
    let mut out = Vec::with_capacity(parts.len() * 3);
    for (kind, value, source) in parts {
        out.push(call.string(kind));
        out.push(call.string(value));
        if let Some(source) = source {
            out.push(call.string(source));
        }
    }
    call.array(&out)
}
