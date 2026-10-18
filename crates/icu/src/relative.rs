//! Relative time formats (`glue/relative.cpp`, V8's `js-relative-time-format.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_relative_open(tag: *const c_char, style: i32, handle: *mut *mut c_void) -> Status;
    fn icu_relative_format(
        handle: *const c_void,
        value: f64,
        unit: i32,
        automatic: u8,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_relative_close(handle: *mut c_void);
}

/// A part of a formatted relative time.
pub struct Part {
    pub kind: String,
    pub value: String,
    pub unit: String,
}

/// `Intl.RelativeTimeFormat`'s formatters.
pub struct Relatives {
    reader: Rc<Reader>,
    cache: Cache<(String, i32), Object>,
}

impl Relatives {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The formatter for the resolved `tag` (its numbering system among its extensions) in a
    /// style: `0` long, `1` short, `2` narrow.
    pub fn open(&mut self, tag: &str, style: i32) -> Result<u32, Error> {
        let key = (tag.to_owned(), style);
        let reader = &self.reader;
        self.cache.index(key, || {
            let tag = c(tag);
            let mut handle = std::ptr::null_mut();
            call(reader, |_| {
                // SAFETY: the tag is NUL-terminated; the glue writes the handle.
                unsafe { icu_relative_open(tag.as_ptr().cast(), style, &raw mut handle) }
            })?;
            Object::new(handle, icu_relative_close)
        })
    }

    /// `formatToParts` of `value` in the unit (`0` second to `7` year); `automatic` names the
    /// offsets ICU has a word for.
    pub fn format(
        &self,
        formatter: u32,
        value: f64,
        unit: i32,
        automatic: bool,
    ) -> Result<Vec<Part>, Error> {
        let handle = self.cache.get(formatter)?.ptr();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter.
            unsafe { icu_relative_format(handle, value, unit, u8::from(automatic), answer) }
        })?;
        let mut strings = answer.strings();
        let mut out = Vec::new();
        while let (Some(kind), Some(value), Some(unit)) =
            (strings.next(), strings.next(), strings.next())
        {
            out.push(Part {
                kind: kind.to_owned(),
                value: value.to_owned(),
                unit: unit.to_owned(),
            });
        }
        Ok(out)
    }
}
