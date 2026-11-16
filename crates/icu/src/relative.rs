//! Relative time formatters (V8's `js-relative-time-format.cc`): numeric or named offsets, and
//! the number's parts found inside the text.

use std::cell::RefCell;
use std::ffi::c_char;
use std::ptr;
use std::rc::Rc;

use crate::data::Reader;
use crate::formatted::{Fields, Formatted, Span, UFormattedValue};
use crate::number::number_part;
use crate::{Bytes, Cache, Error, Id, Owned, Slot, Status, UChar, check, failed, opaque};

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
const INTEGER_FIELD: i32 = 0;
const GROUPING_FIELD: i32 = 6;

/// The units by the shim's index, `second` to `year`; ICU numbers them from `year` down.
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

/// `Intl.RelativeTimeFormat`'s formatters.
pub struct Relatives {
    cache: Cache<Owned<URelativeDateTimeFormatter>>,
    result: Slot<UFormattedRelativeDateTime>,
    fields: RefCell<Fields>,
    reader: Rc<Reader>,
}

impl Relatives {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
            result: Slot::new(ureldatefmt_openResult, ureldatefmt_closeResult),
            fields: RefCell::new(Fields::new()),
        }
    }

    /// The formatter for the resolved `tag` (its numbering system among its extensions) in a
    /// style: `0` long, `1` short, `2` narrow.
    #[inline(never)]
    pub fn open(&mut self, tag: &str, style: i32) -> Result<u32, Error> {
        if !(0..=2).contains(&style) {
            return Err(failed(crate::ILLEGAL_ARGUMENT));
        }
        let reader = &self.reader;
        let key = style.to_le_bytes();
        self.cache.index(&[tag.as_bytes(), &key[..1]], |_| {
            reader.with(|| open(tag, style))?
        })
    }

    /// `formatToParts` of `value` in the unit (`0` second to `7` year): type, value and unit of
    /// each part, `""` for a literal's unit; `automatic` names the offsets ICU has a word for.
    #[inline(never)]
    pub fn format(
        &self,
        formatter: u32,
        value: f64,
        unit: i32,
        automatic: bool,
    ) -> Result<Bytes, Error> {
        let name = usize::try_from(unit)
            .ok()
            .and_then(|at| UNITS.get(at))
            .ok_or_else(|| failed(crate::ILLEGAL_ARGUMENT))?;
        let formatter = self.cache.get(formatter)?;
        self.reader.with(|| {
            self.result.with(|result| {
                let mut status = 0;
                // SAFETY: the formatter and the result are live.
                let value = unsafe {
                    if automatic {
                        ureldatefmt_formatToResult(
                            formatter.ptr(),
                            value,
                            7 - unit,
                            result.ptr(),
                            &raw mut status,
                        );
                    } else {
                        ureldatefmt_formatNumericToResult(
                            formatter.ptr(),
                            value,
                            7 - unit,
                            result.ptr(),
                            &raw mut status,
                        );
                    }
                    ureldatefmt_resultAsValue(result.ptr(), &raw mut status)
                };
                check(status)?;
                // SAFETY: the value is the result's, read before it formats again.
                let value = unsafe { Formatted::new(value) };
                let text = value.text()?;
                let mut fields = self.fields.try_borrow_mut().map_err(|_| failed(-1))?;
                parts(&mut fields, value, text, name.as_bytes())
            })
        })?
    }
}

fn open(tag: &str, style: i32) -> Result<Owned<URelativeDateTimeFormatter>, Error> {
    let mut locale = Id::tag(tag)?;
    let number = |locale: &Id| {
        let mut status = 0;
        // SAFETY: the id is NUL-terminated; no pattern and no parse error are asked for.
        let made = unsafe {
            unum_open(
                DECIMAL,
                ptr::null(),
                0,
                locale.ptr(),
                ptr::null_mut(),
                &raw mut status,
            )
        };
        (made, status)
    };
    let (mut made, mut status) = number(&locale);
    if status == MISSING_RESOURCE {
        if !made.is_null() {
            // SAFETY: the format is the failed open's own, closed once.
            unsafe { unum_close(made) };
        }
        locale = locale.without(c"nu")?;
        (made, status) = number(&locale);
    }
    let number = Owned::new(made, status, unum_close)?;
    // SAFETY: the format is live; a format other than a decimal one ignores the attribute.
    unsafe { unum_setAttribute(number.ptr(), MINIMUM_GROUPING_DIGITS, -2) };
    let mut status = 0;
    // SAFETY: the id is NUL-terminated; the formatter adopts the number format, even when it
    // fails, so it is released from its owner first.
    let made = unsafe {
        ureldatefmt_open(
            locale.ptr(),
            number.release(),
            style,
            CAPITALIZATION_NONE,
            &raw mut status,
        )
    };
    Owned::new(made, status, ureldatefmt_close)
}

/// The parts of `text`: the literals between the number's fields, and the number's fields (its
/// integer split around its group separators), each with the unit.
fn parts(
    fields: &mut Fields,
    value: Formatted<'_>,
    text: &[UChar],
    unit: &[u8],
) -> Result<Bytes, Error> {
    let mut answer = Bytes::default();
    let mut out = answer.writer();
    let mut previous = 0;
    let mut groups = std::mem::take(&mut fields.regions);
    groups.clear();
    let part = |out: &mut crate::Writer<'_>, field: i32, start: i32, limit: i32| {
        let span = Span {
            field,
            start,
            limit,
        };
        out.text(number_part(span, text, false).as_bytes());
        out.units(span.of(text));
        out.text(unit);
    };
    let walked = fields.each(value, Some(CATEGORY_NUMBER), |_, span| {
        let Span {
            field,
            mut start,
            limit,
        } = span;
        if field == GROUPING_FIELD {
            groups.push(span);
            return;
        }
        if start > previous {
            literal(&mut out, text, previous, start);
        }
        if field == INTEGER_FIELD {
            for group in &groups {
                if group.start > start {
                    part(&mut out, field, start, group.start);
                    part(&mut out, GROUPING_FIELD, group.start, group.limit);
                    start = group.limit;
                }
            }
        }
        part(&mut out, field, start, limit);
        previous = limit;
    });
    fields.regions = groups;
    walked?;
    let length = i32::try_from(text.len()).map_err(|_| failed(-1))?;
    if length > previous {
        literal(&mut out, text, previous, length);
    }
    Ok(answer)
}

fn literal(out: &mut crate::Writer<'_>, text: &[UChar], start: i32, limit: i32) {
    out.text(b"literal");
    out.units(
        Span {
            field: -1,
            start,
            limit,
        }
        .of(text),
    );
    out.text(b"");
}
