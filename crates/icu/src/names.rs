//! Display names (V8's `js-display-names.cc`).

use std::cell::OnceCell;
use std::ffi::c_char;
use std::rc::Rc;

use crate::data::Reader;
use crate::{
    opaque, uloc_toLegacyType, Bytes, Cache, Error, Id, Owned, Spec, Status, UBool, UChar, Units,
};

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

/// The date fields `Intl.DisplayNames` names, and ICU's `UDateTimePatternField` of each.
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
    pub(crate) fn ucurr_getName(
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

/// One locale's names; the date field names are opened at the first one asked for.
struct Table {
    names: Owned<ULocaleDisplayNames>,
    locale: Id,
    generator: OnceCell<Owned<UDateTimePatternGenerator>>,
}

/// `Intl.DisplayNames`' name tables.
pub struct Names {
    cache: Cache<Table>,
    reader: Rc<Reader>,
}

impl Names {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
        }
    }

    /// The names in the resolved `locale` with the shim's options string `spec`: `style` `0`
    /// long, `1` short, `2` narrow; `dialect=1` for dialect names; `substitute=1` to fall back to
    /// the code.
    #[inline(never)]
    pub fn open(&mut self, locale: &str, spec: &str) -> Result<u32, Error> {
        let reader = &self.reader;
        self.cache
            .index(&[locale.as_bytes(), spec.as_bytes()], |_| {
                reader.with(|| {
                    let spec = Spec(spec);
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
                    let mut status = 0;
                    // SAFETY: the id is NUL-terminated and the contexts live for the call.
                    let names = unsafe {
                        uldn_openForContext(locale.ptr(), contexts.as_ptr(), 4, &raw mut status)
                    };
                    Ok(Table {
                        names: Owned::new(names, status, uldn_close)?,
                        locale,
                        generator: OnceCell::new(),
                    })
                })?
            })
    }

    /// The name of a canonical `code` (a language tag, region, script, currency, calendar or date
    /// field): one string, or none where there is none.
    #[inline(never)]
    pub fn of(
        &self,
        names: u32,
        kind: Kind,
        code: &str,
        style: i32,
        substitute: bool,
    ) -> Result<Bytes, Error> {
        let table = self.cache.get(names)?;
        self.reader.with(|| {
            let mut answer = Bytes::default();
            let name = table.name(kind, code, style, substitute)?;
            let units = match &name {
                Name::Written(units) => units.units(),
                Name::Held(units) => units,
                Name::Code => {
                    if !code.is_empty() {
                        answer.writer().text(code.as_bytes());
                    }
                    return Ok(answer);
                }
                Name::None => &[],
            };
            if !units.is_empty() {
                answer.writer().units(units);
            }
            Ok(answer)
        })?
    }
}

/// A name ICU wrote, or one of its own data, or the code itself, or none.
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "one lives on the stack for a call; boxing the written name would allocate it"
    )
)]
enum Name {
    Written(Units),
    Held(&'static [UChar]),
    Code,
    None,
}

impl Table {
    fn name(&self, kind: Kind, code: &str, style: i32, substitute: bool) -> Result<Name, Error> {
        let names = self.names.ptr();
        let text = crate::Chars::of(code);
        // A name ICU refuses (`isBogus` where there is none) is no name.
        let written = |write: &dyn Fn(*mut UChar, i32, &mut Status) -> i32| {
            Ok(
                Units::written(&mut |out, capacity, status| write(out, capacity, status))
                    .map_or(Name::None, Name::Written),
            )
        };
        match kind {
            Kind::Language => {
                let locale = Id::tag(code)?;
                written(&|out, capacity, status| {
                    // SAFETY: the table is live, the id NUL-terminated, and `out` holds `capacity`.
                    unsafe { uldn_localeDisplayName(names, locale.ptr(), out, capacity, status) }
                })
            }
            Kind::Region => written(&|out, capacity, status| {
                // SAFETY: as above.
                unsafe { uldn_regionDisplayName(names, text.ptr(), out, capacity, status) }
            }),
            Kind::Script => written(&|out, capacity, status| {
                // SAFETY: as above.
                unsafe { uldn_scriptDisplayName(names, text.ptr(), out, capacity, status) }
            }),
            Kind::Calendar => {
                // SAFETY: both are NUL-terminated; ICU answers a static string or null.
                let legacy = unsafe { uloc_toLegacyType(c"calendar".as_ptr(), text.ptr()) };
                let value = if legacy.is_null() { text.ptr() } else { legacy };
                written(&|out, capacity, status| {
                    // SAFETY: as above.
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
            }
            Kind::Currency => self.currency(code, substitute),
            Kind::Field => self.field(code, style),
        }
    }

    fn currency(&self, code: &str, substitute: bool) -> Result<Name, Error> {
        let mut upper = [0; 8];
        for (slot, byte) in upper.iter_mut().zip(code.bytes().take(7)) {
            *slot = UChar::from(byte.to_ascii_uppercase());
        }
        let (mut choice, mut length, mut status) = (0, 0, 0);
        // SAFETY: the code is NUL-terminated within its 8 units, the id is NUL-terminated, and
        // ICU answers its own static name.
        let name = unsafe {
            ucurr_getName(
                upper.as_ptr(),
                self.locale.ptr(),
                LONG_NAME,
                &raw mut choice,
                &raw mut length,
                &raw mut status,
            )
        };
        crate::check(status)?;
        if status == USING_DEFAULT_WARNING {
            return Ok(if substitute { Name::Code } else { Name::None });
        }
        match usize::try_from(length) {
            // SAFETY: ICU answered `length` units of its own data, which lives as long as ICU.
            Ok(length) if !name.is_null() => Ok(Name::Held(unsafe {
                std::slice::from_raw_parts(name, length)
            })),
            _ => Ok(Name::None),
        }
    }

    fn field(&self, code: &str, style: i32) -> Result<Name, Error> {
        let Some(&(_, field)) = FIELDS.iter().find(|(name, _)| *name == code) else {
            return Ok(Name::None);
        };
        let generator = crate::lazily(&self.generator, || {
            let mut status = 0;
            // SAFETY: the id is NUL-terminated.
            let made = unsafe { udatpg_open(self.locale.ptr(), &raw mut status) };
            let made = Owned::new(made, status, udatpg_close)?;
            Ok(made)
        })?;
        let width = match style {
            0 | 1 => style,
            _ => 2,
        };
        Units::written(&mut |out, capacity, status| {
            // SAFETY: the generator is live and `out` holds `capacity` units.
            unsafe {
                udatpg_getFieldDisplayName(generator.ptr(), field, width, out, capacity, status)
            }
        })
        .map(Name::Written)
    }
}
