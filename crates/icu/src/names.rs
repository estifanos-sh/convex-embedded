//! Display names (`glue/names.cpp`, V8's `js-display-names.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{c, call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_names_open(
        tag: *const c_char,
        style: i32,
        dialect: u8,
        substitute: u8,
        handle: *mut *mut c_void,
    ) -> Status;
    fn icu_names_of(
        handle: *mut c_void,
        kind: i32,
        code: *const c_char,
        style: i32,
        substitute: u8,
        answer: *mut Bytes,
    ) -> Status;
    fn icu_names_close(handle: *mut c_void);
}

/// What a name is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Kind {
    Language = 0,
    Region = 1,
    Script = 2,
    Currency = 3,
    Calendar = 4,
    Field = 5,
}

/// `Intl.DisplayNames`' name tables.
pub struct Names {
    reader: Rc<Reader>,
    cache: Cache<(String, i32, bool, bool), Object>,
}

impl Names {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The names in the resolved `locale`: style `0` long, `1` short, `2` narrow; `dialect`
    /// for dialect names; `substitute` to fall back to the code.
    pub fn open(
        &mut self,
        locale: &str,
        style: i32,
        dialect: bool,
        substitute: bool,
    ) -> Result<u32, Error> {
        let key = (locale.to_owned(), style, dialect, substitute);
        let reader = &self.reader;
        self.cache.index(key, || {
            let locale = c(locale);
            let mut handle = std::ptr::null_mut();
            call(reader, |_| {
                // SAFETY: the locale is NUL-terminated; the glue writes the handle.
                unsafe {
                    icu_names_open(
                        locale.as_ptr().cast(),
                        style,
                        u8::from(dialect),
                        u8::from(substitute),
                        &raw mut handle,
                    )
                }
            })?;
            Object::new(handle, icu_names_close)
        })
    }

    /// The name of a canonical `code`, or `None` where there is none.
    pub fn of(
        &self,
        names: u32,
        kind: Kind,
        code: &str,
        style: i32,
        substitute: bool,
    ) -> Result<Option<String>, Error> {
        let handle = self.cache.get(names)?.ptr();
        let code = c(code);
        let answer = call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live table and the code is NUL-terminated.
            unsafe {
                icu_names_of(
                    handle,
                    kind as i32,
                    code.as_ptr().cast(),
                    style,
                    u8::from(substitute),
                    answer,
                )
            }
        })?;
        Ok(answer.strings().next().map(str::to_owned))
    }
}
