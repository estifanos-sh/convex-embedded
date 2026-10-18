//! List formats (`glue/list.cpp`, V8's `js-list-format.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_list_open(tag: *const c_char, kind: i32, style: i32, handle: *mut *mut c_void)
        -> Status;
    fn icu_list_format(
        handle: *const c_void,
        items: *const *const c_char,
        lengths: *const usize,
        count: usize,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_list_close(handle: *mut c_void);
}

/// A part of a formatted list.
pub struct Part {
    pub kind: String,
    pub value: String,
}

/// `Intl.ListFormat`'s formatters.
pub struct Lists {
    reader: Rc<Reader>,
    cache: Cache<(String, i32, i32), Object>,
}

impl Lists {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The formatter for the resolved `locale`: type `0` conjunction, `1` disjunction, `2` unit;
    /// style `0` long, `1` short, `2` narrow.
    pub fn open(&mut self, locale: &str, kind: i32, style: i32) -> Result<u32, Error> {
        let key = (locale.to_owned(), kind, style);
        let reader = &self.reader;
        self.cache.index(key, || {
            let locale = c(locale);
            let mut handle = std::ptr::null_mut();
            call(reader, |_| {
                // SAFETY: the locale is NUL-terminated; the glue writes the handle.
                unsafe { icu_list_open(locale.as_ptr().cast(), kind, style, &raw mut handle) }
            })?;
            Object::new(handle, icu_list_close)
        })
    }

    /// `formatToParts` of the strings.
    pub fn format(&self, list: u32, items: &[&str]) -> Result<Vec<Part>, Error> {
        let handle = self.cache.get(list)?.ptr();
        let pointers: Vec<*const c_char> = items.iter().map(|item| item.as_ptr().cast()).collect();
        let lengths: Vec<usize> = items.iter().map(|item| item.len()).collect();
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live formatter; the pointers and lengths name
            // the strings, which live for the call.
            unsafe {
                icu_list_format(
                    handle,
                    pointers.as_ptr(),
                    lengths.as_ptr(),
                    items.len(),
                    answer,
                )
            }
        })?;
        let mut strings = answer.strings();
        let mut out = Vec::new();
        while let (Some(kind), Some(value)) = (strings.next(), strings.next()) {
            out.push(Part {
                kind: kind.to_owned(),
                value: value.to_owned(),
            });
        }
        Ok(out)
    }
}
