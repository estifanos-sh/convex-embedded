//! docs/spec/runtime/icu.yaml, Listed

use std::ffi::c_char;

use crate::ffi::{ILLEGAL_ARGUMENT, Id, Lazy, Owned, Status, UChar, opaque};
use crate::formatted::{Formatted, UFormattedValue, emit};
use crate::{Bytes, Cache, Error, Icu, check, failed};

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

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Lists {
    cache: Cache<Owned<UListFormatter>>,
    result: Lazy<(), Owned<UFormattedList>>,
}

impl Lists {
    pub(crate) fn new() -> Self {
        Self {
            cache: Cache::new(),
            result: Lazy::Unmade(()),
        }
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Listed
    #[inline(never)]
    pub fn list_open(&mut self, locale: &str, kind: i32, style: i32) -> Result<u32, Error> {
        if !(0..=2).contains(&kind) || !(0..=2).contains(&style) {
            return Err(failed(ILLEGAL_ARGUMENT));
        }
        let reader = &self.reader;
        let (kind_byte, style_byte) = (kind.to_le_bytes(), style.to_le_bytes());
        self.list.cache.index(
            &[locale.as_bytes(), &kind_byte[..1], &style_byte[..1]],
            |_| {
                reader.with(|| {
                    let id = Id::tag(locale)?;
                    Owned::opened(ulistfmt_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe { ulistfmt_openForType(id.ptr(), kind, style, status) }
                    })
                })?
            },
        )
    }

    /// docs/spec/runtime/icu.yaml, Listed
    #[inline(never)]
    pub fn list_format(&mut self, at: u32, items: &[&str]) -> Result<Bytes, Error> {
        let Lists { cache, result } = &mut self.list;
        let formatter = cache.get(at)?;
        let units: Vec<Vec<UChar>> = items
            .iter()
            .map(|item| item.encode_utf16().collect())
            .collect();
        let lengths = units
            .iter()
            .map(|item| i32::try_from(item.len()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| failed(-1))?;
        let pointers: Vec<*const UChar> = units.iter().map(Vec::as_ptr).collect();
        let count = i32::try_from(items.len()).map_err(|_| failed(-1))?;
        let fields = &mut self.fields;
        self.reader.with(|| {
            let result = result.get(|()| {
                Owned::opened(ulistfmt_closeResult, |status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { ulistfmt_openResult(status) }
                })
            })?;
            let mut status = 0;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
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
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let value = unsafe { Formatted::new(value) };
            let text = value.text()?;
            let parts = fields.parts(value, text, Some(CATEGORY_LIST), None)?;
            let mut answer = Bytes::default();
            emit(
                &mut answer.writer(),
                text,
                parts,
                None,
                &mut |out, part, units| {
                    out.text(if part.field == ELEMENT_FIELD {
                        b"element"
                    } else {
                        b"literal"
                    });
                    out.units(units);
                },
            );
            Ok(answer)
        })?
    }
}
