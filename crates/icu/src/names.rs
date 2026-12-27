//! docs/spec/runtime/icu.yaml, Named

use std::ffi::{CStr, c_char};
use std::ptr::NonNull;

use crate::ffi::{Chars, Id, Lazy, Owned, Status, UBool, UChar, legacy_type, opaque, written};
use crate::{Bytes, Error, Icu, Spec, check};

opaque!(ULocaleDisplayNames, UDateTimePatternGenerator);

const STANDARD_NAMES: i32 = 0;
const DIALECT_NAMES: i32 = 1;
const CAPITALIZATION_NONE: i32 = 1 << 8;
const LENGTH_FULL: i32 = 2 << 8;
const LENGTH_SHORT: i32 = (2 << 8) + 1;
const SUBSTITUTE: i32 = 3 << 8;
const NO_SUBSTITUTE: i32 = (3 << 8) + 1;
const LONG_NAME: i32 = 1;
const USING_DEFAULT_WARNING: Status = -127;

/// docs/spec/runtime/icu.yaml, Named
const FIELDS: [(&str, i32); 12] = [
    ("era", 0),
    ("year", 1),
    ("quarter", 2),
    ("month", 3),
    ("weekOfYear", 4),
    ("weekday", 6),
    ("day", 9),
    ("dayPeriod", 10),
    ("hour", 11),
    ("minute", 12),
    ("second", 13),
    ("timeZoneName", 15),
];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uldn_openForContext(
        locale: *const c_char,
        contexts: *const i32,
        length: i32,
        status: *mut Status,
    ) -> *mut ULocaleDisplayNames;
    fn uldn_close(names: *mut ULocaleDisplayNames);
    fn uldn_localeDisplayName(
        names: *const ULocaleDisplayNames,
        locale: *const c_char,
        result: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uldn_regionDisplayName(
        names: *const ULocaleDisplayNames,
        region: *const c_char,
        result: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uldn_scriptDisplayName(
        names: *const ULocaleDisplayNames,
        script: *const c_char,
        result: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uldn_keyValueDisplayName(
        names: *const ULocaleDisplayNames,
        key: *const c_char,
        value: *const c_char,
        result: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn ucurr_getName(
        currency: *const UChar,
        locale: *const c_char,
        style: i32,
        choice: *mut UBool,
        length: *mut i32,
        status: *mut Status,
    ) -> *const UChar;
    pub(crate) fn udatpg_open(
        locale: *const c_char,
        status: *mut Status,
    ) -> *mut UDateTimePatternGenerator;
    pub(crate) fn udatpg_close(generator: *mut UDateTimePatternGenerator);
    fn udatpg_getFieldDisplayName(
        generator: *const UDateTimePatternGenerator,
        field: i32,
        width: i32,
        name: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
}

/// docs/spec/runtime/icu.yaml, Named
pub(crate) fn currency_name(
    code: &[UChar],
    locale: &CStr,
) -> Result<(Option<&'static [UChar]>, Status), Error> {
    let (mut choice, mut length, mut status) = (0, 0, 0);
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let name = unsafe {
        ucurr_getName(
            code.as_ptr(),
            locale.as_ptr(),
            LONG_NAME,
            &raw mut choice,
            &raw mut length,
            &raw mut status,
        )
    };
    check(status)?;
    let name = NonNull::new(name.cast_mut()).zip(usize::try_from(length).ok());
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let name =
        name.map(|(name, length)| unsafe { std::slice::from_raw_parts(name.as_ptr(), length) });
    Ok((name, status))
}

/// docs/spec/runtime/icu.yaml, Named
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

/// docs/spec/runtime/icu.yaml, Named
pub(crate) struct Table {
    names: Owned<ULocaleDisplayNames>,
    locale: Id,
    generator: Lazy<(), Owned<UDateTimePatternGenerator>>,
}

impl Table {
    /// docs/spec/runtime/icu.yaml, Named
    fn open(locale: &str, spec: Spec<'_>) -> Result<Self, Error> {
        let locale = Id::tag(locale)?;
        let contexts = [
            if spec.get("substitute") == "1" {
                SUBSTITUTE
            } else {
                NO_SUBSTITUTE
            },
            if spec.get("dialect") == "1" {
                DIALECT_NAMES
            } else {
                STANDARD_NAMES
            },
            CAPITALIZATION_NONE,
            if spec.number("style") == 0 {
                LENGTH_FULL
            } else {
                LENGTH_SHORT
            },
        ];
        let names = Owned::opened(uldn_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { uldn_openForContext(locale.ptr(), contexts.as_ptr(), 4, status) }
        })?;
        Ok(Self {
            names,
            locale,
            generator: Lazy::Unmade(()),
        })
    }

    /// docs/spec/runtime/icu.yaml, Named
    fn name(
        &mut self,
        kind: Kind,
        code: &str,
        style: i32,
        substitute: bool,
    ) -> Result<Option<Vec<UChar>>, Error> {
        let names = self.names.ptr();
        let text = Chars::of(code);
        Ok(match kind {
            Kind::Language => {
                let locale = Id::tag(code)?;
                written(&mut |out, capacity, status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { uldn_localeDisplayName(names, locale.ptr(), out, capacity, status) }
                })
                .ok()
            }
            Kind::Region => written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { uldn_regionDisplayName(names, text.ptr(), out, capacity, status) }
            })
            .ok(),
            Kind::Script => written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { uldn_scriptDisplayName(names, text.ptr(), out, capacity, status) }
            })
            .ok(),
            Kind::Calendar => {
                let code = text.c_str();
                let value = legacy_type(c"calendar", code).unwrap_or(code).as_ptr();
                written(&mut |out, capacity, status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe {
                        uldn_keyValueDisplayName(
                            names,
                            c"calendar".as_ptr(),
                            value,
                            out,
                            capacity,
                            status,
                        )
                    }
                })
                .ok()
            }
            Kind::Currency => self.currency(code, substitute)?,
            Kind::Field => self.field(code, style)?,
        })
    }

    fn currency(&self, code: &str, substitute: bool) -> Result<Option<Vec<UChar>>, Error> {
        let mut upper = [0; 8];
        for (slot, byte) in upper.iter_mut().zip(code.bytes().take(7)) {
            *slot = UChar::from(byte.to_ascii_uppercase());
        }
        let (name, status) = currency_name(&upper, self.locale.chars().c_str())?;
        if status == USING_DEFAULT_WARNING {
            return Ok(substitute.then(|| code.encode_utf16().collect()));
        }
        Ok(name.map(<[UChar]>::to_vec))
    }

    fn field(&mut self, code: &str, style: i32) -> Result<Option<Vec<UChar>>, Error> {
        let Some(&(_, field)) = FIELDS.iter().find(|(name, _)| *name == code) else {
            return Ok(None);
        };
        let locale = &self.locale;
        let generator = self.generator.get(|()| {
            Owned::opened(udatpg_close, |status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { udatpg_open(locale.ptr(), status) }
            })
        })?;
        let width = match style {
            0 | 1 => style,
            _ => 2,
        };
        written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                udatpg_getFieldDisplayName(generator.ptr(), field, width, out, capacity, status)
            }
        })
        .map(Some)
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Named
    #[inline(never)]
    pub fn names_open(&mut self, locale: &str, spec: &str) -> Result<u32, Error> {
        let reader = &self.reader;
        self.names
            .index(&[locale.as_bytes(), spec.as_bytes()], |_| {
                reader.with(|| Table::open(locale, Spec(spec)))?
            })
    }

    /// docs/spec/runtime/icu.yaml, Named
    #[inline(never)]
    pub fn name_of(
        &mut self,
        at: u32,
        kind: Kind,
        code: &str,
        style: i32,
        substitute: bool,
    ) -> Result<Bytes, Error> {
        let table = self.names.get(at)?;
        self.reader.with(|| {
            let mut answer = Bytes::default();
            let name = table.name(kind, code, style, substitute)?;
            if let Some(units) = name.filter(|units| !units.is_empty()) {
                answer.writer().units(&units);
            }
            Ok(answer)
        })?
    }
}
