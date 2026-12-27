//! docs/spec/runtime/icu.yaml, Relative

use std::ffi::c_char;
use std::ptr;

use crate::ffi::{ILLEGAL_ARGUMENT, Id, Lazy, Owned, Status, UChar, opaque};
use crate::formatted::{Fields, Formatted, UFormattedValue, emit};
use crate::number::number_part;
use crate::{Bytes, Cache, Error, Icu, check, failed};

opaque!(
    URelativeDateTimeFormatter,
    UFormattedRelativeDateTime,
    UNumberFormat
);

const DECIMAL: i32 = 1;
const MISSING_RESOURCE: Status = 2;
const MINIMUM_GROUPING_DIGITS: i32 = 22;
const CAPITALIZATION_NONE: i32 = 1 << 8;
const CATEGORY_NUMBER: i32 = 2;

/// docs/spec/runtime/icu.yaml, Relative
const UNITS: [&str; 8] = [
    "second", "minute", "hour", "day", "week", "month", "quarter", "year",
];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn unum_open(
        style: i32,
        pattern: *const UChar,
        length: i32,
        locale: *const c_char,
        error: *mut std::ffi::c_void,
        status: *mut Status,
    ) -> *mut UNumberFormat;
    fn unum_close(format: *mut UNumberFormat);
    fn unum_setAttribute(format: *mut UNumberFormat, attribute: i32, value: i32);
    fn ureldatefmt_open(
        locale: *const c_char,
        number: *mut UNumberFormat,
        width: i32,
        capitalization: i32,
        status: *mut Status,
    ) -> *mut URelativeDateTimeFormatter;
    fn ureldatefmt_close(formatter: *mut URelativeDateTimeFormatter);
    fn ureldatefmt_openResult(status: *mut Status) -> *mut UFormattedRelativeDateTime;
    fn ureldatefmt_closeResult(result: *mut UFormattedRelativeDateTime);
    fn ureldatefmt_resultAsValue(
        result: *const UFormattedRelativeDateTime,
        status: *mut Status,
    ) -> *const UFormattedValue;
    fn ureldatefmt_formatToResult(
        formatter: *const URelativeDateTimeFormatter,
        offset: f64,
        unit: i32,
        result: *mut UFormattedRelativeDateTime,
        status: *mut Status,
    );
    fn ureldatefmt_formatNumericToResult(
        formatter: *const URelativeDateTimeFormatter,
        offset: f64,
        unit: i32,
        result: *mut UFormattedRelativeDateTime,
        status: *mut Status,
    );
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Relatives {
    cache: Cache<Owned<URelativeDateTimeFormatter>>,
    result: Lazy<(), Owned<UFormattedRelativeDateTime>>,
}

impl Relatives {
    pub(crate) fn new() -> Self {
        Self {
            cache: Cache::new(),
            result: Lazy::Unmade(()),
        }
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Relative
    #[inline(never)]
    pub fn relative_open(&mut self, tag: &str, style: i32) -> Result<u32, Error> {
        if !(0..=2).contains(&style) {
            return Err(failed(ILLEGAL_ARGUMENT));
        }
        let reader = &self.reader;
        let key = style.to_le_bytes();
        self.relative
            .cache
            .index(&[tag.as_bytes(), &key[..1]], |_| {
                reader.with(|| open(tag, style))?
            })
    }

    /// docs/spec/runtime/icu.yaml, Relative
    #[inline(never)]
    pub fn relative_format(
        &mut self,
        at: u32,
        value: f64,
        unit: i32,
        automatic: bool,
    ) -> Result<Bytes, Error> {
        let name = usize::try_from(unit)
            .ok()
            .and_then(|at| UNITS.get(at))
            .ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        let Relatives { cache, result } = &mut self.relative;
        let formatter = cache.get(at)?;
        let fields = &mut self.fields;
        self.reader.with(|| {
            let result = result.get(|()| {
                Owned::opened(ureldatefmt_closeResult, |status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { ureldatefmt_openResult(status) }
                })
            })?;
            let format = if automatic {
                ureldatefmt_formatToResult
            } else {
                ureldatefmt_formatNumericToResult
            };
            let mut status = 0;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let value = unsafe {
                format(
                    formatter.ptr(),
                    value,
                    7 - unit,
                    result.ptr(),
                    &raw mut status,
                );
                ureldatefmt_resultAsValue(result.ptr(), &raw mut status)
            };
            check(status)?;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let value = unsafe { Formatted::new(value) };
            let text = value.text()?;
            parts(fields, value, text, name.as_bytes())
        })?
    }
}

fn number_format(locale: &Id) -> Result<Owned<UNumberFormat>, Error> {
    Owned::opened(unum_close, |status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe {
            unum_open(
                DECIMAL,
                ptr::null(),
                0,
                locale.ptr(),
                ptr::null_mut(),
                status,
            )
        }
    })
}

fn open(tag: &str, style: i32) -> Result<Owned<URelativeDateTimeFormatter>, Error> {
    let mut locale = Id::tag(tag)?;
    let number = match number_format(&locale) {
        Err(Error::Icu(MISSING_RESOURCE)) => {
            locale = locale.without(c"nu")?;
            number_format(&locale)?
        }
        number => number?,
    };
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    unsafe { unum_setAttribute(number.ptr(), MINIMUM_GROUPING_DIGITS, -2) };
    Owned::opened(ureldatefmt_close, |status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe {
            ureldatefmt_open(
                locale.ptr(),
                number.release(),
                style,
                CAPITALIZATION_NONE,
                status,
            )
        }
    })
}

/// docs/spec/runtime/icu.yaml, Relative
fn parts(
    fields: &mut Fields,
    value: Formatted<'_>,
    text: &[UChar],
    unit: &[u8],
) -> Result<Bytes, Error> {
    let parts = fields.parts(value, text, Some(CATEGORY_NUMBER), None)?;
    let mut answer = Bytes::default();
    emit(
        &mut answer.writer(),
        text,
        parts,
        None,
        &mut |out, part, units| {
            out.text(number_part(part, text, false).as_bytes());
            out.units(units);
            out.text(if part.field < 0 { b"" } else { unit });
        },
    );
    Ok(answer)
}
