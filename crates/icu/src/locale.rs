//! docs/spec/runtime/icu.yaml, Locales

use std::ffi::{CStr, c_char};

use rustc_hash::FxHashMap;

use crate::alias::Aliases;
use crate::data::Reader;
use crate::ffi::{
    Bundle, Chars, ILLEGAL_ARGUMENT, Id, Lazy, Owned, Status, UBool, UChar, UEnumeration,
    enumerate, opaque, uenum_close, unicode_type,
};
use crate::names::currency_name;
use crate::number::{
    UNumberingSystem, unumsys_close, unumsys_getName, unumsys_isAlgorithmic, unumsys_open,
};
use crate::{Bytes, Error, Icu, failed};

opaque!(ULocaleBuilder);

const MISSING_RESOURCE: Status = 2;
const INVALID_FORMAT: Status = 3;
const AVAILABLE_WITH_LEGACY_ALIASES: i32 = 2;
const ZONE_CANONICAL_LOCATION: i32 = 2;
const SUNDAY: i32 = 1;
const SATURDAY: i32 = 7;
/// docs/spec/runtime/icu.yaml, Locales
const DAYS: [i32; 7] = [2, 3, 4, 5, 6, 7, 1];
/// docs/spec/runtime/icu.yaml, Locales
const WEEK: [i32; 6] = [SUNDAY, 1, SATURDAY, 0, SUNDAY, DAY_MILLIS];
const DAY_MILLIS: i32 = 86_400_000;
/// docs/spec/runtime/icu.yaml, Locales
const FIRST_DAYS: [&[u8]; 7] = [b"sun", b"mon", b"tue", b"wed", b"thu", b"fri", b"sat"];
/// docs/spec/runtime/icu.yaml, Locales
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
/// docs/spec/runtime/icu.yaml, Locales
const LANGUAGE_CAPACITY: usize = 12;
/// docs/spec/runtime/icu.yaml, Locales
const COLLATION: &CStr = c"icudt77l-coll";

/// docs/spec/runtime/icu.yaml, Locales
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

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) const UNITS: [(&str, &str); 45] = [
    ("acre", "area-acre"),
    ("bit", "digital-bit"),
    ("byte", "digital-byte"),
    ("celsius", "temperature-celsius"),
    ("centimeter", "length-centimeter"),
    ("day", "duration-day"),
    ("degree", "angle-degree"),
    ("fahrenheit", "temperature-fahrenheit"),
    ("fluid-ounce", "volume-fluid-ounce"),
    ("foot", "length-foot"),
    ("gallon", "volume-gallon"),
    ("gigabit", "digital-gigabit"),
    ("gigabyte", "digital-gigabyte"),
    ("gram", "mass-gram"),
    ("hectare", "area-hectare"),
    ("hour", "duration-hour"),
    ("inch", "length-inch"),
    ("kilobit", "digital-kilobit"),
    ("kilobyte", "digital-kilobyte"),
    ("kilogram", "mass-kilogram"),
    ("kilometer", "length-kilometer"),
    ("liter", "volume-liter"),
    ("megabit", "digital-megabit"),
    ("megabyte", "digital-megabyte"),
    ("meter", "length-meter"),
    ("microsecond", "duration-microsecond"),
    ("mile", "length-mile"),
    ("mile-scandinavian", "length-mile-scandinavian"),
    ("milliliter", "volume-milliliter"),
    ("millimeter", "length-millimeter"),
    ("millisecond", "duration-millisecond"),
    ("minute", "duration-minute"),
    ("month", "duration-month"),
    ("nanosecond", "duration-nanosecond"),
    ("ounce", "mass-ounce"),
    ("percent", "concentr-percent"),
    ("petabyte", "digital-petabyte"),
    ("pound", "mass-pound"),
    ("second", "duration-second"),
    ("stone", "mass-stone"),
    ("terabit", "digital-terabit"),
    ("terabyte", "digital-terabyte"),
    ("week", "duration-week"),
    ("yard", "length-yard"),
    ("year", "duration-year"),
];

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn uloc_canonicalize(
        id: *const c_char,
        name: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    pub(crate) fn uloc_getName(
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
    pub(crate) fn uloc_getKeywordValue(
        id: *const c_char,
        keyword: *const c_char,
        value: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    pub(crate) fn uloc_openKeywords(id: *const c_char, status: *mut Status) -> *mut UEnumeration;
    pub(crate) fn uloc_addLikelySubtags(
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
    pub(crate) fn ulocbld_setLanguageTag(
        builder: *mut ULocaleBuilder,
        tag: *const c_char,
        length: i32,
    );
    pub(crate) fn ulocbld_setLanguage(
        builder: *mut ULocaleBuilder,
        language: *const c_char,
        length: i32,
    );
    pub(crate) fn ulocbld_setScript(
        builder: *mut ULocaleBuilder,
        script: *const c_char,
        length: i32,
    );
    fn ulocbld_buildLocaleID(
        builder: *mut ULocaleBuilder,
        id: *mut c_char,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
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
    fn unumsys_openByName(name: *const c_char, status: *mut Status) -> *mut UNumberingSystem;
    fn unumsys_openAvailableNames(status: *mut Status) -> *mut UEnumeration;
    fn ucurr_openISOCurrencies(kind: u32, status: *mut Status) -> *mut UEnumeration;
}

/// docs/spec/runtime/icu.yaml, Locales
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

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Keywords {
    Calendars = 0,
    Collations = 1,
}

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Clone, Copy)]
struct Service {
    name: &'static str,
    listed: Listed,
    /// docs/spec/runtime/icu.yaml, Locales
    needs: Option<Resource>,
}

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Clone, Copy)]
enum Listed {
    Collators,
    Plurals,
    Locales,
}

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Clone, Copy)]
struct Resource {
    path: Option<&'static CStr>,
    key: Option<&'static CStr>,
}

impl Resource {
    const fn keyed(key: &'static CStr) -> Self {
        Self {
            path: None,
            key: Some(key),
        }
    }
}

impl Service {
    const fn new(name: &'static str, listed: Listed, needs: Option<Resource>) -> Self {
        Self {
            name,
            listed,
            needs,
        }
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn keeps(self, name: &[u8]) -> bool {
        self.needs.is_none_or(|Resource { path, key }| {
            validates(&id(name), path, key) || (name == b"nb" && validates(&id(b"no"), path, key))
        })
    }
}

/// docs/spec/runtime/icu.yaml, Locales
#[rustfmt::skip]
const SERVICES: [Service; 6] = [
    Service::new("collator", Listed::Collators, Some(Resource { path: Some(COLLATION), key: None })),
    Service::new("number", Listed::Locales, Some(Resource::keyed(c"NumberElements"))),
    Service::new("date", Listed::Locales, Some(Resource::keyed(c"calendar"))),
    Service::new("plural", Listed::Plurals, None),
    Service::new("list", Listed::Locales, Some(Resource::keyed(c"listPattern"))),
    Service::new("segmenter", Listed::Locales, None),
];

/// docs/spec/runtime/icu.yaml, Locales, Kept
pub(crate) struct Locales {
    available: FxHashMap<(String, String), bool>,
    aliases: Lazy<(), Aliases>,
    weeks: Lazy<(), Bundle>,
}

impl Locales {
    pub(crate) fn new() -> Self {
        Self {
            available: FxHashMap::default(),
            aliases: Lazy::Unmade(()),
            weeks: Lazy::Unmade(()),
        }
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn tagged(&mut self, tag: &str) -> Result<Chars, Error> {
        let locale = Id::read(&Chars::lowered(tag))?;
        LocaleId::decode(locale.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
        let built = built(|builder| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { ulocbld_setLocale(builder, locale.ptr(), -1) };
        })?;
        language_tag(&self.canonicalize(&built)?)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn canonicalize(&mut self, id: &Chars) -> Result<Chars, Error> {
        match canonical_name(id)? {
            Canonical::Known(name) => Ok(name),
            Canonical::Unknown(name) => self.aliases.get(|()| Aliases::open())?.replaced(name),
        }
    }

    fn member(&mut self, reader: &Reader, service: &str, candidate: &str) -> Result<bool, Error> {
        let key = (service.to_owned(), candidate.to_owned());
        if let Some(&member) = self.available.get(&key) {
            return Ok(member);
        }
        let member = match SERVICES.iter().find(|held| held.name == service) {
            Some(&service) => reader.with(|| self.listed(service, candidate.as_bytes()))?,
            None => false,
        };
        self.available.insert(key, member);
        Ok(member)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn listed(&mut self, service: Service, wanted: &[u8]) -> bool {
        let mut matches = |name: &[u8]| {
            (name == wanted
                || self
                    .shortened(name)
                    .is_some_and(|short| short.bytes() == wanted))
                && service.keeps(name)
        };
        let mut found = false;
        match service.listed {
            Listed::Collators => {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                let count = unsafe { ucol_countAvailable() };
                found = (0..count).any(|index| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    let id = unsafe { ucol_getAvailable(index) };
                    if id.is_null() {
                        return false;
                    }
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    let id = Chars::of(unsafe { CStr::from_ptr(id) }.to_bytes());
                    matches(language_tag(&id).as_ref().map_or(&[][..], Chars::bytes))
                });
            }
            Listed::Plurals => plurals(&mut |name| {
                found = matches(dashed(name).bytes());
                found
            }),
            Listed::Locales => {
                let locales = Owned::opened(uenum_close, |status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { uloc_openAvailableByType(AVAILABLE_WITH_LEGACY_ALIASES, status) }
                });
                if let Ok(locales) = locales {
                    // docs/spec/runtime/icu.yaml, Called
                    enumerate(&locales, &mut |name| {
                        found = found || {
                            let name = dashed(name);
                            matches(if name.bytes() == b"en-US-POSIX" {
                                b"en-US-u-va-posix"
                            } else {
                                name.bytes()
                            })
                        };
                    })
                    .unwrap_or_default();
                }
            }
        }
        found
    }

    /// docs/spec/runtime/icu.yaml, Locales
    fn shortened(&mut self, name: &[u8]) -> Option<Chars> {
        let canonical = self.canonicalize(&Chars::of(name)).ok()?;
        let fields = LocaleId::decode(canonical.bytes())?;
        if fields.script.is_empty() {
            return None;
        }
        Some(Chars::joined(&[fields.language, fields.region], b'-'))
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn canonical(&mut self, tag: &str) -> Result<Bytes, Error> {
        let locale = &mut self.locale;
        let canonical = self.reader.with(|| locale.tagged(tag).ok())?;
        let mut answer = Bytes::default();
        answer
            .writer()
            .text(canonical.as_ref().map_or(&[][..], Chars::bytes));
        Ok(answer)
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn available<'a>(&mut self, service: &str, tag: &'a str) -> Result<&'a str, Error> {
        let mut candidate = tag;
        loop {
            if self.locale.member(&self.reader, service, candidate)? {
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

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn valid(&self, key: &str, value: &str, base: &str) -> Result<bool, Error> {
        self.reader.with(|| {
            let (legacy, values) = match key {
                "nu" => {
                    return !matches!(value, "native" | "traditio" | "finance")
                        && decimal(Chars::of(value).c_str());
                }
                "ca" => (
                    c"calendar",
                    Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe {
                            ucal_getKeywordValuesForLocale(c"ca".as_ptr(), c"".as_ptr(), 0, status)
                        }
                    }),
                ),
                "co" if !matches!(value, "standard" | "search") => (
                    c"collation",
                    Id::tag(base).and_then(|locale| {
                        Owned::opened(uenum_close, |status| {
                            // SAFETY: docs/spec/runtime/icu.yaml, Called
                            unsafe {
                                ucol_getKeywordValuesForLocale(
                                    c"co".as_ptr(),
                                    locale.ptr(),
                                    0,
                                    status,
                                )
                            }
                        })
                    }),
                ),
                _ => return false,
            };
            let Ok(values) = values else {
                return false;
            };
            let mut found = false;
            types(legacy, &values, &mut |typed| {
                found = found || typed == value.as_bytes();
            });
            found
        })
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn likely(&self, tag: &str, minimize: bool) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let subtags = if minimize {
                uloc_minimizeSubtags
            } else {
                uloc_addLikelySubtags
            };
            let likely = Chars::written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { subtags(locale.ptr(), out, capacity, status) }
            })?;
            LocaleId::decode(likely.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
            let mut answer = Bytes::default();
            let tag = language_tag(&likely).ok();
            answer
                .writer()
                .text(tag.as_ref().map_or(&[][..], Chars::bytes));
            Ok(answer)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn keywords(&self, kind: Keywords, tag: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let (legacy, values) = match kind {
                Keywords::Calendars => (
                    c"calendar",
                    Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe {
                            ucal_getKeywordValuesForLocale(c"ca".as_ptr(), locale.ptr(), 1, status)
                        }
                    })?,
                ),
                Keywords::Collations => (
                    c"collation",
                    Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe {
                            ucol_getKeywordValuesForLocale(c"co".as_ptr(), locale.ptr(), 1, status)
                        }
                    })?,
                ),
            };
            let mut answer = Bytes::default();
            let mut out = answer.writer();
            types(legacy, &values, &mut |typed| out.text(typed));
            Ok(answer)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn numbering(&self, tag: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let system = Owned::opened(unumsys_close, |status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { unumsys_open(locale.ptr(), status) }
            })?;
            let mut answer = Bytes::default();
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            answer
                .writer()
                .text(unsafe { CStr::from_ptr(unumsys_getName(system.ptr())) }.to_bytes());
            Ok(answer)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn zones(&self, region: &str) -> Result<Bytes, Error> {
        let region = Chars::of(region);
        self.reader.with(|| zones(region.ptr()))?
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn right_to_left(&self, tag: &str) -> Result<bool, Error> {
        self.reader.with(|| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            Id::tag(tag).is_ok_and(|locale| unsafe { uloc_isRightToLeft(locale.ptr()) } != 0)
        })
    }

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn week(&mut self, tag: &str) -> Result<Vec<i32>, Error> {
        let weeks = &mut self.locale.weeks;
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let weeks = weeks.get(|()| Bundle::direct(c"supplementalData")?.child(c"weekData"))?;
            let [first, _, onset, _, cease, _] = week_data(weeks, &week_region(&locale))?;
            let preferred = keyword(&locale, c"fw");
            let first = FIRST_DAYS
                .iter()
                .position(|&day| preferred.bytes() == day)
                .and_then(|at| i32::try_from(at).ok())
                .map_or(first, |at| at + SUNDAY);
            // docs/spec/runtime/icu.yaml, Locales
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

    /// docs/spec/runtime/icu.yaml, Locales
    #[inline(never)]
    pub fn values(&self, kind: Values) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let mut sorted = Sorted::default();
            match kind {
                Values::Calendar => {
                    let values = Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe {
                            ucal_getKeywordValuesForLocale(c"ca".as_ptr(), c"".as_ptr(), 0, status)
                        }
                    })?;
                    types(c"calendar", &values, &mut |typed| sorted.push(typed));
                }
                Values::Collation => {
                    let values = Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe { ucol_getKeywordValues(c"collation".as_ptr(), status) }
                    })?;
                    types(c"collation", &values, &mut |typed| sorted.push(typed));
                }
                Values::Currency => {
                    let codes = Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe {
                            ucurr_openISOCurrencies(
                                CURRENCY_COMMON | CURRENCY_NON_DEPRECATED,
                                status,
                            )
                        }
                    })?;
                    enumerate(&codes, &mut |code| {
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
                    let names = Owned::opened(uenum_close, |status| {
                        // SAFETY: docs/spec/runtime/icu.yaml, Called
                        unsafe { unumsys_openAvailableNames(status) }
                    })?;
                    enumerate(&names, &mut |name| {
                        if decimal(Chars::of(name).c_str()) {
                            sorted.push(name);
                        }
                    })
                    .unwrap_or_default();
                }
                Values::TimeZone => return zones(std::ptr::null()),
                Values::Unit => UNITS
                    .iter()
                    .for_each(|(unit, _)| sorted.push(unit.as_bytes())),
            }
            Ok(sorted.answer())
        })?
    }
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) enum Canonical {
    Known(Chars),
    Unknown(Chars),
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn canonical_name(id: &Chars) -> Result<Canonical, Error> {
    let name = Chars::written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { uloc_canonicalize(id.ptr(), out, capacity, status) }
    })?;
    LocaleId::decode(name.bytes()).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
    Ok(if KNOWN.binary_search(&name.bytes()).is_ok() {
        Canonical::Known(name)
    } else {
        Canonical::Unknown(name)
    })
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) struct LocaleId<'a> {
    pub(crate) language: &'a [u8],
    pub(crate) script: &'a [u8],
    pub(crate) region: &'a [u8],
    pub(crate) variant: &'a [u8],
    pub(crate) keywords: Option<usize>,
}

impl<'a> LocaleId<'a> {
    /// docs/spec/runtime/icu.yaml, Locales
    pub(crate) fn decode(id: &'a [u8]) -> Option<Self> {
        let at = id.iter().position(|&byte| byte == b'@');
        let head = id.get(..at.unwrap_or(id.len()))?;
        // docs/spec/runtime/icu.yaml, Locales
        let mut fields: [(usize, &[u8]); 4] = [(0, &[]); 4];
        let mut start = 0;
        for (slot, field) in fields.iter_mut().zip(head.splitn(4, |&byte| byte == b'_')) {
            let last = start + field.len() == head.len();
            let field = field
                .iter()
                .position(|&byte| byte == b'.')
                .filter(|_| last)
                .and_then(|dot| field.get(..dot))
                .unwrap_or(field);
            *slot = (start, field);
            start += field.len() + 1;
        }
        let [(_, language), rest @ ..] = &fields;
        if language.len() >= LANGUAGE_CAPACITY {
            return None;
        }
        let mut rest = &rest[..];
        let mut script: &[u8] = &[];
        if let [(_, field), tail @ ..] = rest
            && field.len() == 4
            && field.iter().all(u8::is_ascii_alphabetic)
        {
            (script, rest) = (field, tail);
        }
        let mut region: &[u8] = &[];
        if let [(_, field), tail @ ..] = rest
            && matches!(field.len(), 0 | 2 | 3)
        {
            (region, rest) = (field, tail);
        }
        let base = match (at, id.iter().position(|&byte| byte == b'=')) {
            (Some(at), Some(equals)) if at < equals => at,
            _ => id.len(),
        };
        let variant = match rest.first() {
            Some(&(start, field)) if !field.is_empty() => id.get(start..base).unwrap_or_default(),
            _ => &[],
        };
        Some(Self {
            language,
            script,
            region,
            variant,
            keywords: at,
        })
    }
}

/// docs/spec/runtime/icu.yaml, Locales
#[derive(Default)]
struct Sorted(Vec<Vec<u8>>);

impl Sorted {
    fn push(&mut self, text: &[u8]) {
        self.0.push(text.to_vec());
    }

    fn answer(mut self) -> Bytes {
        self.0.sort_unstable();
        let mut answer = Bytes::default();
        let mut out = answer.writer();
        for text in &self.0 {
            out.text(text);
        }
        answer
    }
}

/// docs/spec/runtime/icu.yaml, Locales
fn zones(region: *const c_char) -> Result<Bytes, Error> {
    let ids = Owned::opened(uenum_close, |status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe {
            ucal_openTimeZoneIDEnumeration(
                ZONE_CANONICAL_LOCATION,
                region,
                std::ptr::null(),
                status,
            )
        }
    })?;
    let mut sorted = Sorted::default();
    enumerate(&ids, &mut |id| sorted.push(id))?;
    Ok(sorted.answer())
}

/// docs/spec/runtime/icu.yaml, Locales
fn types(legacy: &CStr, values: &Owned<UEnumeration>, each: &mut dyn FnMut(&[u8])) {
    enumerate(values, &mut |value| {
        let typed = typed(legacy, value);
        if !matches!(typed.bytes(), b"standard" | b"search") {
            each(typed.bytes());
        }
    })
    .unwrap_or_default();
}

/// docs/spec/runtime/icu.yaml, Locales
fn decimal(name: &CStr) -> bool {
    Owned::opened(unumsys_close, |status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { unumsys_openByName(name.as_ptr(), status) }
    })
    .is_ok_and(|system| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { unumsys_isAlgorithmic(system.ptr()) == 0 }
    })
}

/// docs/spec/runtime/icu.yaml, Locales
fn plurals(each: &mut dyn FnMut(&[u8]) -> bool) {
    let Ok(locales) = Bundle::direct(c"plurals").and_then(|rules| rules.child(c"locales")) else {
        return;
    };
    locales.keys(each);
}

/// docs/spec/runtime/icu.yaml, Locales
fn dashed(name: &[u8]) -> Chars {
    Chars::of(
        name.iter()
            .map(|&byte| if byte == b'_' { b'-' } else { byte })
            .collect::<Vec<_>>(),
    )
}

/// docs/spec/runtime/icu.yaml, Locales
fn id(name: &[u8]) -> Chars {
    let name = Chars::of(name);
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { uloc_getName(name.ptr(), out, capacity, status) }
    })
    .ok()
    .filter(|id| LocaleId::decode(id.bytes()).is_some())
    .unwrap_or_else(|| Chars::of(""))
}

/// docs/spec/runtime/icu.yaml, Locales
fn validates(locale: &Chars, path: Option<&CStr>, key: Option<&CStr>) -> bool {
    let found = Bundle::exact(path, locale)
        .is_some_and(|bundle| key.is_none_or(|key| bundle.exact_child(key).is_some()));
    if found {
        return true;
    }
    let Some(fields) = LocaleId::decode(locale.bytes()) else {
        return false;
    };
    let (language, script) = (fields.language, fields.script);
    match (fields.region.is_empty(), script.is_empty()) {
        (false, false) => validates(
            &id(Chars::joined(&[language, script], b'-').bytes()),
            path,
            key,
        ),
        (true, true) => false,
        _ => validates(&id(language), path, key),
    }
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn typed(legacy: &CStr, value: &[u8]) -> Chars {
    let text = Chars::of(value);
    let converted = unicode_type(legacy, text.c_str()).map(|held| Chars::of(held.to_bytes()));
    converted.unwrap_or(text)
}

/// docs/spec/runtime/icu.yaml, Locales
fn titled(code: &[u8]) -> bool {
    let mut units: [UChar; 4] = [0; 4];
    for (unit, &byte) in units.iter_mut().zip(code) {
        *unit = UChar::from(byte);
    }
    let Ok((Some(name), _)) = currency_name(&units, c"en") else {
        return false;
    };
    name != units.get(..code.len().min(3)).unwrap_or_default()
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn built(set: impl FnOnce(*mut ULocaleBuilder)) -> Result<Chars, Error> {
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let builder = Owned::opened(ulocbld_close, |_| unsafe { ulocbld_open() })?;
    set(builder.ptr());
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { ulocbld_buildLocaleID(builder.ptr(), out, capacity, status) }
    })
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn language_tag(id: &Chars) -> Result<Chars, Error> {
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { uloc_toLanguageTag(id.ptr(), out, capacity, 0, status) }
    })
}

/// docs/spec/runtime/icu.yaml, Locales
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
        LocaleId::decode(id)
            .map(|fields| Chars::of(fields.region))
            .filter(|country| !country.bytes().is_empty())
    };
    keyed(c"rg")
        .or_else(|| country(locale.bytes()))
        .or_else(|| keyed(c"sd"))
        .or_else(|| {
            let likely = Chars::written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe { uloc_addLikelySubtags(locale.ptr(), out, capacity, status) }
            })
            .ok()?;
            country(likely.bytes())
        })
        .unwrap_or_else(|| Chars::of(""))
}

/// docs/spec/runtime/icu.yaml, Locales
fn week_data(weeks: &Bundle, region: &Chars) -> Result<[i32; 6], Error> {
    let found = match weeks.child(region.c_str()) {
        Err(Error::Icu(MISSING_RESOURCE)) => weeks.child(c"001"),
        found => found,
    };
    let Ok(found) = found else {
        return Ok(WEEK);
    };
    let week: [i32; 6] = found
        .ints()?
        .try_into()
        .map_err(|_| failed(INVALID_FORMAT))?;
    let day = |at: usize| {
        week.get(at)
            .is_some_and(|day| (SUNDAY..=SATURDAY).contains(day))
    };
    if ![0, 1, 2, 4].into_iter().all(day) {
        return Err(failed(INVALID_FORMAT));
    }
    Ok(week)
}

/// docs/spec/runtime/icu.yaml, Locales
fn keyword(locale: &Id, key: &CStr) -> Chars {
    Chars::written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { uloc_getKeywordValue(locale.ptr(), key.as_ptr(), out, capacity, status) }
    })
    .unwrap_or_else(|_| Chars::of(""))
}

/// docs/spec/runtime/icu.yaml, Locales
pub(crate) fn length(field: &[u8]) -> i32 {
    i32::try_from(field.len()).unwrap_or(i32::MAX)
}
