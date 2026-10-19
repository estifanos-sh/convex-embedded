//! Display names (`glue/names.cpp`, V8's `js-display-names.cc`).

use std::ffi::{c_char, c_void};
use std::rc::Rc;

use crate::data::Reader;
use crate::{call, Bytes, Cache, Error, Object, Status};

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_names_open(
        tag: *const c_char,
        tag_length: usize,
        spec: *const c_char,
        length: usize,
        handle: *mut *mut c_void,
    ) -> Status;
    fn icu_names_of(
        handle: *mut c_void,
        kind: i32,
        code: *const c_char,
        code_length: usize,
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
    cache: Cache<Object>,
}

impl Names {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The names in the resolved `locale` with the shim's options string `spec`.
    pub fn open(&mut self, locale: &str, spec: &str) -> Result<u32, Error> {
        let reader = &self.reader;
        self.cache.index(&(locale, spec), || {
            let mut handle = std::ptr::null_mut();
            call(reader, |_| {
                // SAFETY: the strings live for the call; the glue writes the handle.
                unsafe {
                    icu_names_open(
                        locale.as_ptr().cast(),
                        locale.len(),
                        spec.as_ptr().cast(),
                        spec.len(),
                        &raw mut handle,
                    )
                }
            })?;
            Object::new(handle, icu_names_close)
        })
    }

    /// The name of a canonical `code`: one string, or none where there is none.
    pub fn of(
        &self,
        names: u32,
        kind: Kind,
        code: &str,
        style: i32,
        substitute: bool,
    ) -> Result<Bytes, Error> {
        let handle = self.cache.get(names)?.ptr();
        call(&self.reader, |answer| {
            // SAFETY: the handle is the glue's live table and the code lives for the call.
            unsafe {
                icu_names_of(
                    handle,
                    kind as i32,
                    code.as_ptr().cast(),
                    code.len(),
                    style,
                    u8::from(substitute),
                    answer,
                )
            }
        })
    }
}
