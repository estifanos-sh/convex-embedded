//! `Intl` for the shim (`globals/intl.ts`): ICU4C over Convex's ICU data (`crates/icu`), adapted
//! to JavaScript. The shim implements ECMA-402's option processing and object model as V8 does
//! (`src/objects/js-*.cc` in V8 14.9) and hands each native plain, resolved values; a formatter
//! is an index its service answers once per locale and options and takes back on each use.

mod locale;
mod number;

use icu::Error;

use crate::native::{Call, Entry, Fault};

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
        length: 2,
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
];

/// The string argument at `at`, owned.
fn text(call: &Call<'_>, at: usize) -> Result<String, Fault> {
    Ok(call.text(at)?.str().to_owned())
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
