//! Locales as V8 14.9 reads them from ICU (`src/objects/intl-objects.cc`): canonical language
//! tags, each service's available locales, and the extension values ICU accepts.
//!
//! V8 builds a service's whole set of available locales at its first use, opening every locale's
//! bundle to validate it; here one candidate's membership is decided by the same test over the
//! locales that could produce it, so only their bundles are read.
//!
//! ICU canonicalizes a locale only in C++ (`Locale::canonicalize`). Its alias step
//! (`AliasReplacer`, `common/locid.cpp`) is ported here over the same `metadata` bundle, its
//! quirks kept, since every one of them shows in a tag `Intl` answers: ICU loads every alias into
//! tables of its own at its first canonicalization, where this looks each up in the bundle.

use std::cell::{OnceCell, RefCell};
use std::ffi::{c_char, CStr};
use std::rc::Rc;

use rustc_hash::FxHashMap;

use crate::data::Reader;
use crate::date::{
    uloc_toUnicodeLocaleType, ures_close, ures_getStringByKey, ures_open, UResourceBundle,
};
use crate::names::ucurr_getName;
use crate::number::{
    unumsys_close, unumsys_getName, unumsys_isAlgorithmic, unumsys_open, UNumberingSystem,
};
use crate::{
    enumerate, failed, opaque, uenum_close, Bytes, Chars, Error, Id, Owned, Status, UBool, UChar,
    UEnumeration, ILLEGAL_ARGUMENT,
};

opaque!(ULocaleBuilder);

const MISSING_RESOURCE: Status = 2;
const INVALID_FORMAT: Status = 3;
const INDEX_OUTOFBOUNDS: Status = 8;
const AVAILABLE_WITH_LEGACY_ALIASES: i32 = 2;
const ZONE_CANONICAL_LOCATION: i32 = 2;
const SUNDAY: i32 = 1;
const SATURDAY: i32 = 7;
/// Monday to Saturday, then Sunday (`UCalendarDaysOfWeek`).
const DAYS: [i32; 7] = [2, 3, 4, 5, 6, 7, 1];
/// `Calendar::setWeekData`'s week before any data: Sunday first, one day, a Saturday-Sunday
/// weekend whole.
const WEEK: [i32; 6] = [SUNDAY, 1, SATURDAY, 0, SUNDAY, DAY_MILLIS];
const DAY_MILLIS: i32 = 86_400_000;
/// `fw`'s values, Sunday first (`Calendar::setWeekData`).
const FIRST_DAYS: [&[u8]; 7] = [b"sun", b"mon", b"tue", b"wed", b"thu", b"fri", b"sat"];
/// `gValidRegionMap` (`loclikely.cpp`): a bit for each two-letter region, `AA` first.
const VALID_REGIONS: [u32; 22] = [
    0xeedf_597c,
    0xdedd_bdef,
    0x1594_3f3f,
    0x0e00_d580,
    0xb009_5c00,
    0x0015_fb9f,
    0x781c_068d,
    0x0340_400f,
    0xf42b_1d00,
    0xfd4f_8141,
    0x25d7_fffc,
    0x0100_084b,
    0x538f_3c40,
    0x4000_0001,
    0xfdf1_5100,
    0x9fbb_7ae7,
    0x0410_419a,
    0x0040_8557,
    0x0000_4002,
    0x0010_0001,
    0x0040_0408,
    0x0000_0001,
];
const CURRENCY_COMMON: u32 = 1;
const CURRENCY_NON_DEPRECATED: u32 = 8;
const LONG_NAME: i32 = 1;
/// A language subtag this long makes ICU's `Locale` bogus (`ULOC_LANG_CAPACITY`).
const LANGUAGE_CAPACITY: usize = 12;
/// `U_ICUDATA_NAME U_TREE_SEPARATOR_STRING "coll"`: the collation tree of ICU's data.
const COLLATION: &CStr = c"icudt77l-coll";

/// `KNOWN_CANONICALIZED` (`locid.cpp`): ids ICU skips the alias step for, sorted.
const KNOWN: [&[u8]; 178] = [
    b"af",
    b"af_ZA",
    b"am",
    b"am_ET",
    b"ar",
    b"ar_001",
    b"as",
    b"as_IN",
    b"az",
    b"az_AZ",
    b"be",
    b"be_BY",
    b"bg",
    b"bg_BG",
    b"bn",
    b"bn_IN",
    b"bs",
    b"bs_BA",
    b"c",
    b"ca",
    b"ca_ES",
    b"cs",
    b"cs_CZ",
    b"cy",
    b"cy_GB",
    b"da",
    b"da_DK",
    b"de",
    b"de_DE",
    b"el",
    b"el_GR",
    b"en",
    b"en_GB",
    b"en_US",
    b"es",
    b"es_419",
    b"es_ES",
    b"et",
    b"et_EE",
    b"eu",
    b"eu_ES",
    b"fa",
    b"fa_IR",
    b"fi",
    b"fi_FI",
    b"fil",
    b"fil_PH",
    b"fr",
    b"fr_FR",
    b"ga",
    b"ga_IE",
    b"gl",
    b"gl_ES",
    b"gu",
    b"gu_IN",
    b"he",
    b"he_IL",
    b"hi",
    b"hi_IN",
    b"hr",
    b"hr_HR",
    b"hu",
    b"hu_HU",
    b"hy",
    b"hy_AM",
    b"id",
    b"id_ID",
    b"is",
    b"is_IS",
    b"it",
    b"it_IT",
    b"ja",
    b"ja_JP",
    b"jv",
    b"jv_ID",
    b"ka",
    b"ka_GE",
    b"kk",
    b"kk_KZ",
    b"km",
    b"km_KH",
    b"kn",
    b"kn_IN",
    b"ko",
    b"ko_KR",
    b"ky",
    b"ky_KG",
    b"lo",
    b"lo_LA",
    b"lt",
    b"lt_LT",
    b"lv",
    b"lv_LV",
    b"mk",
    b"mk_MK",
    b"ml",
    b"ml_IN",
    b"mn",
    b"mn_MN",
    b"mr",
    b"mr_IN",
    b"ms",
    b"ms_MY",
    b"my",
    b"my_MM",
    b"nb",
    b"nb_NO",
    b"ne",
    b"ne_NP",
    b"nl",
    b"nl_NL",
    b"no",
    b"or",
    b"or_IN",
    b"pa",
    b"pa_IN",
    b"pl",
    b"pl_PL",
    b"ps",
    b"ps_AF",
    b"pt",
    b"pt_BR",
    b"pt_PT",
    b"ro",
    b"ro_RO",
    b"ru",
    b"ru_RU",
    b"sd",
    b"sd_IN",
    b"si",
    b"si_LK",
    b"sk",
    b"sk_SK",
    b"sl",
    b"sl_SI",
    b"so",
    b"so_SO",
    b"sq",
    b"sq_AL",
    b"sr",
    b"sr_Cyrl_RS",
    b"sr_Latn",
    b"sr_RS",
    b"sv",
    b"sv_SE",
    b"sw",
    b"sw_TZ",
    b"ta",
    b"ta_IN",
    b"te",
    b"te_IN",
    b"th",
    b"th_TH",
    b"tk",
    b"tk_TM",
    b"tr",
    b"tr_TR",
    b"uk",
    b"uk_UA",
    b"ur",
    b"ur_PK",
    b"uz",
    b"uz_UZ",
    b"vi",
    b"vi_VN",
    b"yue",
    b"yue_HK",
    b"yue_Hant",
    b"yue_Hant_HK",
    b"zh",
    b"zh_CN",
    b"zh_Hans",
    b"zh_Hans_CN",
    b"zh_Hant",
    b"zh_Hant_TW",
    b"zh_TW",
    b"zu",
    b"zu_ZA",
];

/// The units `Intl.supportedValuesOf("unit")` lists (`IsSanctionedUnitIdentifier`).
const UNITS: [&[u8]; 45] = [
    b"acre",
    b"bit",
    b"byte",
    b"celsius",
    b"centimeter",
    b"day",
    b"degree",
    b"fahrenheit",
    b"fluid-ounce",
    b"foot",
    b"gallon",
    b"gigabit",
    b"gigabyte",
    b"gram",
    b"hectare",
    b"hour",
    b"inch",
    b"kilobit",
    b"kilobyte",
    b"kilogram",
    b"kilometer",
    b"liter",
    b"megabit",
    b"megabyte",
    b"meter",
    b"microsecond",
    b"mile",
    b"mile-scandinavian",
    b"milliliter",
    b"millimeter",
    b"millisecond",
    b"minute",
    b"month",
    b"nanosecond",
    b"ounce",
    b"percent",
    b"petabyte",
    b"pound",
    b"second",
    b"stone",
    b"terabit",
    b"terabyte",
    b"week",
    b"yard",
    b"year",
];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uloc_canonicalize(
        id: *const c_char,
        name: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_getName(
        id: *const c_char,
        name: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_toLanguageTag(
        id: *const c_char,
        tag: *mut c_char,
        capacity: i32,
        strict: UBool,
        status: *mut Status,
    ) -> i32;
    fn uloc_getKeywordValue(
        id: *const c_char,
        keyword: *const c_char,
        value: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_openKeywords(id: *const c_char, status: *mut Status) -> *mut UEnumeration;
    fn uloc_addLikelySubtags(
        id: *const c_char,
        out: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_minimizeSubtags(
        id: *const c_char,
        out: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn uloc_isRightToLeft(id: *const c_char) -> UBool;
    fn uloc_openAvailableByType(kind: i32, status: *mut Status) -> *mut UEnumeration;
    fn ulocbld_open() -> *mut ULocaleBuilder;
    fn ulocbld_close(builder: *mut ULocaleBuilder);
    fn ulocbld_setLocale(builder: *mut ULocaleBuilder, id: *const c_char, length: i32);
    fn ulocbld_setLanguageTag(builder: *mut ULocaleBuilder, tag: *const c_char, length: i32);
    fn ulocbld_setLanguage(builder: *mut ULocaleBuilder, language: *const c_char, length: i32);
    fn ulocbld_setScript(builder: *mut ULocaleBuilder, script: *const c_char, length: i32);
    fn ulocbld_buildLocaleID(
        builder: *mut ULocaleBuilder,
        id: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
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
    fn ucol_countAvailable() -> i32;
    fn ucol_getAvailable(index: i32) -> *const c_char;
    fn ucol_getKeywordValues(keyword: *const c_char, status: *mut Status) -> *mut UEnumeration;
    fn ucol_getKeywordValuesForLocale(
        key: *const c_char,
        id: *const c_char,
        common: UBool,
        status: *mut Status,
    ) -> *mut UEnumeration;
    fn ucal_getKeywordValuesForLocale(
        key: *const c_char,
        id: *const c_char,
        common: UBool,
        status: *mut Status,
    ) -> *mut UEnumeration;
    fn ucal_openTimeZoneIDEnumeration(
        kind: i32,
        region: *const c_char,
        offset: *const i32,
        status: *mut Status,
    ) -> *mut UEnumeration;
    fn ures_getIntVector(
        bundle: *const UResourceBundle,
        length: *mut i32,
        status: *mut Status,
    ) -> *const i32;
    fn unumsys_openByName(name: *const c_char, status: *mut Status) -> *mut UNumberingSystem;
    fn unumsys_openAvailableNames(status: *mut Status) -> *mut UEnumeration;
    fn ucurr_openISOCurrencies(kind: u32, status: *mut Status) -> *mut UEnumeration;
}

/// What `Intl.supportedValuesOf` lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Values {
    Calendar = 0,
    Collation = 1,
    Currency = 2,
    NumberingSystem = 3,
    TimeZone = 4,
    Unit = 5,
}

/// The keyword values `Intl.Locale` lists for a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Keywords {
    Calendars = 0,
    Collations = 1,
}

/// A service whose available locales V8 resolves against, as the shim names it (`intl/icu.ts`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Service {
    Collator,
    Number,
    Date,
    Plural,
    List,
    Segmenter,
}

impl Service {
    fn decode(name: &str) -> Option<Self> {
        Some(match name {
            "collator" => Self::Collator,
            "number" => Self::Number,
            "date" => Self::Date,
            "plural" => Self::Plural,
            "list" => Self::List,
            "segmenter" => Self::Segmenter,
            _ => return None,
        })
    }
}

/// Locale identifiers, each service's membership answers kept once found.
pub struct Locales {
    available: FxHashMap<(String, String), bool>,
    aliases: OnceCell<Aliases>,
    weeks: OnceCell<Table>,
    reader: Rc<Reader>,
}

impl Locales {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            available: FxHashMap::default(),
            aliases: OnceCell::new(),
            weeks: OnceCell::new(),
            reader,
        }
    }

    /// The canonical form of a structurally valid language tag, `""` where V8 throws
    /// (`ValidateAndCanonicalizeUnicodeLocaleId` past its structural check and its fast path).
    #[inline(never)]
    pub fn canonical(&self, tag: &str) -> Result<Bytes, Error> {
        let canonical = self.reader.with(|| self.tagged(tag).ok())?;
        let mut answer = Bytes::default();
        answer
            .writer()
            .text(canonical.as_ref().map_or(&[][..], Chars::bytes));
        Ok(answer)
    }

    fn tagged(&self, tag: &str) -> Result<Chars, Error> {
        let locale = Id::read(&Chars::lowered(tag))?;
        Fields::of(locale.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        let built = built(|builder| {
            // SAFETY: the builder is live and the id NUL-terminated.
            unsafe { ulocbld_setLocale(builder, locale.ptr(), -1) };
        })?;
        language_tag(&self.canonicalize(&built)?)
    }

    /// `Locale::canonicalize` of an id (`Locale::init` with its `canonicalize`): ICU's own
    /// canonicalization, then the alias step.
    fn canonicalize(&self, id: &Chars) -> Result<Chars, Error> {
        let name = Chars::written(&mut |out, capacity, status| {
            // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
            unsafe { uloc_canonicalize(id.ptr(), out, capacity, status) }
        })?;
        let fields = Fields::of(name.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        if KNOWN.binary_search(&name.bytes()).is_ok() {
            return Ok(name);
        }
        let Some(replaced) = Replacer::new(self, name.bytes(), &fields)?.replace()? else {
            return Ok(name);
        };
        let named = Chars::written(&mut |out, capacity, status| {
            // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
            unsafe { uloc_getName(replaced.ptr(), out, capacity, status) }
        })?;
        Fields::of(named.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        Ok(named)
    }

    fn aliases(&self) -> Result<&Aliases, Error> {
        if let Some(aliases) = self.aliases.get() {
            return Ok(aliases);
        }
        let opened = Aliases::open()?;
        Ok(self.aliases.get_or_init(|| opened))
    }

    /// `BestAvailableLocale`: the longest prefix of `tag` (a tag without extensions) in the
    /// available locales of the service the shim names (`intl/icu.ts`), or `""`.
    #[inline(never)]
    pub fn available<'a>(&mut self, service: &str, tag: &'a str) -> Result<&'a str, Error> {
        let mut candidate = tag;
        loop {
            if self.member(service, candidate)? {
                return Ok(candidate);
            }
            let Some(mut at) = candidate.rfind('-') else {
                return Ok("");
            };
            if at >= 2 && candidate.as_bytes().get(at - 2) == Some(&b'-') {
                at -= 2;
            }
            candidate = candidate.get(..at).unwrap_or_default();
        }
    }

    fn member(&mut self, service: &str, candidate: &str) -> Result<bool, Error> {
        let key = (service.to_owned(), candidate.to_owned());
        if let Some(&member) = self.available.get(&key) {
            return Ok(member);
        }
        let member = match Service::decode(service) {
            Some(service) => self
                .reader
                .with(|| self.listed(service, candidate.as_bytes()))?,
            None => false,
        };
        self.available.insert(key, member);
        Ok(member)
    }

    /// Whether `wanted` is in the set of available locales V8 builds for `service`: a locale ICU
    /// lists that is `wanted`, or is it once its script is dropped, and that the service keeps.
    fn listed(&self, service: Service, wanted: &[u8]) -> bool {
        let matches = |name: &[u8]| {
            (name == wanted
                || self
                    .shortened(name)
                    .is_some_and(|short| short.bytes() == wanted))
                && kept(service, name)
        };
        let mut found = false;
        match service {
            Service::Collator => {
                // SAFETY: a count of ICU's own.
                let count = unsafe { ucol_countAvailable() };
                found = (0..count).any(|index| {
                    // SAFETY: the index is below the count; ICU answers a static id or null.
                    let id = unsafe { ucol_getAvailable(index) };
                    if id.is_null() {
                        return false;
                    }
                    // SAFETY: as above, a NUL-terminated id.
                    let id = Chars::of(unsafe { CStr::from_ptr(id) }.to_bytes());
                    matches(language_tag(&id).as_ref().map_or(&[][..], Chars::bytes))
                });
            }
            Service::Plural => plurals(|name| {
                found = if name.len() > 3 {
                    matches(dashed(name).bytes())
                } else {
                    matches(name)
                };
                found
            }),
            _ => {
                let mut status = 0;
                // SAFETY: ICU answers a new enumeration or a failed status.
                let locales = unsafe {
                    uloc_openAvailableByType(AVAILABLE_WITH_LEGACY_ALIASES, &raw mut status)
                };
                if let Ok(locales) = Owned::new(locales, status, uenum_close) {
                    // An enumeration's failure ends its list, as V8's loop over it does.
                    enumerate(&locales, &mut |name| {
                        if found {
                            return;
                        }
                        let name = dashed(name);
                        found = if name.bytes() == b"en-US-POSIX" {
                            matches(b"en-US-u-va-posix")
                        } else {
                            matches(name.bytes())
                        };
                    })
                    .unwrap_or_default();
                }
            }
        }
        found
    }

    /// `RemoveLocaleScriptTag`: `xx-Yyyy-ZZ` as `xx-ZZ`, or none for a locale without a script.
    fn shortened(&self, name: &[u8]) -> Option<Chars> {
        let canonical = self.canonicalize(&Chars::of(name)).ok()?;
        let id = canonical.bytes();
        let fields = Fields::of(id)?;
        if fields.script.is_empty() {
            return None;
        }
        Some(Chars::joined(
            &[fields.language.of(id), fields.country.of(id)],
            b'-',
        ))
    }

    /// Whether ICU accepts `value` for the Unicode extension `key` (`nu`, `ca` or `co`) of the
    /// locale `base` (`IsValidNumberingSystem`, `IsValidCalendar`, `IsValidCollation`).
    #[inline(never)]
    pub fn valid(&self, key: &str, value: &str, base: &str) -> Result<bool, Error> {
        self.reader.with(|| {
            let wanted = value.as_bytes();
            let mut status = 0;
            let values = match key {
                "nu" => {
                    if matches!(value, "native" | "traditio" | "finance") {
                        return false;
                    }
                    let name = Chars::of(value);
                    // SAFETY: the name is NUL-terminated.
                    let system = unsafe { unumsys_openByName(name.ptr(), &raw mut status) };
                    return Owned::new(system, status, unumsys_close).is_ok_and(|system| {
                        // SAFETY: the system is live.
                        unsafe { unumsys_isAlgorithmic(system.ptr()) == 0 }
                    });
                }
                "ca" => {
                    // SAFETY: the key and the root's empty id are NUL-terminated.
                    unsafe {
                        ucal_getKeywordValuesForLocale(
                            c"ca".as_ptr(),
                            c"".as_ptr(),
                            0,
                            &raw mut status,
                        )
                    }
                }
                "co" => {
                    if matches!(value, "standard" | "search") {
                        return false;
                    }
                    let Ok(locale) = Id::tag(base) else {
                        return false;
                    };
                    // SAFETY: the key and the id are NUL-terminated.
                    unsafe {
                        ucol_getKeywordValuesForLocale(
                            c"co".as_ptr(),
                            locale.ptr(),
                            0,
                            &raw mut status,
                        )
                    }
                }
                _ => return false,
            };
            let legacy = if key == "ca" {
                c"calendar"
            } else {
                c"collation"
            };
            let Ok(values) = Owned::new(values, status, uenum_close) else {
                return false;
            };
            let mut found = false;
            enumerate(&values, &mut |value| {
                found = found || typed(legacy, value).bytes() == wanted;
            })
            .unwrap_or_default();
            found
        })
    }

    /// `Intl.Locale.prototype.maximize` (or `minimize`) of a tag: the likely subtags added to it
    /// or removed from it.
    #[inline(never)]
    pub fn likely(&self, tag: &str, minimize: bool) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let likely = Chars::written(&mut |out, capacity, status| {
                // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
                unsafe {
                    if minimize {
                        uloc_minimizeSubtags(locale.ptr(), out, capacity, status)
                    } else {
                        uloc_addLikelySubtags(locale.ptr(), out, capacity, status)
                    }
                }
            })?;
            Fields::of(likely.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
            let mut answer = Bytes::default();
            let tag = language_tag(&likely).ok();
            answer
                .writer()
                .text(tag.as_ref().map_or(&[][..], Chars::bytes));
            Ok(answer)
        })?
    }

    /// The calendars or collations in common use where a locale is.
    #[inline(never)]
    pub fn keywords(&self, kind: Keywords, tag: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let mut status = 0;
            let (key, legacy) = match kind {
                Keywords::Calendars => (c"ca", c"calendar"),
                Keywords::Collations => (c"co", c"collation"),
            };
            let values = if kind == Keywords::Calendars {
                // SAFETY: the key and the id are NUL-terminated.
                unsafe {
                    ucal_getKeywordValuesForLocale(key.as_ptr(), locale.ptr(), 1, &raw mut status)
                }
            } else {
                // SAFETY: as above.
                unsafe {
                    ucol_getKeywordValuesForLocale(key.as_ptr(), locale.ptr(), 1, &raw mut status)
                }
            };
            let values = Owned::new(values, status, uenum_close)?;
            let mut answer = Bytes::default();
            let mut out = answer.writer();
            enumerate(&values, &mut |value| {
                let typed = typed(legacy, value);
                if kind == Keywords::Collations && matches!(typed.bytes(), b"standard" | b"search")
                {
                    return;
                }
                out.text(typed.bytes());
            })
            .unwrap_or_default();
            Ok(answer)
        })?
    }

    /// The numbering system a locale writes numbers in.
    #[inline(never)]
    pub fn numbering(&self, tag: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let mut status = 0;
            // SAFETY: the id is NUL-terminated.
            let system = unsafe { unumsys_open(locale.ptr(), &raw mut status) };
            let system = Owned::new(system, status, unumsys_close)?;
            let mut answer = Bytes::default();
            // SAFETY: the system is live; its name is a NUL-terminated string it owns.
            answer
                .writer()
                .text(unsafe { CStr::from_ptr(unumsys_getName(system.ptr())) }.to_bytes());
            Ok(answer)
        })?
    }

    /// The canonical time zones of a region, sorted.
    #[inline(never)]
    pub fn zones(&self, region: &str) -> Result<Bytes, Error> {
        let region = Chars::of(region);
        self.reader.with(|| zones(region.ptr()))?
    }

    /// Whether a locale is written right to left.
    #[inline(never)]
    pub fn right_to_left(&self, tag: &str) -> Result<bool, Error> {
        self.reader.with(|| {
            // SAFETY: the id is NUL-terminated.
            Id::tag(tag).is_ok_and(|locale| unsafe { uloc_isRightToLeft(locale.ptr()) } != 0)
        })
    }

    /// A locale's first day of the week, then its weekend days, `1` Monday to `7` Sunday.
    #[inline(never)]
    pub fn week(&self, tag: &str) -> Result<Vec<i32>, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let weeks = crate::lazily(&self.weeks, || {
                Table::open(c"supplementalData", c"weekData")
            })?;
            let [first, _, onset, _, cease, _] = weeks.week(&week_region(&locale))?;
            let first = FIRST_DAYS
                .iter()
                .position(|&day| keyword(&locale, c"fw").bytes() == day)
                .and_then(|at| i32::try_from(at).ok())
                .map_or(first, |at| at + SUNDAY);
            // `getDayOfWeekType`: a day from the onset to the cease is no weekday, whenever in it
            // the weekend starts or ends.
            let weekend = |day: i32| match onset.cmp(&cease) {
                std::cmp::Ordering::Equal => day == onset,
                std::cmp::Ordering::Less => (onset..=cease).contains(&day),
                std::cmp::Ordering::Greater => day <= cease || day >= onset,
            };
            let weekday = |day: i32| if day == SUNDAY { 7 } else { day - 1 };
            let mut days = Vec::with_capacity(DAYS.len() + 1);
            days.push(weekday(first));
            days.extend(DAYS.into_iter().filter(|&day| weekend(day)).map(weekday));
            Ok(days)
        })?
    }

    /// `Intl.supportedValuesOf`, sorted.
    #[inline(never)]
    pub fn values(&self, kind: Values) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let mut status = 0;
            let mut sorted = Sorted::default();
            match kind {
                Values::Calendar | Values::Collation => {
                    let legacy = if kind == Values::Calendar {
                        c"calendar"
                    } else {
                        c"collation"
                    };
                    let values = if kind == Values::Calendar {
                        // SAFETY: the key and the root's empty id are NUL-terminated.
                        unsafe {
                            ucal_getKeywordValuesForLocale(
                                c"ca".as_ptr(),
                                c"".as_ptr(),
                                0,
                                &raw mut status,
                            )
                        }
                    } else {
                        // SAFETY: the keyword is NUL-terminated.
                        unsafe { ucol_getKeywordValues(legacy.as_ptr(), &raw mut status) }
                    };
                    enumerate(&Owned::new(values, status, uenum_close)?, &mut |value| {
                        let typed = typed(legacy, value);
                        if kind == Values::Collation
                            && matches!(typed.bytes(), b"standard" | b"search")
                        {
                            return;
                        }
                        sorted.push(typed.bytes());
                    })
                    .unwrap_or_default();
                }
                Values::Currency => {
                    // SAFETY: ICU answers a new enumeration or a failed status.
                    let codes = unsafe {
                        ucurr_openISOCurrencies(
                            CURRENCY_COMMON | CURRENCY_NON_DEPRECATED,
                            &raw mut status,
                        )
                    };
                    enumerate(&Owned::new(codes, status, uenum_close)?, &mut |code| {
                        if code != b"VEF" && titled(code) {
                            sorted.push(code);
                        }
                    })
                    .unwrap_or_default();
                    for code in [b"SVC", b"XDR", b"XSU", b"ZWL"] {
                        if titled(code) {
                            sorted.push(code);
                        }
                    }
                }
                Values::NumberingSystem => {
                    // SAFETY: ICU answers a new enumeration or a failed status.
                    let names = unsafe { unumsys_openAvailableNames(&raw mut status) };
                    enumerate(&Owned::new(names, status, uenum_close)?, &mut |name| {
                        let mut status = 0;
                        let text = Chars::of(name);
                        // SAFETY: the name is NUL-terminated.
                        let system = unsafe { unumsys_openByName(text.ptr(), &raw mut status) };
                        let decimal =
                            Owned::new(system, status, unumsys_close).is_ok_and(|system| {
                                // SAFETY: the system is live.
                                unsafe { unumsys_isAlgorithmic(system.ptr()) == 0 }
                            });
                        if decimal {
                            sorted.push(name);
                        }
                    })
                    .unwrap_or_default();
                }
                Values::TimeZone => return zones(std::ptr::null()),
                Values::Unit => UNITS.iter().for_each(|unit| sorted.push(unit)),
            }
            Ok(sorted.answer())
        })?
    }
}

/// The canonical time zones of `region` (null for every region), sorted.
fn zones(region: *const c_char) -> Result<Bytes, Error> {
    let mut status = 0;
    // SAFETY: the region is NUL-terminated or null.
    let ids = unsafe {
        ucal_openTimeZoneIDEnumeration(
            ZONE_CANONICAL_LOCATION,
            region,
            std::ptr::null(),
            &raw mut status,
        )
    };
    let mut sorted = Sorted::default();
    enumerate(&Owned::new(ids, status, uenum_close)?, &mut |id| {
        sorted.push(id);
    })?;
    Ok(sorted.answer())
}

/// Strings gathered back to back, answered in byte order.
#[derive(Default)]
struct Sorted {
    text: Vec<u8>,
    spans: Vec<Span>,
}

impl Sorted {
    fn push(&mut self, text: &[u8]) {
        let start = self.text.len();
        self.text.extend_from_slice(text);
        self.spans.push(Span(start, self.text.len()));
    }

    fn answer(mut self) -> Bytes {
        let text = &self.text;
        Span::order(&mut self.spans, text);
        let mut answer = Bytes::default();
        let mut out = answer.writer();
        out.0.reserve(self.text.len() + 4 * self.spans.len());
        for span in &self.spans {
            out.text(span.of(text));
        }
        answer
    }
}

/// The keys of the `plurals` bundle's `locales` table (`PluralRules::getAvailableLocales`), each
/// handed to `each` until it answers true.
fn plurals(mut each: impl FnMut(&[u8]) -> bool) {
    let mut status = 0;
    // SAFETY: the name is NUL-terminated; ICU answers a new bundle or a failed status.
    let Ok(rules) = Owned::new(
        unsafe { ures_openDirect(std::ptr::null(), c"plurals".as_ptr(), &raw mut status) },
        status,
        ures_close,
    ) else {
        return;
    };
    // SAFETY: the bundle is live and the key NUL-terminated.
    let locales = unsafe {
        ures_getByKey(
            rules.ptr(),
            c"locales".as_ptr(),
            std::ptr::null_mut(),
            &raw mut status,
        )
    };
    let Ok(locales) = Owned::new(locales, status, ures_close) else {
        return;
    };
    let mut fill: Option<Owned<UResourceBundle>> = None;
    loop {
        let mut status = 0;
        let held = fill.as_ref().map_or(std::ptr::null_mut(), Owned::ptr);
        // SAFETY: the table is live; `held` is null or the bundle the last call answered.
        let next = unsafe { ures_getNextResource(locales.ptr(), held, &raw mut status) };
        if fill.is_none() && !next.is_null() {
            fill = Owned::new(next, 0, ures_close).ok();
        }
        if next.is_null() || status == INDEX_OUTOFBOUNDS || status > 0 {
            return;
        }
        // SAFETY: the resource is live; its key is a NUL-terminated string of ICU's data.
        let key = unsafe { ures_getKey(next) };
        if key.is_null() {
            return;
        }
        // SAFETY: as above.
        if each(unsafe { CStr::from_ptr(key) }.to_bytes()) {
            return;
        }
    }
}

/// `name` with each `_` as `-`.
fn dashed(name: &[u8]) -> Chars {
    let mut out = Chars::of(name);
    out.map(|byte| if byte == b'_' { b'-' } else { byte });
    out
}

/// Whether `BuildLocaleSet` keeps a listed locale for a service.
fn kept(service: Service, name: &[u8]) -> bool {
    let (path, key) = match service {
        Service::Collator => (COLLATION.as_ptr(), None),
        Service::Number => (std::ptr::null(), Some(c"NumberElements")),
        Service::Date => (std::ptr::null(), Some(c"calendar")),
        Service::List => (std::ptr::null(), Some(c"listPattern")),
        Service::Plural | Service::Segmenter => return true,
    };
    validates(&id(name), path, key) || (name == b"nb" && validates(&id(b"no"), path, key))
}

/// `Locale(name).getName()`, the empty id of a bogus locale where ICU makes it one.
fn id(name: &[u8]) -> Chars {
    let name = Chars::of(name);
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: the name is NUL-terminated and `out` holds `capacity` bytes and one more.
        unsafe { uloc_getName(name.ptr(), out, capacity, status) }
    })
    .ok()
    .filter(|id| Fields::of(id.bytes()).is_some())
    .unwrap_or_else(|| Chars::of(""))
}

/// `ValidateResource`: the locale's own bundle (or its parent's, without country, then without
/// script) holds `key`.
fn validates(locale: &Chars, path: *const c_char, key: Option<&CStr>) -> bool {
    let mut status = 0;
    // SAFETY: the path is NUL-terminated or null and the id NUL-terminated.
    let bundle = unsafe { ures_open(path, locale.ptr(), &raw mut status) };
    let opened = status == 0;
    let found = Owned::new(bundle, status, ures_close).is_ok_and(|bundle| {
        opened
            && key.is_none_or(|key| {
                let mut status = 0;
                // SAFETY: the bundle is live and the key NUL-terminated.
                let found = unsafe {
                    ures_getByKey(
                        bundle.ptr(),
                        key.as_ptr(),
                        std::ptr::null_mut(),
                        &raw mut status,
                    )
                };
                Owned::new(found, status, ures_close).is_ok() && status == 0
            })
    });
    if found {
        return true;
    }
    let name = locale.bytes();
    let Some(fields) = Fields::of(name) else {
        return false;
    };
    let (language, script) = (fields.language.of(name), fields.script.of(name));
    match (fields.country.is_empty(), script.is_empty()) {
        (false, false) => validates(
            &id(Chars::joined(&[language, script], b'-').bytes()),
            path,
            key,
        ),
        (true, true) => false,
        _ => validates(&id(language), path, key),
    }
}

/// The Unicode extension type of a keyword value ICU lists, or the value itself.
fn typed(legacy: &CStr, value: &[u8]) -> Chars {
    let text = Chars::of(value);
    // SAFETY: both are NUL-terminated; ICU answers a static string, the value itself, or null.
    let converted = unsafe { uloc_toUnicodeLocaleType(legacy.as_ptr(), text.ptr()) };
    if converted.is_null() {
        return text;
    }
    // SAFETY: as above, a NUL-terminated string live for this call.
    Chars::of(unsafe { CStr::from_ptr(converted) }.to_bytes())
}

/// `AddIfAvailable`: whether the English name of a currency differs from its code.
fn titled(code: &[u8]) -> bool {
    let mut units: [UChar; 4] = [0; 4];
    for (unit, &byte) in units.iter_mut().zip(code) {
        *unit = UChar::from(byte);
    }
    let length = code.len().min(3);
    let mut status = 0;
    let mut written = 0;
    // SAFETY: the code is NUL-terminated in `units` and the locale is; ICU answers a name of its
    // data (or the code itself) `written` units long.
    let name = unsafe {
        ucurr_getName(
            units.as_ptr(),
            c"en".as_ptr(),
            LONG_NAME,
            std::ptr::null_mut(),
            &raw mut written,
            &raw mut status,
        )
    };
    if status > 0 || name.is_null() {
        return false;
    }
    // SAFETY: as above.
    let name = unsafe { std::slice::from_raw_parts(name, usize::try_from(written).unwrap_or(0)) };
    name != units.get(..length).unwrap_or_default()
}

/// The id a `LocaleBuilder` that `set` filled builds.
fn built(set: impl FnOnce(*mut ULocaleBuilder)) -> Result<Chars, Error> {
    // SAFETY: ICU answers a new builder.
    let builder = Owned::new(unsafe { ulocbld_open() }, 0, ulocbld_close)?;
    set(builder.ptr());
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: the builder is live and `out` holds `capacity` bytes and one more.
        unsafe { ulocbld_buildLocaleID(builder.ptr(), out, capacity, status) }
    })
}

/// `Locale::toLanguageTag`: the BCP 47 tag of an id, written leniently.
fn language_tag(id: &Chars) -> Result<Chars, Error> {
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
        unsafe { uloc_toLanguageTag(id.ptr(), out, capacity, 0, status) }
    })
}

/// `ulocimp_getRegionForSupplementalData(id, true)`: the region of `rg`, of the id, of `sd`, or of
/// the id's likely subtags, upper-case; empty where none is.
fn week_region(locale: &Id) -> Chars {
    let keyed = |key: &CStr| {
        let value = keyword(locale, key);
        let value = value.bytes();
        match value {
            [first, second, ..]
                if (3..=6).contains(&value.len())
                    && first.is_ascii_alphabetic()
                    && second.is_ascii_alphabetic() =>
            {
                let index = usize::from(first.to_ascii_uppercase() - b'A') * 26
                    + usize::from(second.to_ascii_uppercase() - b'A');
                VALID_REGIONS
                    .get(index / 32)
                    .is_some_and(|word| word & (1 << (index % 32)) != 0)
                    .then(|| Chars::of([first.to_ascii_uppercase(), second.to_ascii_uppercase()]))
            }
            _ => None,
        }
    };
    let country = |id: &[u8]| {
        Fields::of(id)
            .map(|fields| Chars::of(fields.country.of(id)))
            .filter(|country| !country.bytes().is_empty())
    };
    keyed(c"rg")
        .or_else(|| country(locale.bytes()))
        .or_else(|| keyed(c"sd"))
        .or_else(|| {
            let likely = Chars::written(&mut |out, capacity, status| {
                // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
                unsafe { uloc_addLikelySubtags(locale.ptr(), out, capacity, status) }
            })
            .ok()?;
            country(likely.bytes())
        })
        .unwrap_or_else(|| Chars::of(""))
}

/// The value of the keyword `key` of `locale`, empty where it has none.
fn keyword(locale: &Id, key: &CStr) -> Chars {
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: the id and key are NUL-terminated and `out` holds `capacity` bytes and one more.
        unsafe { uloc_getKeywordValue(locale.ptr(), key.as_ptr(), out, capacity, status) }
    })
    .unwrap_or_else(|_| Chars::of(""))
}

/// One table of a bundle of ICU's data, and the one bundle each lookup in it fills.
struct Table {
    table: Owned<UResourceBundle>,
    fill: RefCell<Option<Owned<UResourceBundle>>>,
}

impl Table {
    fn open(bundle: &CStr, table: &CStr) -> Result<Self, Error> {
        let mut status = 0;
        // SAFETY: the name is NUL-terminated; ICU answers a new bundle or a failed status.
        let opened = Owned::new(
            unsafe { ures_openDirect(std::ptr::null(), bundle.as_ptr(), &raw mut status) },
            status,
            ures_close,
        )?;
        let mut status = 0;
        // SAFETY: the bundle is live and the key NUL-terminated.
        let found = unsafe {
            ures_getByKey(
                opened.ptr(),
                table.as_ptr(),
                std::ptr::null_mut(),
                &raw mut status,
            )
        };
        Ok(Self {
            table: Owned::new(found, status, ures_close)?,
            fill: RefCell::new(None),
        })
    }

    /// `Calendar::setWeekData`'s six values for `region`, else for the world (`001`).
    fn week(&self, region: &Chars) -> Result<[i32; 6], Error> {
        let mut fill = self.fill.try_borrow_mut().map_err(|_| failed(-1))?;
        let mut found = std::ptr::null_mut();
        for key in [region.ptr(), c"001".as_ptr()] {
            let mut status = 0;
            let held = fill.as_ref().map_or(std::ptr::null_mut(), Owned::ptr);
            // SAFETY: the table is live, the key NUL-terminated, and `held` null or the bundle
            // the last lookup answered, which this one fills again.
            found = unsafe { ures_getByKey(self.table.ptr(), key, held, &raw mut status) };
            if fill.is_none() && !found.is_null() {
                *fill = Some(Owned::new(found, 0, ures_close)?);
            }
            if status == MISSING_RESOURCE {
                found = std::ptr::null_mut();
                continue;
            }
            if status > 0 {
                found = std::ptr::null_mut();
            }
            break;
        }
        if found.is_null() {
            return Ok(WEEK);
        }
        let (mut length, mut status) = (0, 0);
        // SAFETY: the resource is live; ICU answers its vector of `length` integers.
        let vector = unsafe { ures_getIntVector(found, &raw mut length, &raw mut status) };
        crate::check(status)?;
        if vector.is_null() || length != 6 {
            return Err(failed(INVALID_FORMAT));
        }
        // SAFETY: as above, six integers.
        let values = unsafe { std::slice::from_raw_parts(vector, 6) };
        let mut week = WEEK;
        week.copy_from_slice(values);
        let day = |at: usize| {
            week.get(at)
                .is_some_and(|day| (SUNDAY..=SATURDAY).contains(day))
        };
        if ![0, 1, 2, 4].into_iter().all(day) {
            return Err(failed(INVALID_FORMAT));
        }
        Ok(week)
    }
}

/// Bytes `start..end` of some text.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Span(usize, usize);

impl Span {
    fn of(self, text: &[u8]) -> &[u8] {
        text.get(self.0..self.1).unwrap_or_default()
    }

    const fn is_empty(self) -> bool {
        self.1 <= self.0
    }

    const fn len(self) -> usize {
        self.1.saturating_sub(self.0)
    }

    /// Orders `spans` by the bytes of `text` they hold; spans holding the same bytes are
    /// interchangeable, so the order of ties is free.
    #[inline(never)]
    fn order(spans: &mut [Self], text: &[u8]) {
        spans.sort_unstable_by(|a, b| a.of(text).cmp(b.of(text)));
    }
}

/// What `Locale::init` reads of a locale id: its language, script, country and variant, and
/// where its keywords start.
struct Fields {
    language: Span,
    script: Span,
    country: Span,
    variant: Span,
    keywords: Option<usize>,
}

impl Fields {
    /// The fields of `id`, or none where ICU makes its locale bogus.
    fn of(id: &[u8]) -> Option<Self> {
        let at = id.iter().position(|&byte| byte == b'@');
        // At most four fields, split at `_` before the keywords; the last runs to `@` or `.`.
        let mut fields = [Span::default(); 4];
        let mut count = 1;
        while count < fields.len() {
            let start = fields.get(count - 1)?.0;
            let Some(separator) = id
                .get(start..)?
                .iter()
                .position(|&byte| byte == b'_')
                .map(|found| found + start)
            else {
                break;
            };
            if at.is_some_and(|at| separator >= at) {
                break;
            }
            *fields.get_mut(count - 1)? = Span(start, separator);
            *fields.get_mut(count)? = Span(separator + 1, separator + 1);
            count += 1;
        }
        let last = fields.get_mut(count - 1)?;
        let rest = id.get(last.0..)?;
        last.1 = last.0
            + rest
                .iter()
                .position(|&byte| byte == b'@' || byte == b'.')
                .unwrap_or(rest.len());
        let field = |index: usize| fields.get(index).copied().unwrap_or_default();
        let language = field(0);
        if language.len() >= LANGUAGE_CAPACITY {
            return None;
        }
        let mut next = 1;
        let mut script = Span::default();
        if field(1).len() == 4 && field(1).of(id).iter().all(u8::is_ascii_alphabetic) {
            script = field(1);
            next = 2;
        }
        let mut country = Span::default();
        match field(next).len() {
            2 | 3 => {
                country = field(next);
                next += 1;
            }
            0 => next += 1,
            _ => {}
        }
        let base = match (at, id.iter().position(|&byte| byte == b'=')) {
            (Some(at), Some(equals)) if at < equals => at,
            _ => id.len(),
        };
        let variant = if field(next).is_empty() {
            Span(base, base)
        } else {
            Span(field(next).0.min(base), base)
        };
        Some(Self {
            language,
            script,
            country,
            variant,
            keywords: at,
        })
    }
}

/// The `metadata` bundle's alias tables (`AliasDataBuilder::build`), and the one bundle each
/// lookup fills.
struct Aliases {
    language: Owned<UResourceBundle>,
    script: Owned<UResourceBundle>,
    territory: Owned<UResourceBundle>,
    variant: Owned<UResourceBundle>,
    subdivision: Owned<UResourceBundle>,
    fill: RefCell<Option<Owned<UResourceBundle>>>,
}

impl Aliases {
    fn open() -> Result<Self, Error> {
        let mut status = 0;
        // SAFETY: the name is NUL-terminated; ICU answers a new bundle or a failed status.
        let metadata = Owned::new(
            unsafe { ures_openDirect(std::ptr::null(), c"metadata".as_ptr(), &raw mut status) },
            status,
            ures_close,
        )?;
        let table = |bundle: &Owned<UResourceBundle>, key: &CStr| {
            let mut status = 0;
            // SAFETY: the bundle is live and the key NUL-terminated.
            let found = unsafe {
                ures_getByKey(
                    bundle.ptr(),
                    key.as_ptr(),
                    std::ptr::null_mut(),
                    &raw mut status,
                )
            };
            Owned::new(found, status, ures_close)
        };
        let alias = table(&metadata, c"alias")?;
        Ok(Self {
            language: table(&alias, c"language")?,
            script: table(&alias, c"script")?,
            territory: table(&alias, c"territory")?,
            variant: table(&alias, c"variant")?,
            subdivision: table(&alias, c"subdivision")?,
            fill: RefCell::new(None),
        })
    }

    /// The replacement `table` holds for `key`, appended to `text`.
    fn find(
        &self,
        table: &Owned<UResourceBundle>,
        key: &Chars,
        text: &mut Vec<u8>,
    ) -> Result<Option<Span>, Error> {
        let mut fill = self.fill.try_borrow_mut().map_err(|_| failed(-1))?;
        let mut status = 0;
        let held = fill.as_ref().map_or(std::ptr::null_mut(), Owned::ptr);
        // SAFETY: the table is live, the key NUL-terminated, and `held` null or the bundle the
        // last lookup answered, which this one fills again.
        let found = unsafe { ures_getByKey(table.ptr(), key.ptr(), held, &raw mut status) };
        if fill.is_none() && !found.is_null() {
            *fill = Some(Owned::new(found, 0, ures_close)?);
        }
        if status == MISSING_RESOURCE || found.is_null() {
            return Ok(None);
        }
        crate::check(status)?;
        let mut length = 0;
        // SAFETY: the resource is live and the key NUL-terminated; ICU answers a string of its
        // data `length` units long.
        let replacement = unsafe {
            ures_getStringByKey(
                found,
                c"replacement".as_ptr(),
                &raw mut length,
                &raw mut status,
            )
        };
        crate::check(status)?;
        if replacement.is_null() {
            return Err(failed(-1));
        }
        // SAFETY: as above.
        let units = unsafe {
            std::slice::from_raw_parts(replacement, usize::try_from(length).unwrap_or(0))
        };
        let start = text.len();
        // ICU's alias data is invariant ASCII, which `u_UCharsToChars` narrows unit by unit.
        text.extend(units.iter().map(|&unit| u8::try_from(unit).unwrap_or(0)));
        Ok(Some(Span(start, text.len())))
    }
}

/// A language replacement split as `parseLanguageReplacement` splits it. A field after a script,
/// region or variant that more fields follow is read as empty, as ICU reads it, so such a
/// replacement only ever counts as one with extensions.
struct Parsed {
    language: Span,
    script: Option<Span>,
    region: Option<Span>,
    variant: Option<Span>,
    extended: bool,
}

impl Parsed {
    fn of(text: &[u8], replacement: Span) -> Self {
        let mut out = Self {
            language: replacement,
            script: None,
            region: None,
            variant: None,
            extended: false,
        };
        let field = replacement.of(text);
        let next = |from: usize| {
            field
                .get(from..)
                .and_then(|rest| rest.iter().position(|&byte| byte == b'_'))
                .map(|at| at + from)
        };
        let Some(first) = next(0) else {
            return out;
        };
        let at = |start: usize, length: usize| {
            Span(replacement.0 + start, replacement.0 + start + length)
        };
        out.language = at(0, first);
        let mut start = first + 1;
        let mut end = next(start);
        let mut length = end.unwrap_or(field.len()) - start;
        if length == 4 && field.get(start).is_some_and(u8::is_ascii_alphabetic) {
            out.script = Some(at(start, 4));
            let Some(after) = end else {
                return out;
            };
            (start, end, length) = (after, None, 0);
        }
        if (2..=3).contains(&length) {
            out.region = Some(at(start, length));
            let Some(after) = end else {
                return out;
            };
            (start, end, length) = (after, None, 0);
        }
        if length >= 4 {
            out.variant = Some(at(start, length));
            if end.is_none() {
                return out;
            }
        }
        out.extended = true;
        out
    }
}

/// `replaceLanguage`'s passes in ICU's order: whether each matches the language (else `und`),
/// the region and a variant.
const LANGUAGE_PASSES: &[(bool, bool, bool)] = &[
    (true, true, true),
    (true, true, false),
    (true, false, true),
    (true, false, false),
    (false, false, true),
];

/// `AliasReplacer::replace` over one canonicalized id: its fields as spans of `text`, which
/// starts as the id and gathers every replacement the tables answer.
struct Replacer<'a> {
    locales: &'a Locales,
    aliases: &'a Aliases,
    id: &'a [u8],
    keywords: Option<usize>,
    text: Vec<u8>,
    language: Option<Span>,
    script: Option<Span>,
    region: Option<Span>,
    /// Lower-cased, each once, sorted at the start and again for the output.
    variants: Vec<Span>,
}

impl<'a> Replacer<'a> {
    #[inline(never)]
    fn new(locales: &'a Locales, id: &'a [u8], fields: &Fields) -> Result<Self, Error> {
        let filled = |span: Span| (!span.is_empty()).then_some(span);
        let mut text = Vec::with_capacity(2 * id.len());
        text.extend_from_slice(id);
        let mut out = Self {
            locales,
            aliases: locales.aliases()?,
            id,
            keywords: fields.keywords,
            text,
            language: filled(fields.language),
            script: filled(fields.script),
            region: filled(fields.country),
            variants: Vec::new(),
        };
        let start = out.text.len();
        out.text
            .extend(fields.variant.of(id).iter().map(u8::to_ascii_lowercase));
        let end = out.text.len();
        let mut from = start;
        while from < end {
            let stop = out
                .text
                .get(from..end)
                .and_then(|rest| rest.iter().position(|&byte| byte == b'_'))
                .map_or(end, |at| at + from);
            let piece = Span(from, stop);
            let text = &out.text;
            if !piece.is_empty()
                && !out
                    .variants
                    .iter()
                    .any(|held| held.of(text) == piece.of(text))
            {
                out.variants.push(piece);
            }
            from = stop + 1;
        }
        out.sort();
        Ok(out)
    }

    fn sort(&mut self) {
        Span::order(&mut self.variants, &self.text);
    }

    fn field(&self, span: Option<Span>) -> &[u8] {
        span.map_or(&[][..], |span| span.of(&self.text))
    }

    /// `notEmpty`.
    fn filled(span: Option<Span>) -> bool {
        span.is_some_and(|span| !span.is_empty())
    }

    /// `same`: both null, or both the same string.
    fn same(&self, a: Option<Span>, b: Option<Span>) -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => a.of(&self.text) == b.of(&self.text),
            _ => false,
        }
    }

    /// The id the alias tables make of this one, or none where they change nothing.
    fn replace(mut self) -> Result<Option<Chars>, Error> {
        let mut changed = false;
        while self.step()? {
            changed = true;
        }
        if !changed && self.variants.len() <= 1 && self.keywords.is_none() {
            return Ok(None);
        }
        let edited = if self.keywords.is_some() {
            self.keyworded()?
        } else {
            None
        };
        let start = self.text.len();
        self.output();
        let id = self.id;
        let source = edited.as_ref().map_or(id, Chars::bytes);
        if let Some(at) = source.iter().position(|&byte| byte == b'@') {
            self.text
                .extend_from_slice(source.get(at..).unwrap_or_default());
        }
        let out = self.text.get(start..).unwrap_or_default();
        Ok((out != id).then(|| Chars::of(out)))
    }

    /// One replacement in `AliasReplacer::replace`'s order: whether one applied.
    #[inline(never)]
    fn step(&mut self) -> Result<bool, Error> {
        for &(language, region, variants) in LANGUAGE_PASSES {
            if self.language(language, region, variants)? {
                return Ok(true);
            }
        }
        Ok(self.territory()? || self.script()? || self.variant()?)
    }

    /// `outputToString`, appended to the text.
    #[inline(never)]
    fn output(&mut self) {
        if let Some(Span(start, end)) = self.language {
            self.text.extend_from_within(start..end);
        }
        for span in [self.script, self.region] {
            if let Some(Span(start, end)) = span.filter(|span| !span.is_empty()) {
                self.text.push(b'_');
                self.text.extend_from_within(start..end);
            }
        }
        if self.variants.is_empty() {
            return;
        }
        if !Self::filled(self.script) && !Self::filled(self.region) {
            self.text.push(b'_');
        }
        self.sort();
        let start = self.text.len();
        for at in 0..self.variants.len() {
            if let Some(&Span(from, to)) = self.variants.get(at) {
                self.text.push(b'_');
                self.text.extend_from_within(from..to);
            }
        }
        if let Some(variants) = self.text.get_mut(start..) {
            variants.make_ascii_uppercase();
        }
    }

    /// `replaceLanguage`: the language alias of the language (or `und`), the region and a
    /// variant, each as asked.
    #[inline(never)]
    fn language(&mut self, language: bool, region: bool, variants: bool) -> Result<bool, Error> {
        if (region && self.region.is_none()) || (variants && self.variants.is_empty()) {
            return Ok(false);
        }
        let searched = if region { self.region } else { None };
        let count = if variants { self.variants.len() } else { 1 };
        for index in 0..count {
            let variant = if variants {
                self.variants.get(index).copied()
            } else {
                None
            }
            .filter(|variant| variant.len() >= 4);
            let key = Chars::joined(
                &[
                    if language {
                        self.field(self.language)
                    } else {
                        b"und"
                    },
                    self.field(searched),
                    self.field(variant),
                ],
                b'_',
            );
            let aliases = self.aliases;
            let Some(found) = aliases.find(&aliases.language, &key, &mut self.text)? else {
                continue;
            };
            let parsed = Parsed::of(&self.text, found);
            let replaced_language = if parsed.language.of(&self.text) == b"und" {
                self.language
            } else {
                Some(parsed.language)
            };
            let replaced_script = if Self::filled(parsed.script) {
                self.script.or(parsed.script)
            } else {
                self.script
            };
            let replaced_region = if Self::filled(parsed.region) {
                self.region.or(parsed.region)
            } else if searched.is_none() {
                self.region
            } else {
                None
            };
            let replaced_variant = if Self::filled(parsed.variant) {
                variant.or(parsed.variant)
            } else {
                None
            };
            if self.same(self.language, replaced_language)
                && self.same(self.script, replaced_script)
                && self.same(self.region, replaced_region)
                && self.same(variant, replaced_variant)
                && !parsed.extended
            {
                continue;
            }
            self.language = replaced_language;
            self.region = replaced_region;
            self.script = replaced_script;
            if variant.is_some() {
                match replaced_variant.filter(|variant| !variant.is_empty()) {
                    Some(replaced) => {
                        if let Some(slot) = self.variants.get_mut(index) {
                            *slot = replaced;
                        }
                    }
                    None => {
                        self.variants.remove(index);
                    }
                }
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// `replaceTerritory`: a region's alias, the one of several the likely region of the language
    /// and script names, or else the first.
    #[inline(never)]
    fn territory(&mut self) -> Result<bool, Error> {
        let Some(region) = self.region else {
            return Ok(false);
        };
        let key = Chars::of(region.of(&self.text));
        let aliases = self.aliases;
        let Some(found) = aliases.find(&aliases.territory, &key, &mut self.text)? else {
            return Ok(false);
        };
        let replacement = found.of(&self.text);
        let chosen = match replacement.iter().position(|&byte| byte == b' ') {
            None => found,
            Some(space) => {
                let language = self
                    .language
                    .map_or(&b"und"[..], |language| language.of(&self.text));
                let script = self.field(self.script);
                let built = built(|builder| {
                    // SAFETY: the builder is live and each field is the length given.
                    unsafe {
                        ulocbld_setLanguage(builder, language.as_ptr().cast(), length(language));
                        ulocbld_setScript(builder, script.as_ptr().cast(), length(script));
                    }
                })?;
                let likely = Chars::written(&mut |out, capacity, status| {
                    // SAFETY: the id is NUL-terminated and `out` holds `capacity` bytes and one more.
                    unsafe { uloc_addLikelySubtags(built.ptr(), out, capacity, status) }
                })?;
                let country = Fields::of(likely.bytes())
                    .map_or(&[][..], |fields| fields.country.of(likely.bytes()));
                match replacement
                    .windows(country.len().max(1))
                    .position(|window| window == country)
                {
                    Some(at) if !country.is_empty() => {
                        Span(found.0 + at, found.0 + at + country.len())
                    }
                    _ => Span(found.0, found.0 + space),
                }
            }
        };
        self.region = Some(chosen);
        Ok(true)
    }

    /// `replaceScript`.
    #[inline(never)]
    fn script(&mut self) -> Result<bool, Error> {
        let Some(script) = self.script else {
            return Ok(false);
        };
        let key = Chars::of(script.of(&self.text));
        let aliases = self.aliases;
        let Some(found) = aliases.find(&aliases.script, &key, &mut self.text)? else {
            return Ok(false);
        };
        self.script = Some(found);
        Ok(true)
    }

    /// `replaceVariant`, with its removal of `hepburn` where `heploc` is replaced.
    #[inline(never)]
    fn variant(&mut self) -> Result<bool, Error> {
        for index in 0..self.variants.len() {
            let Some(&variant) = self.variants.get(index) else {
                continue;
            };
            let key = Chars::of(variant.of(&self.text));
            let aliases = self.aliases;
            let Some(found) = aliases.find(&aliases.variant, &key, &mut self.text)? else {
                continue;
            };
            if found.of(&self.text) == variant.of(&self.text) {
                continue;
            }
            if let Some(slot) = self.variants.get_mut(index) {
                *slot = found;
            }
            if variant.of(&self.text) == b"heploc" {
                let mut at = 0;
                while at < self.variants.len() {
                    if self
                        .variants
                        .get(at)
                        .is_some_and(|held| held.of(&self.text) == b"hepburn")
                    {
                        self.variants.remove(at);
                    }
                    at += 1;
                }
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// The id with its `rg`, `sd` and `t` keywords replaced, or none where none is.
    #[inline(never)]
    fn keyworded(&mut self) -> Result<Option<Chars>, Error> {
        let id = Chars::of(self.id);
        let mut status = 0;
        // SAFETY: the id is NUL-terminated; ICU answers a new enumeration, or null for none.
        let keys = unsafe { uloc_openKeywords(id.ptr(), &raw mut status) };
        crate::check(status)?;
        if keys.is_null() {
            return Ok(None);
        }
        let mut present = [false; 3];
        enumerate(&Owned::new(keys, status, uenum_close)?, &mut |key| {
            let index = match key {
                b"rg" => 0,
                b"sd" => 1,
                b"t" => 2,
                _ => return,
            };
            if let Some(slot) = present.get_mut(index) {
                *slot = true;
            }
        })?;
        let mut edited: Option<Chars> = None;
        for (present, key) in present.into_iter().zip([c"rg", c"sd", c"t"]) {
            if !present {
                continue;
            }
            let Ok(value) = Chars::written(&mut |out, capacity, status| {
                // SAFETY: the id and key are NUL-terminated and `out` holds `capacity` bytes and
                // one more.
                unsafe { uloc_getKeywordValue(id.ptr(), key.as_ptr(), out, capacity, status) }
            }) else {
                continue;
            };
            let replacement = if key == c"t" {
                Some(self.transformed(value.bytes())?)
            } else {
                self.subdivision(value.bytes())?
            };
            if let Some(replacement) = replacement {
                let next = edited
                    .as_ref()
                    .unwrap_or(&id)
                    .keyword(key.as_ptr(), replacement.ptr())?;
                edited = Some(next);
            }
        }
        Ok(edited)
    }

    /// `replaceSubdivision`: a subdivision's alias, its first code where it is one ICU accepts
    /// (a region as `zzzz` of it), or none at all.
    #[inline(never)]
    fn subdivision(&mut self, value: &[u8]) -> Result<Option<Chars>, Error> {
        let aliases = self.aliases;
        let Some(found) = aliases.find(&aliases.subdivision, &Chars::of(value), &mut self.text)?
        else {
            return Ok(None);
        };
        let first = found
            .of(&self.text)
            .split(|&byte| byte == b' ')
            .next()
            .unwrap_or_default();
        let mut code = [0u8; 12];
        let mut length = if (2..=8).contains(&first.len()) {
            first.len()
        } else {
            0
        };
        if let Some(head) = code.get_mut(..length) {
            head.copy_from_slice(first.get(..length).unwrap_or_default());
        }
        if length == 2 {
            if let Some(tail) = code.get_mut(2..6) {
                tail.copy_from_slice(b"zzzz");
            }
            length = 6;
        }
        Ok(Some(Chars::of(code.get(..length).unwrap_or_default())))
    }

    /// `replaceTransformedExtensions`: a `t` keyword's language canonicalized and lower-cased,
    /// then its fields sorted by key, each value as its Unicode extension type.
    #[inline(never)]
    fn transformed(&mut self, value: &[u8]) -> Result<Chars, Error> {
        let key = transform_key(value, 0);
        let language = match key {
            Some(0) => 0,
            None => value.len(),
            Some(at) => at - 1,
        };
        let mut out = Vec::with_capacity(value.len() + 8);
        if language > 0 {
            let tag = value.get(..language).unwrap_or_default();
            let built = built(|builder| {
                // SAFETY: the builder is live and the tag is the length given.
                unsafe { ulocbld_setLanguageTag(builder, tag.as_ptr().cast(), length(tag)) };
            })?;
            let tag = language_tag(&self.locales.canonicalize(&built)?)?;
            out.extend(tag.bytes().iter().map(u8::to_ascii_lowercase));
        }
        let Some(mut start) = key else {
            return Ok(Chars::of(out));
        };
        let mut fields = Vec::new();
        loop {
            let dash = value
                .get(start..)
                .and_then(|rest| rest.iter().position(|&byte| byte == b'-'));
            let Some(dash) = dash.map(|at| at + start) else {
                return Err(failed(ILLEGAL_ARGUMENT));
            };
            let next = transform_key(value, dash);
            fields.push(Span(start, next.map_or(value.len(), |next| next - 1)));
            match next {
                Some(next) => start = next,
                None => break,
            }
        }
        Span::order(&mut fields, value);
        for field in fields {
            if !out.is_empty() {
                out.push(b'-');
            }
            let field = field.of(value);
            let Some(dash) = field.iter().position(|&byte| byte == b'-') else {
                return Err(failed(ILLEGAL_ARGUMENT));
            };
            let (key, rest) = field.split_at(dash);
            let rest = rest.get(1..).unwrap_or_default();
            out.extend_from_slice(key);
            out.push(b'-');
            let (key, typed) = (Chars::of(key), Chars::of(rest));
            // SAFETY: both are NUL-terminated; ICU answers a static string, the value itself, or
            // null.
            let converted = unsafe { uloc_toUnicodeLocaleType(key.ptr(), typed.ptr()) };
            if converted.is_null() {
                out.extend_from_slice(rest);
            } else {
                // SAFETY: as above, a NUL-terminated string live for this call.
                out.extend_from_slice(unsafe { CStr::from_ptr(converted) }.to_bytes());
            }
        }
        Ok(Chars::of(out))
    }
}

/// `ultag_getTKeyStart` from `from`: where the first `-`-separated subtag that is a `tkey` (a
/// letter and a digit) starts.
fn transform_key(text: &[u8], from: usize) -> Option<usize> {
    let tkey = |subtag: &[u8]| matches!(subtag, [letter, digit] if letter.is_ascii_alphabetic() && digit.is_ascii_digit());
    let mut start = from;
    loop {
        let rest = text.get(start..)?;
        match rest.iter().position(|&byte| byte == b'-') {
            Some(at) => {
                if tkey(rest.get(..at).unwrap_or_default()) {
                    return Some(start);
                }
                start += at + 1;
            }
            None => return tkey(rest).then_some(start),
        }
    }
}

/// A field's length as ICU counts it.
fn length(field: &[u8]) -> i32 {
    i32::try_from(field.len()).unwrap_or(i32::MAX)
}
