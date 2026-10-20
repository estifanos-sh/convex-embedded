//! Plural rules (V8's `js-plural-rules.cc`): ICU's rules for a locale, selecting over the number
//! V8's formatter rounds it to.

use std::cell::OnceCell;
use std::rc::Rc;

use crate::data::Reader;
use crate::number::{
    Options, Results, Skeleton, UFormattedNumber, UFormattedNumberRange, UNumberFormatter,
    UNumberRangeFormatter, Value,
};
use crate::{
    check, enumerate, failed, opaque, Bytes, Cache, Error, Id, Owned, Status, UChar, UEnumeration,
    Writer,
};

opaque!(UPluralRules);

const CARDINAL: i32 = 0;
const ORDINAL: i32 = 1;

/// The categories in the order V8 answers them.
const CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uplrules_openForType(
        locale: *const std::ffi::c_char,
        kind: i32,
        status: *mut Status,
    ) -> *mut UPluralRules;
    fn uplrules_close(rules: *mut UPluralRules);
    fn uplrules_selectFormatted(
        rules: *const UPluralRules,
        number: *const UFormattedNumber,
        keyword: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uplrules_selectForRange(
        rules: *const UPluralRules,
        range: *const UFormattedNumberRange,
        keyword: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uplrules_getKeywords(rules: *const UPluralRules, status: *mut Status) -> *mut UEnumeration;
}

/// One locale's rules and the formatter that rounds what they select over; the range formatter
/// is built at the first range.
struct Plural {
    rules: Owned<UPluralRules>,
    formatter: Owned<UNumberFormatter>,
    range: OnceCell<Owned<UNumberRangeFormatter>>,
}

/// `Intl.PluralRules`' rules.
pub struct Plurals {
    cache: Cache<Plural>,
    results: Results,
    reader: Rc<Reader>,
}

impl Plurals {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
            results: Results::new(),
        }
    }

    /// The rules for the resolved `locale`, cardinal or `ordinal`, rounding as the shim's
    /// options string `spec` says, and what they answered: their categories in V8's order.
    #[inline(never)]
    pub fn open(&mut self, locale: &str, ordinal: bool, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let kind: &[u8] = if ordinal { b"o" } else { b"c" };
        let at = self
            .cache
            .index(&[locale.as_bytes(), kind, spec.as_bytes()], |out| {
                reader.with(|| Plural::open(locale, ordinal, &Options::of(spec), out))?
            })?;
        Ok((at, self.cache.answer(at)?))
    }

    /// The category of `value`.
    #[inline(never)]
    pub fn select(&self, rules: u32, value: f64) -> Result<Bytes, Error> {
        let plural = self.cache.get(rules)?;
        self.reader.with(|| {
            self.results
                .format(&plural.formatter, Value::Double(value), |result| {
                    keyword(|out, capacity, status| {
                        // SAFETY: the rules and the result are live; `out` holds `capacity` units.
                        unsafe {
                            uplrules_selectFormatted(
                                plural.rules.ptr(),
                                result.ptr(),
                                out,
                                capacity,
                                status,
                            )
                        }
                    })
                })
        })?
    }

    /// The category of the range from `start` to `end`.
    #[inline(never)]
    pub fn range(&self, rules: u32, start: f64, end: f64) -> Result<Bytes, Error> {
        let plural = self.cache.get(rules)?;
        self.reader.with(|| {
            let range = crate::lazily(&plural.range, || {
                let mut key = self.cache.key(rules)?;
                let tag = key.next().unwrap_or_default();
                let spec = key.nth(1).unwrap_or_default();
                let made = Plural::skeleton(&Options::of(spec)).range(&Id::tag(tag)?)?;
                Ok(made)
            })?;
            let unreached = |_| Err(failed(-1));
            self.results.range(
                range,
                Value::Double(start),
                Value::Double(end),
                unreached,
                |result| {
                    keyword(|out, capacity, status| {
                        // SAFETY: the rules and the result are live; `out` holds `capacity` units.
                        unsafe {
                            uplrules_selectForRange(
                                plural.rules.ptr(),
                                result.ptr(),
                                out,
                                capacity,
                                status,
                            )
                        }
                    })
                },
            )
        })?
    }
}

impl Plural {
    fn open(
        tag: &str,
        ordinal: bool,
        spec: &Options<'_>,
        out: &mut Writer<'_>,
    ) -> Result<Self, Error> {
        let kind = if ordinal { ORDINAL } else { CARDINAL };
        let mut resolved = Id::tag(tag)?;
        let rules = if let Ok(rules) = Self::rules(&resolved, kind) {
            rules
        } else {
            resolved = resolved.base()?;
            Self::rules(&resolved, kind)?
        };
        let mut status = 0;
        // SAFETY: the rules are live.
        let keywords = unsafe { uplrules_getKeywords(rules.ptr(), &raw mut status) };
        let mut found = 0u8;
        enumerate(
            &Owned::new(keywords, status, crate::uenum_close)?,
            &mut |keyword| {
                if let Some(at) = CATEGORIES
                    .iter()
                    .position(|category| category.as_bytes() == keyword)
                {
                    found |= 1 << at;
                }
            },
        )?;
        for (at, category) in CATEGORIES.iter().enumerate() {
            if found & (1 << at) != 0 {
                out.text(category.as_bytes());
            }
        }
        Ok(Self {
            rules,
            formatter: Self::skeleton(spec).formatter(&resolved)?,
            range: OnceCell::new(),
        })
    }

    fn rules(id: &Id, kind: i32) -> Result<Owned<UPluralRules>, Error> {
        let mut status = 0;
        // SAFETY: the id is NUL-terminated.
        let made = unsafe { uplrules_openForType(id.ptr(), kind, &raw mut status) };
        Owned::new(made, status, uplrules_close)
    }

    /// The notation and digits of the options, rounding half up where they name no mode.
    fn skeleton(spec: &Options<'_>) -> Skeleton {
        let mut skeleton = Skeleton::new();
        skeleton.digits(spec);
        skeleton.notation(spec);
        skeleton
    }
}

/// The keyword `select` writes as UTF-16, as an answer.
fn keyword(select: impl FnOnce(*mut UChar, i32, &mut Status) -> i32) -> Result<Bytes, Error> {
    let mut units = [0; 16];
    let mut status = 0;
    let length = select(units.as_mut_ptr(), 16, &mut status);
    check(status)?;
    let mut answer = Bytes::default();
    answer.writer().units(
        units
            .get(..usize::try_from(length).unwrap_or(0))
            .unwrap_or_default(),
    );
    Ok(answer)
}
