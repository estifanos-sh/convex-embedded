//! List formatters (V8's `js-list-format.cc`).

use std::cell::RefCell;
use std::ffi::c_char;
use std::rc::Rc;

use crate::data::Reader;
use crate::formatted::{Fields, Formatted, UFormattedValue};
use crate::{check, failed, opaque, Bytes, Cache, Error, Id, Owned, Slot, Status, UChar};

opaque!(UListFormatter, UFormattedList);

const CATEGORY_LIST: i32 = 3;
const ELEMENT_FIELD: i32 = 1;

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn ulistfmt_openForType(
        locale: *const c_char,
        kind: i32,
        width: i32,
        status: *mut Status,
    ) -> *mut UListFormatter;
    fn ulistfmt_close(formatter: *mut UListFormatter);
    fn ulistfmt_openResult(status: *mut Status) -> *mut UFormattedList;
    fn ulistfmt_closeResult(result: *mut UFormattedList);
    fn ulistfmt_resultAsValue(
        result: *const UFormattedList,
        status: *mut Status,
    ) -> *const UFormattedValue;
    fn ulistfmt_formatStringsToResult(
        formatter: *const UListFormatter,
        strings: *const *const UChar,
        lengths: *const i32,
        count: i32,
        result: *mut UFormattedList,
        status: *mut Status,
    );
}

/// The UTF-16 of a call's strings, kept from call to call.
#[derive(Default)]
struct Strings {
    units: Vec<UChar>,
    lengths: Vec<i32>,
    pointers: Vec<*const UChar>,
}

/// `Intl.ListFormat`'s formatters.
pub struct Lists {
    cache: Cache<Owned<UListFormatter>>,
    result: Slot<UFormattedList>,
    fields: RefCell<Fields>,
    strings: RefCell<Strings>,
    reader: Rc<Reader>,
}

impl Lists {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
            result: Slot::new(ulistfmt_openResult, ulistfmt_closeResult),
            fields: RefCell::new(Fields::new()),
            strings: RefCell::new(Strings::default()),
        }
    }

    /// The formatter for the resolved `locale`: type `0` conjunction, `1` disjunction, `2` unit;
    /// style `0` long, `1` short, `2` narrow.
    #[inline(never)]
    pub fn open(&mut self, locale: &str, kind: i32, style: i32) -> Result<u32, Error> {
        if !(0..=2).contains(&kind) || !(0..=2).contains(&style) {
            return Err(failed(crate::ILLEGAL_ARGUMENT));
        }
        let reader = &self.reader;
        let (kind_byte, style_byte) = (kind.to_le_bytes(), style.to_le_bytes());
        self.cache.index(
            &[locale.as_bytes(), &kind_byte[..1], &style_byte[..1]],
            |_| {
                reader.with(|| {
                    let id = Id::tag(locale)?;
                    let mut status = 0;
                    // SAFETY: the id is NUL-terminated.
                    let made =
                        unsafe { ulistfmt_openForType(id.ptr(), kind, style, &raw mut status) };
                    Owned::new(made, status, ulistfmt_close)
                })?
            },
        )
    }

    /// `formatToParts` of the strings: type and value of each part.
    #[inline(never)]
    pub fn format(&self, list: u32, items: &[&str]) -> Result<Bytes, Error> {
        let formatter = self.cache.get(list)?;
        let mut strings = self.strings.try_borrow_mut().map_err(|_| failed(-1))?;
        let Strings {
            units,
            lengths,
            pointers,
        } = &mut *strings;
        units.clear();
        lengths.clear();
        pointers.clear();
        for item in items {
            let start = units.len();
            units.extend(item.encode_utf16());
            lengths.push(i32::try_from(units.len() - start).map_err(|_| failed(-1))?);
        }
        let mut at = 0;
        for &length in lengths.iter() {
            pointers.push(units.as_ptr().wrapping_add(at));
            at += usize::try_from(length).unwrap_or(0);
        }
        let count = i32::try_from(items.len()).map_err(|_| failed(-1))?;
        self.reader.with(|| {
            self.result.with(|result| {
                let mut status = 0;
                // SAFETY: the formatter and the result are live; each pointer and length names
                // one string's units, which live for the call.
                let value = unsafe {
                    ulistfmt_formatStringsToResult(
                        formatter.ptr(),
                        pointers.as_ptr(),
                        lengths.as_ptr(),
                        count,
                        result.ptr(),
                        &raw mut status,
                    );
                    ulistfmt_resultAsValue(result.ptr(), &raw mut status)
                };
                check(status)?;
                // SAFETY: the value is the result's, read before it formats again.
                let value = unsafe { Formatted::new(value) };
                let text = value.text()?;
                let mut answer = Bytes::default();
                if text.is_empty() {
                    return Ok(answer);
                }
                let mut fields = self.fields.try_borrow_mut().map_err(|_| failed(-1))?;
                let (parts, _) = fields.parts(value, text, Some(CATEGORY_LIST), None)?;
                let mut out = answer.writer();
                for part in parts {
                    out.text(if part.field == ELEMENT_FIELD {
                        b"element"
                    } else {
                        b"literal"
                    });
                    out.units(part.of(text));
                }
                Ok(answer)
            })
        })?
    }
}
