//! docs/spec/runtime/icu.yaml, Dated

use std::ffi::{CStr, c_char};
use std::ptr;

use crate::ffi::{
    Bundle, Chars, ILLEGAL_ARGUMENT, Id, Lazy, Owned, Status, UBool, UChar, opaque, written,
};
use crate::formatted::{Formatted, Ranges, Span, UFormattedValue, emit};
use crate::locale::typed;
use crate::names::{UDateTimePatternGenerator, udatpg_close, udatpg_open};
use crate::number::Systems;
use crate::{Bytes, Cache, Error, Icu, Spec, Writer, check, failed};

opaque!(
    UDateFormat,
    UCalendar,
    UDateIntervalFormat,
    UFormattedDateInterval,
    UFieldPositionIterator,
);

const PATTERN: i32 = -2;
const NONE: i32 = -1;
const MATCH_HOUR_FIELD_LENGTH: i32 = 1 << 11;
const CATEGORY_DATE: i32 = 1;
const CATEGORY_DATE_INTERVAL_SPAN: i32 = 0x1005;
const GREGORIAN_CHANGE: f64 = -8.64e15;

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn udat_open(
        time: i32,
        date: i32,
        locale: *const c_char,
        zone: *const UChar,
        zone_length: i32,
        pattern: *const UChar,
        pattern_length: i32,
        status: *mut Status,
    ) -> *mut UDateFormat;
    fn udat_close(format: *mut UDateFormat);
    fn udat_toPattern(
        format: *const UDateFormat,
        localized: UBool,
        result: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn udat_getCalendar(format: *const UDateFormat) -> *const UCalendar;
    fn udat_formatForFields(
        format: *const UDateFormat,
        date: f64,
        result: *mut UChar,
        capacity: i32,
        positions: *mut UFieldPositionIterator,
        status: *mut Status,
    ) -> i32;
    fn ufieldpositer_open(status: *mut Status) -> *mut UFieldPositionIterator;
    fn ufieldpositer_close(positions: *mut UFieldPositionIterator);
    fn ufieldpositer_next(
        positions: *mut UFieldPositionIterator,
        start: *mut i32,
        limit: *mut i32,
    ) -> i32;
    fn ucal_clone(calendar: *const UCalendar, status: *mut Status) -> *mut UCalendar;
    pub(crate) fn ucal_close(calendar: *mut UCalendar);
    fn ucal_setMillis(calendar: *mut UCalendar, date: f64, status: *mut Status);
    fn ucal_setGregorianChange(calendar: *mut UCalendar, date: f64, status: *mut Status);
    fn ucal_getType(calendar: *const UCalendar, status: *mut Status) -> *const c_char;
    fn ucal_getTimeZoneID(
        calendar: *const UCalendar,
        result: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn ucal_getCanonicalTimeZoneID(
        id: *const UChar,
        length: i32,
        result: *mut UChar,
        capacity: i32,
        system: *mut UBool,
        status: *mut Status,
    ) -> i32;
    fn udatpg_getBestPatternWithOptions(
        generator: *mut UDateTimePatternGenerator,
        skeleton: *const UChar,
        length: i32,
        options: i32,
        pattern: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn udatpg_getSkeleton(
        unused: *mut UDateTimePatternGenerator,
        pattern: *const UChar,
        length: i32,
        skeleton: *mut UChar,
        capacity: i32,
        status: *mut Status,
    ) -> i32;
    fn udatpg_getDefaultHourCycle(
        generator: *const UDateTimePatternGenerator,
        status: *mut Status,
    ) -> i32;
    fn udtitvfmt_open(
        locale: *const c_char,
        skeleton: *const UChar,
        length: i32,
        zone: *const UChar,
        zone_length: i32,
        status: *mut Status,
    ) -> *mut UDateIntervalFormat;
    fn udtitvfmt_close(format: *mut UDateIntervalFormat);
    fn udtitvfmt_openResult(status: *mut Status) -> *mut UFormattedDateInterval;
    fn udtitvfmt_closeResult(result: *mut UFormattedDateInterval);
    fn udtitvfmt_resultAsValue(
        result: *const UFormattedDateInterval,
        status: *mut Status,
    ) -> *const UFormattedValue;
    fn udtitvfmt_formatCalendarToResult(
        format: *const UDateIntervalFormat,
        from: *mut UCalendar,
        to: *mut UCalendar,
        result: *mut UFormattedDateInterval,
        status: *mut Status,
    );
}

/// docs/spec/runtime/icu.yaml, Dated
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cycle {
    H11,
    H12,
    H23,
    H24,
}

/// docs/spec/runtime/icu.yaml, Dated
const CYCLES: [Cycle; 4] = [Cycle::H11, Cycle::H12, Cycle::H23, Cycle::H24];

/// docs/spec/runtime/icu.yaml, Dated
const QUOTE: UChar = b'\'' as UChar;

impl Cycle {
    fn decode(input: &str) -> Option<Self> {
        CYCLES.into_iter().find(|cycle| cycle.name() == input)
    }

    fn hourly(unit: UChar) -> Option<Self> {
        CYCLES.into_iter().find(|cycle| cycle.unit() == unit)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::H11 => "h11",
            Self::H12 => "h12",
            Self::H23 => "h23",
            Self::H24 => "h24",
        }
    }

    const fn unit(self) -> UChar {
        (match self {
            Self::H11 => b'K',
            Self::H12 => b'h',
            Self::H23 => b'H',
            Self::H24 => b'k',
        }) as UChar
    }
}

/// docs/spec/runtime/icu.yaml, Dated
pub(crate) enum Request {
    Plain,
    Skeleton,
    Styles { date: i32, time: i32 },
}

impl Request {
    fn decode(spec: Spec<'_>) -> Self {
        let style = |name: &str| match spec.get(name) {
            "full" => 0,
            "long" => 1,
            "medium" => 2,
            "short" => 3,
            _ => NONE,
        };
        match (spec.get("plain"), style("date"), style("time")) {
            ("1", _, _) => Self::Plain,
            (_, NONE, NONE) => Self::Skeleton,
            (_, date, time) => Self::Styles { date, time },
        }
    }
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Date {
    format: Owned<UDateFormat>,
    interval: Lazy<(Id, Vec<UChar>), Interval>,
}

pub(crate) struct Interval {
    format: Owned<UDateIntervalFormat>,
    from: Owned<UCalendar>,
    to: Owned<UCalendar>,
}

impl Interval {
    /// docs/spec/runtime/icu.yaml, Dated, Kept
    fn open(date: &Owned<UDateFormat>, locale: &Id, skeleton: &[UChar]) -> Result<Self, Error> {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        let calendar = unsafe { udat_getCalendar(date.ptr()) };
        let zone = written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { ucal_getTimeZoneID(calendar, out, capacity, status) }
        })?;
        let (skeleton_length, zone_length) = (length(skeleton)?, length(&zone)?);
        let format = Owned::opened(udtitvfmt_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                udtitvfmt_open(
                    locale.ptr(),
                    skeleton.as_ptr(),
                    skeleton_length,
                    zone.as_ptr(),
                    zone_length,
                    status,
                )
            }
        })?;
        let clone = || {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            Owned::opened(ucal_close, |status| unsafe { ucal_clone(calendar, status) })
        };
        Ok(Self {
            format,
            from: clone()?,
            to: clone()?,
        })
    }
}

/// docs/spec/runtime/icu.yaml, Kept
pub(crate) struct Dates {
    cache: Cache<Date>,
    systems: Systems,
    positions: Lazy<(), Owned<UFieldPositionIterator>>,
    result: Lazy<(), Owned<UFormattedDateInterval>>,
}

impl Dates {
    pub(crate) fn new() -> Self {
        Self {
            cache: Cache::new(),
            systems: Systems::new(),
            positions: Lazy::Unmade(()),
            result: Lazy::Unmade(()),
        }
    }
}

impl Icu {
    /// docs/spec/runtime/icu.yaml, Dated
    #[inline(never)]
    pub fn zone(&self, name: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let mut answer = Bytes::default();
            let zone = Zone::of(name);
            answer.writer().text(
                zone.as_ref()
                    .map_or_default(|zone| zone.resolved.as_bytes()),
            );
            answer
        })
    }

    /// docs/spec/runtime/icu.yaml, Dated
    #[inline(never)]
    pub fn time_separator(&mut self, tag: &str) -> Result<Bytes, Error> {
        let systems = &mut self.date.systems;
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let mut answer = Bytes::default();
            answer.writer().text(match separator(&locale, systems) {
                Some(0x2e) => b".",
                Some(0xff1a) => "\u{ff1a}".as_bytes(),
                Some(0x066b) => "\u{066b}".as_bytes(),
                _ => b":",
            });
            Ok(answer)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Dated
    #[inline(never)]
    pub fn cycle(&self, tag: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let generator = generator(&Id::tag(tag)?)?;
            let mut status = 0;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let cycle = unsafe { udatpg_getDefaultHourCycle(generator.ptr(), &raw mut status) };
            check(status)?;
            let cycle = usize::try_from(cycle)
                .ok()
                .and_then(|cycle| CYCLES.get(cycle))
                .copied()
                .unwrap_or(Cycle::H23);
            let mut answer = Bytes::default();
            answer.writer().text(cycle.name().as_bytes());
            Ok(answer)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Dated
    #[inline(never)]
    pub fn date_open(&mut self, tag: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let reader = &self.reader;
        let Dates { cache, systems, .. } = &mut self.date;
        let at = cache.index(&[tag.as_bytes(), spec.as_bytes()], |out| {
            reader.with(|| open(tag, Spec(spec), systems, out))?
        })?;
        Ok((at, cache.answer(at)?))
    }

    /// docs/spec/runtime/icu.yaml, Dated
    #[inline(never)]
    pub fn date_format(&mut self, at: u32, ms: f64) -> Result<Bytes, Error> {
        let Dates {
            cache, positions, ..
        } = &mut self.date;
        let date = cache.get(at)?;
        let fields = &mut self.fields;
        self.reader.with(|| {
            let positions = positions.get(|()| {
                Owned::opened(ufieldpositer_close, |status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { ufieldpositer_open(status) }
                })
            })?;
            let text = written(&mut |out, capacity, status| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                unsafe {
                    udat_formatForFields(
                        date.format.ptr(),
                        ms,
                        out,
                        capacity,
                        positions.ptr(),
                        status,
                    )
                }
            })?;
            let spans = std::iter::from_fn(|| {
                let (mut start, mut limit) = (0, 0);
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                let field =
                    unsafe { ufieldpositer_next(positions.ptr(), &raw mut start, &raw mut limit) };
                (field >= 0).then_some(Span {
                    field,
                    start,
                    limit,
                })
            });
            let parts = fields.flattened(length(&text)?, spans);
            let mut answer = Bytes::default();
            emit(
                &mut answer.writer(),
                &text,
                parts,
                None,
                &mut |out, part, units| {
                    out.text(kind(part.field).as_bytes());
                    out.units_with(units, |unit| plain(unit, false));
                },
            );
            Ok(answer)
        })?
    }

    /// docs/spec/runtime/icu.yaml, Dated
    #[inline(never)]
    pub fn date_range(&mut self, at: u32, start: f64, end: f64) -> Result<Bytes, Error> {
        let Dates { cache, result, .. } = &mut self.date;
        let Date { format, interval } = cache.get(at)?;
        let fields = &mut self.fields;
        self.reader.with(|| {
            let interval =
                interval.get(|(locale, skeleton)| Interval::open(format, locale, skeleton))?;
            let mut status = 0;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                ucal_setMillis(interval.from.ptr(), start, &raw mut status);
                ucal_setMillis(interval.to.ptr(), end, &raw mut status);
            }
            check(status)?;
            let result = result.get(|()| {
                Owned::opened(udtitvfmt_closeResult, |status| {
                    // SAFETY: docs/spec/runtime/icu.yaml, Called
                    unsafe { udtitvfmt_openResult(status) }
                })
            })?;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let value = unsafe {
                udtitvfmt_formatCalendarToResult(
                    interval.format.ptr(),
                    interval.from.ptr(),
                    interval.to.ptr(),
                    result.ptr(),
                    &raw mut status,
                );
                udtitvfmt_resultAsValue(result.ptr(), &raw mut status)
            };
            check(status)?;
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let value = unsafe { Formatted::new(value) };
            let text = value.text()?;
            let mut ranges = Ranges::new(CATEGORY_DATE_INTERVAL_SPAN);
            let parts = fields.parts(value, text, Some(CATEGORY_DATE), Some(&mut ranges))?;
            let mut answer = Bytes::default();
            emit(
                &mut answer.writer(),
                text,
                parts,
                Some(&ranges),
                &mut |out, part, units| {
                    out.text(kind(part.field).as_bytes());
                    out.units_with(units, |unit| plain(unit, true));
                },
            );
            Ok(answer)
        })?
    }
}

fn length(units: &[UChar]) -> Result<i32, Error> {
    i32::try_from(units.len()).map_err(|_| failed(-1))
}

fn generator(locale: &Id) -> Result<Owned<UDateTimePatternGenerator>, Error> {
    Owned::opened(udatpg_close, |status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { udatpg_open(locale.ptr(), status) }
    })
}

/// docs/spec/runtime/icu.yaml, Dated
fn separator(locale: &Id, systems: &mut Systems) -> Option<UChar> {
    let system = Chars::of(systems.of(locale).ok()?.0);
    let symbols = Bundle::open(None, locale.chars())
        .ok()?
        .fallback_child(c"NumberElements")
        .ok()?
        .fallback_child(system.c_str())
        .ok()?
        .fallback_child(c"symbols")
        .ok()?;
    match symbols.string(c"timeSeparator").ok()? {
        &[unit] => Some(unit),
        _ => None,
    }
}

/// docs/spec/runtime/icu.yaml, Dated
const fn plain(unit: UChar, thin: bool) -> UChar {
    match unit {
        0x202f => 0x20,
        0x2009 if thin => 0x20,
        _ => unit,
    }
}

/// docs/spec/runtime/icu.yaml, Dated
const fn kind(field: i32) -> &'static str {
    match field {
        -1 => "literal",
        0 => "era",
        1 | 18 | 20 => "year",
        2 | 26 => "month",
        3 => "day",
        4 | 5 | 15 | 16 => "hour",
        6 => "minute",
        7 => "second",
        8 => "fractionalSecond",
        9 | 19 | 25 => "weekday",
        14 | 35 | 36 => "dayPeriod",
        17 | 23 | 24 | 29 | 31 | 32 | 33 => "timeZoneName",
        30 => "yearName",
        34 => "relatedYear",
        _ => "unknown",
    }
}

fn open(
    tag: &str,
    spec: Spec<'_>,
    systems: &mut Systems,
    out: &mut Writer<'_>,
) -> Result<Date, Error> {
    let request = Request::decode(spec);
    let cycle = Cycle::decode(spec.get("cycle"));
    let locale = Id::tag(tag)?;
    let zone = Zone::of(spec.get("zone")).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
    let zone = zone.icu.as_slice();
    let wanted: Vec<UChar> = spec.get("skeleton").encode_utf16().collect();
    let best = |skeleton: &[UChar], options: i32| -> Result<Vec<UChar>, Error> {
        let generator = generator(&locale)?;
        let length = length(skeleton)?;
        written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                udatpg_getBestPatternWithOptions(
                    generator.ptr(),
                    skeleton.as_ptr(),
                    length,
                    options,
                    out,
                    capacity,
                    status,
                )
            }
        })
    };
    let opened = |time: i32, date: i32, pattern: &[UChar]| -> Result<Owned<UDateFormat>, Error> {
        let (zone_length, pattern_length) = (length(zone)?, length(pattern)?);
        Owned::opened(udat_close, |status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                udat_open(
                    time,
                    date,
                    locale.ptr(),
                    zone.as_ptr(),
                    zone_length,
                    pattern.as_ptr(),
                    pattern_length,
                    status,
                )
            }
        })
    };
    let cycled = |skeleton: &[UChar]| -> Result<Owned<UDateFormat>, Error> {
        let found = best(skeleton, MATCH_HOUR_FIELD_LENGTH)?;
        opened(PATTERN, PATTERN, &replace_cycle(&found, cycle))
    };
    let format = match request {
        Request::Plain => opened(PATTERN, PATTERN, &best(&wanted, 0)?)?,
        Request::Skeleton => cycled(&wanted)?,
        Request::Styles { date, time } => {
            let made = opened(time, date, &[])?;
            let shown = pattern(&made)?;
            match cycle.filter(|&cycle| time != NONE && pattern_cycle(&shown) != Some(cycle)) {
                Some(cycle) => cycled(&replace_skeleton(&skeleton(&shown)?, cycle))?,
                None => made,
            }
        }
    };
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let calendar = unsafe { udat_getCalendar(format.ptr()) };
    let mut status = 0;
    // SAFETY: docs/spec/runtime/icu.yaml, Called
    let kind = unsafe { CStr::from_ptr(ucal_getType(calendar, &raw mut status)) };
    check(status)?;
    if kind == c"gregorian" {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { ucal_setGregorianChange(calendar.cast_mut(), GREGORIAN_CHANGE, &raw mut status) };
        check(status)?;
    }
    let pattern = pattern(&format)?;
    let shape = skeleton(&pattern)?;
    let calendar = typed(c"calendar", kind.to_bytes());
    let (system, _) = systems.of(&locale)?;
    out.units(&pattern);
    out.text(calendar.bytes());
    out.text(system);
    out.units(&shape);
    Ok(Date {
        format,
        interval: Lazy::Unmade((locale, shape)),
    })
}

fn pattern(format: &Owned<UDateFormat>) -> Result<Vec<UChar>, Error> {
    written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { udat_toPattern(format.ptr(), 0, out, capacity, status) }
    })
}

/// docs/spec/runtime/icu.yaml, Dated
fn skeleton(pattern: &[UChar]) -> Result<Vec<UChar>, Error> {
    let length = length(pattern)?;
    written(&mut |out, capacity, status| {
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe {
            udatpg_getSkeleton(
                ptr::null_mut(),
                pattern.as_ptr(),
                length,
                out,
                capacity,
                status,
            )
        }
    })
}

/// docs/spec/runtime/icu.yaml, Dated
fn replace_cycle(pattern: &[UChar], cycle: Option<Cycle>) -> Vec<UChar> {
    let Some(to) = cycle.map(Cycle::unit) else {
        return pattern.to_vec();
    };
    let mut replace = true;
    let mut out = Vec::with_capacity(pattern.len() + 1);
    let mut last = 0;
    for &unit in pattern {
        replace ^= unit == QUOTE;
        let hour = replace && Cycle::hourly(unit).is_some();
        if hour && last == UChar::from(b'd') {
            out.push(UChar::from(b' '));
        }
        out.push(if hour { to } else { unit });
        last = unit;
    }
    out
}

/// docs/spec/runtime/icu.yaml, Dated
fn pattern_cycle(pattern: &[UChar]) -> Option<Cycle> {
    let mut quoted = false;
    for &unit in pattern {
        quoted ^= unit == QUOTE;
        if let Some(cycle) = Cycle::hourly(unit).filter(|_| !quoted) {
            return Some(cycle);
        }
    }
    None
}

/// docs/spec/runtime/icu.yaml, Dated
fn replace_skeleton(skeleton: &[UChar], cycle: Cycle) -> Vec<UChar> {
    skeleton
        .iter()
        .filter(|&&unit| !matches!(u8::try_from(unit), Ok(b'a' | b'b' | b'B')))
        .map(|&unit| Cycle::hourly(unit).map_or(unit, |_| cycle.unit()))
        .collect()
}

/// docs/spec/runtime/icu.yaml, Dated
struct Zone {
    icu: Vec<UChar>,
    resolved: String,
}

impl Zone {
    fn of(name: &str) -> Option<Self> {
        if let Some(minutes) = offset(name) {
            let sign = if minutes < 0 { '-' } else { '+' };
            let total = minutes.unsigned_abs();
            let resolved = format!("{sign}{:02}:{:02}", total / 60, total % 60);
            return Some(Self {
                icu: format!("GMT{resolved}").encode_utf16().collect(),
                resolved,
            });
        }
        let icu: Vec<UChar> = cased(name)?.encode_utf16().collect();
        let length = length(&icu).ok()?;
        let mut system = 0;
        let canonical = written(&mut |out, capacity, status| {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe {
                ucal_getCanonicalTimeZoneID(
                    icu.as_ptr(),
                    length,
                    out,
                    capacity,
                    &raw mut system,
                    status,
                )
            }
        })
        .ok()?;
        let resolved = match String::from_utf16(&canonical).ok()?.as_str() {
            "Etc/Unknown" => return None,
            "Etc/UTC" | "Etc/GMT" => "UTC".to_owned(),
            canonical => canonical.to_owned(),
        };
        Some(Self { icu, resolved })
    }
}

/// docs/spec/runtime/icu.yaml, Dated
fn offset(name: &str) -> Option<i32> {
    let (sign, rest) = if let Some(rest) = name.strip_prefix('+') {
        (1, rest)
    } else {
        (-1, name.strip_prefix(['-', '\u{2212}'])?)
    };
    let two = |text: Option<&[u8]>| -> Option<i32> {
        match text? {
            [tens @ b'0'..=b'9', ones @ b'0'..=b'9'] => {
                Some(i32::from(tens - b'0') * 10 + i32::from(ones - b'0'))
            }
            _ => None,
        }
    };
    let bytes = rest.as_bytes();
    let hours = two(bytes.get(..2))?;
    let minutes = match bytes.len() {
        2 => 0,
        4 => two(bytes.get(2..))?,
        5 if bytes.get(2) == Some(&b':') => two(bytes.get(3..))?,
        _ => return None,
    };
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 60 + minutes))
}

/// docs/spec/runtime/icu.yaml, Dated
fn title(input: &str) -> Option<String> {
    let mut out = String::with_capacity(input.len());
    let mut word = 0;
    for byte in input.bytes() {
        if byte.is_ascii_alphabetic() {
            out.push(char::from(if word == 0 {
                byte.to_ascii_uppercase()
            } else {
                byte.to_ascii_lowercase()
            }));
            word += 1;
        } else if matches!(byte, b'_' | b'-' | b'/') {
            if word == 2 && (out.ends_with("Of") || out.ends_with("Es") || out.ends_with("Au")) {
                let at = out.len() - 2;
                let lower = out.get(at..=at).unwrap_or_default().to_ascii_lowercase();
                out.replace_range(at..=at, &lower);
            }
            out.push(char::from(byte));
            word = 0;
        } else {
            return None;
        }
    }
    Some(out)
}

/// docs/spec/runtime/icu.yaml, Dated
fn cased(input: &str) -> Option<String> {
    const SPECIAL: [&str; 16] = [
        "America/Argentina/ComodRivadavia",
        "America/Knox_IN",
        "Antarctica/DumontDUrville",
        "Antarctica/McMurdo",
        "Australia/ACT",
        "Australia/LHI",
        "Australia/NSW",
        "Brazil/DeNoronha",
        "Chile/EasterIsland",
        "GB",
        "GB-Eire",
        "Mexico/BajaNorte",
        "Mexico/BajaSur",
        "NZ",
        "NZ-CHAT",
        "W-SU",
    ];
    let up = input.to_ascii_uppercase();
    let found = if up.len() == 3 {
        Some(if up == "GMT" {
            "UTC".to_owned()
        } else {
            up.clone()
        })
    } else if up.len() == 7 && up.as_bytes().get(3).is_some_and(u8::is_ascii_digit) {
        Some(up.clone())
    } else if let Some(rest) = up.strip_prefix("ETC/") {
        if matches!(rest, "UTC" | "GMT" | "UCT") {
            Some("UTC".to_owned())
        } else if rest.starts_with("GMT") {
            let tail = input.get(7..).unwrap_or_default();
            let valid = matches!(
                tail.as_bytes(),
                [b'0'] | [b'+' | b'-', b'0'..=b'9'] | [b'+' | b'-', b'1', b'0'..=b'4']
            );
            return valid.then(|| format!("Etc/GMT{tail}"));
        } else {
            None
        }
    } else if up.starts_with("GMT") {
        matches!(up.as_str(), "GMT0" | "GMT+0" | "GMT-0").then(|| "UTC".to_owned())
    } else if up.starts_with("US/") {
        let mut out = title(input)?;
        out.replace_range(1..2, "S");
        return Some(out);
    } else {
        up.strip_prefix("SYSTEMV/")
            .map(|rest| format!("SystemV/{rest}"))
    };
    if found.is_some() {
        return found;
    }
    if let Some(special) = SPECIAL
        .iter()
        .find(|special| special.eq_ignore_ascii_case(&up))
    {
        return Some((*special).to_owned());
    }
    title(input).filter(|out| !out.is_empty())
}
