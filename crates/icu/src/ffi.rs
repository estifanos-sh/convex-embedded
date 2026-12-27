//! docs/spec/runtime/icu.yaml, Owned, Called

use std::ffi::{CStr, c_char};
use std::ptr::NonNull;

use crate::{Error, check, failed};

/// docs/spec/runtime/icu.yaml, Called
pub(crate) type Status = i32;

/// docs/spec/runtime/icu.yaml, Called
pub(crate) type UChar = u16;

/// docs/spec/runtime/icu.yaml, Called
pub(crate) type UBool = i8;

pub(crate) const ILLEGAL_ARGUMENT: Status = 1;
pub(crate) const BUFFER_OVERFLOW: Status = 15;

/// docs/spec/runtime/icu.yaml, Called
macro_rules! opaque {
    ($($name:ident),* $(,)?) => {
        $(
            #[repr(C)]
            pub(crate) struct $name {
                _private: [u8; 0],
            }
        )*
    };
}
pub(crate) use opaque;

opaque!(UEnumeration, UResourceBundle);

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uloc_forLanguageTag(
        tag: *const c_char,
        id: *mut c_char,
        capacity: i32,
        parsed: *mut i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_setKeywordValue(
        keyword: *const c_char,
        value: *const c_char,
        buffer: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_toLegacyKey(keyword: *const c_char) -> *const c_char;
    fn uloc_toLegacyType(keyword: *const c_char, value: *const c_char) -> *const c_char;
    fn uloc_getBaseName(
        id: *const c_char,
        name: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uenum_next(
        values: *mut UEnumeration,
        length: *mut i32,
        status: *mut Status,
    ) -> *const c_char;
    pub(crate) fn uenum_close(values: *mut UEnumeration);
    fn uloc_toUnicodeLocaleType(key: *const c_char, value: *const c_char) -> *const c_char;
    pub(crate) fn ures_open(
        package: *const c_char,
        locale: *const c_char,
        status: *mut Status,
    ) -> *mut UResourceBundle;
    pub(crate) fn ures_close(bundle: *mut UResourceBundle);
    fn ures_getByKeyWithFallback(
        bundle: *const UResourceBundle,
        key: *const c_char,
        fill: *mut UResourceBundle,
        status: *mut Status,
    ) -> *mut UResourceBundle;
    pub(crate) fn ures_getStringByKey(
        bundle: *const UResourceBundle,
        key: *const c_char,
        length: *mut i32,
        status: *mut Status,
    ) -> *const UChar;
    fn ures_openDirect(
        path: *const c_char,
        name: *const c_char,
        status: *mut Status,
    ) -> *mut UResourceBundle;
    fn ures_getByKey(
        bundle: *const UResourceBundle,
        key: *const c_char,
        fill: *mut UResourceBundle,
        status: *mut Status,
    ) -> *mut UResourceBundle;
    fn ures_getNextResource(
        bundle: *mut UResourceBundle,
        fill: *mut UResourceBundle,
        status: *mut Status,
    ) -> *mut UResourceBundle;
    fn ures_getKey(bundle: *const UResourceBundle) -> *const c_char;
    fn ures_getIntVector(
        bundle: *const UResourceBundle,
        length: *mut i32,
        status: *mut Status,
    ) -> *const i32;
}

/// docs/spec/runtime/icu.yaml, Called
fn answered<'a>(text: *const c_char) -> Option<&'a CStr> {
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    NonNull::new(text.cast_mut()).map(|text| unsafe { CStr::from_ptr(text.as_ptr()) })
}

/// docs/spec/runtime/icu.yaml, Locales
fn legacy_key(key: &CStr) -> Option<&'static CStr> {
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    answered(unsafe { uloc_toLegacyKey(key.as_ptr()) })
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn legacy_type<'a>(key: &CStr, value: &'a CStr) -> Option<&'a CStr> {
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    answered(unsafe { uloc_toLegacyType(key.as_ptr(), value.as_ptr()) })
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn unicode_type<'a>(key: &CStr, value: &'a CStr) -> Option<&'a CStr> {
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    answered(unsafe { uloc_toUnicodeLocaleType(key.as_ptr(), value.as_ptr()) })
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) enum Lazy<S, M> {
    Unmade(S),
    Made(M),
}

impl<S, M> Lazy<S, M> {
    pub(crate) fn get(
        &mut self,
        make: impl FnOnce(&S) -> Result<M, Error>,
    ) -> Result<&mut M, Error> {
        if let Self::Unmade(seed) = self {
            *self = Self::Made(make(seed)?);
        }
        match self {
            Self::Made(held) => Ok(held),
            Self::Unmade(_) => Err(failed(-1)),
        }
    }
}

/// docs/spec/runtime/icu.yaml, Owned
pub(crate) struct Owned<T> {
    ptr: NonNull<T>,
    close: unsafe extern "C" fn(*mut T),
}

impl<T> Owned<T> {
    /// docs/spec/runtime/icu.yaml, Owned
    pub(crate) fn found(
        close: unsafe extern "C" fn(*mut T),
        open: impl FnOnce(&mut Status) -> *mut T,
    ) -> Result<Option<Self>, Error> {
        let mut status = 0;
        let owned = NonNull::new(open(&mut status)).map(|ptr| Self { ptr, close });
        check(status)?;
        Ok(owned)
    }

    pub(crate) fn opened(
        close: unsafe extern "C" fn(*mut T),
        open: impl FnOnce(&mut Status) -> *mut T,
    ) -> Result<Self, Error> {
        Self::found(close, open)?.ok_or_else(|| failed(-1))
    }

    pub(crate) const fn ptr(&self) -> *mut T {
        self.ptr.as_ptr()
    }

    /// docs/spec/runtime/icu.yaml, Owned
    pub(crate) fn release(self) -> *mut T {
        std::mem::ManuallyDrop::new(self).ptr()
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/icu.yaml, Owned
        unsafe { (self.close)(self.ptr.as_ptr()) };
    }
}

/// docs/spec/runtime/icu.yaml, Called
const INLINE: usize = 96;

/// docs/spec/runtime/icu.yaml, Called
pub(crate) fn written<U: Copy + Default>(
    write: &mut dyn FnMut(*mut U, i32, &mut Status) -> i32,
) -> Result<Vec<U>, Error> {
    rewritten(&[], write)
}

/// docs/spec/runtime/icu.yaml, Called
fn rewritten<U: Copy + Default>(
    held: &[U],
    write: &mut dyn FnMut(*mut U, i32, &mut Status) -> i32,
) -> Result<Vec<U>, Error> {
    let room = |length: usize| i32::try_from(length).map_err(|_| failed(-1));
    let answered = |length: i32| usize::try_from(length).map_err(|_| failed(-1));
    let mut out = held.to_vec();
    out.resize(held.len() + INLINE, U::default());
    let mut status = 0;
    let capacity = room(out.len() - 1)?;
    let mut length = answered(write(out.as_mut_ptr(), capacity, &mut status))?;
    if status == BUFFER_OVERFLOW || length >= out.len() {
        out = held.to_vec();
        out.resize(length + 1, U::default());
        status = 0;
        length = answered(write(out.as_mut_ptr(), room(out.len())?, &mut status))?;
    }
    check(status)?;
    out.truncate(length);
    Ok(out)
}

/// docs/spec/runtime/icu.yaml, Called
pub(crate) fn enumerate(
    values: &Owned<UEnumeration>,
    each: &mut dyn FnMut(&[u8]),
) -> Result<(), Error> {
    loop {
        let mut status = 0;
        let mut length = 0;
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        let next = unsafe { uenum_next(values.ptr(), &raw mut length, &raw mut status) };
        check(status)?;
        if next.is_null() {
            return Ok(());
        }
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        each(unsafe {
            std::slice::from_raw_parts(next.cast(), usize::try_from(length).unwrap_or(0))
        });
    }
}

/// docs/spec/runtime/icu.yaml, Called
pub(crate) struct Chars(Vec<u8>);

impl Chars {
    pub(crate) fn of(text: impl AsRef<[u8]>) -> Self {
        Self::joined(&[text.as_ref()], b'_')
    }

    pub(crate) fn lowered(text: &str) -> Self {
        Self::of(text.to_ascii_lowercase())
    }

    pub(crate) fn joined(parts: &[&[u8]], separator: u8) -> Self {
        let mut out = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let part = part.split(|&byte| byte == 0).next().unwrap_or_default();
            if index > 0 && !part.is_empty() {
                out.push(separator);
            }
            out.extend_from_slice(part);
        }
        out.push(0);
        Self(out)
    }

    pub(crate) fn written(
        write: &mut dyn FnMut(*mut c_char, i32, &mut Status) -> i32,
    ) -> Result<Self, Error> {
        written::<u8>(&mut |out, capacity, status| write(out.cast(), capacity, status))
            .map(Self::of)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.c_str().to_bytes()
    }

    pub(crate) fn c_str(&self) -> &CStr {
        CStr::from_bytes_until_nul(&self.0).unwrap_or_default()
    }

    pub(crate) fn ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
    }

    /// docs/spec/runtime/icu.yaml, Locales
    pub(crate) fn keyword(&self, key: *const c_char, value: *const c_char) -> Result<Self, Error> {
        rewritten::<u8>(self.bytes(), &mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uloc_setKeywordValue(key, value, out.cast(), capacity, status) }
        })
        .map(Self::of)
    }
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) struct Id(Chars);

impl Id {
    pub(crate) fn tag(tag: &str) -> Result<Self, Error> {
        Self::read(&Chars::of(tag))
    }

    pub(crate) fn read(text: &Chars) -> Result<Self, Error> {
        let mut parsed = 0;
        let id = Chars::written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uloc_forLanguageTag(text.ptr(), out, capacity, &raw mut parsed, status) }
        })?;
        if usize::try_from(parsed).ok() != Some(text.bytes().len()) {
            return Err(failed(ILLEGAL_ARGUMENT));
        }
        Ok(Self(id))
    }

    pub(crate) fn keyword(&self, key: &CStr, value: &str) -> Result<Self, Error> {
        let value = Chars::of(value);
        let (Some(legacy), Some(value)) = (legacy_key(key), legacy_type(key, value.c_str())) else {
            return Err(failed(ILLEGAL_ARGUMENT));
        };
        self.0.keyword(legacy.as_ptr(), value.as_ptr()).map(Self)
    }

    pub(crate) fn without(&self, key: &CStr) -> Result<Self, Error> {
        let key = legacy_key(key).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        self.0.keyword(key.as_ptr(), std::ptr::null()).map(Self)
    }

    pub(crate) fn base(&self) -> Result<Self, Error> {
        Chars::written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uloc_getBaseName(self.ptr(), out, capacity, status) }
        })
        .map(Self)
    }

    pub(crate) const fn chars(&self) -> &Chars {
        &self.0
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    pub(crate) fn ptr(&self) -> *const c_char {
        self.0.ptr()
    }
}

/// docs/spec/runtime/icu.yaml, Owned
pub(crate) struct Bundle(Owned<UResourceBundle>);

impl Bundle {
    fn made(open: impl FnOnce(&mut Status) -> *mut UResourceBundle) -> Result<Self, Error> {
        Owned::opened(ures_close, open).map(Self)
    }

    pub(crate) fn direct(name: &CStr) -> Result<Self, Error> {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        Self::made(|status| unsafe { ures_openDirect(std::ptr::null(), name.as_ptr(), status) })
    }

    pub(crate) fn open(path: Option<&CStr>, locale: &Chars) -> Result<Self, Error> {
        let path = path.map_or(std::ptr::null(), CStr::as_ptr);
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        Self::made(|status| unsafe { ures_open(path, locale.ptr(), status) })
    }

    pub(crate) fn exact(path: Option<&CStr>, locale: &Chars) -> Option<Self> {
        let path = path.map_or(std::ptr::null(), CStr::as_ptr);
        let mut answered = 0;
        let bundle = Self::made(|status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let made = unsafe { ures_open(path, locale.ptr(), status) };
            answered = *status;
            made
        });
        bundle.ok().filter(|_| answered == 0)
    }

    pub(crate) fn child(&self, key: &CStr) -> Result<Self, Error> {
        Self::made(|status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { ures_getByKey(self.0.ptr(), key.as_ptr(), std::ptr::null_mut(), status) }
        })
    }

    pub(crate) fn exact_child(&self, key: &CStr) -> Option<Self> {
        let mut answered = 0;
        let bundle = Self::made(|status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let made =
                unsafe { ures_getByKey(self.0.ptr(), key.as_ptr(), std::ptr::null_mut(), status) };
            answered = *status;
            made
        });
        bundle.ok().filter(|_| answered == 0)
    }

    pub(crate) fn fallback_child(&self, key: &CStr) -> Result<Self, Error> {
        Self::made(|status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                ures_getByKeyWithFallback(self.0.ptr(), key.as_ptr(), std::ptr::null_mut(), status)
            }
        })
    }

    pub(crate) fn string(&self, key: &CStr) -> Result<&[UChar], Error> {
        let (mut length, mut status) = (0, 0);
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        let text = unsafe {
            ures_getStringByKey(self.0.ptr(), key.as_ptr(), &raw mut length, &raw mut status)
        };
        check(status)?;
        if text.is_null() {
            return Err(failed(-1));
        }
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        Ok(unsafe { std::slice::from_raw_parts(text, usize::try_from(length).unwrap_or(0)) })
    }

    pub(crate) fn ints(&self) -> Result<&[i32], Error> {
        let (mut length, mut status) = (0, 0);
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        let vector = unsafe { ures_getIntVector(self.0.ptr(), &raw mut length, &raw mut status) };
        check(status)?;
        if vector.is_null() {
            return Ok(&[]);
        }
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        Ok(unsafe { std::slice::from_raw_parts(vector, usize::try_from(length).unwrap_or(0)) })
    }

    pub(crate) fn keys(&self, each: &mut dyn FnMut(&[u8]) -> bool) {
        let mut fill: Option<Owned<UResourceBundle>> = None;
        loop {
            let mut status = 0;
            let held = fill.as_ref().map_or(std::ptr::null_mut(), Owned::ptr);
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let next = unsafe { ures_getNextResource(self.0.ptr(), held, &raw mut status) };
            let Some(ptr) = NonNull::new(next) else {
                return;
            };
            fill.get_or_insert_with(|| Owned {
                ptr,
                close: ures_close,
            });
            if status > 0 {
                return;
            }
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let key = unsafe { ures_getKey(next) };
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            if key.is_null() || each(unsafe { CStr::from_ptr(key) }.to_bytes()) {
                return;
            }
        }
    }
}
