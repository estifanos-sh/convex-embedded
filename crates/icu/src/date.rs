//! Date formatters (V8's `js-date-time-format.cc`): the time zone and calendar, the pattern
//! chosen from a skeleton or styles with the hour cycle V8 forces, the instant written in parts,
//! and the interval format of a range.

use std::cell::{OnceCell, RefCell};
use std::ffi::{CStr, c_char};
use std::ptr;
use std::rc::Rc;

use crate::data::Reader;
use crate::formatted::{Fields, Formatted, Span, UFormattedValue};
use crate::names::{UDateTimePatternGenerator, udatpg_close, udatpg_open};
use crate::number::Systems;
use crate::{
    Bytes, Cache, Error, ILLEGAL_ARGUMENT, Id, Owned, Slot, Spec, Status, UBool, UChar, Units,
    Writer, check, failed, opaque,
};

opaque!(
    UDateFormat,
    UCalendar,
    UDateIntervalFormat,
    UFormattedDateInterval,
    UFieldPositionIterator,
    UResourceBundle,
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
    pub(crate) fn uloc_toUnicodeLocaleType(
        key: *const c_char,
        value: *const c_char,
    ) -> *const c_char;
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
}

/// A formatter; its interval format and the two calendars a range sets are built at its first
/// range.
struct Date {
    format: Owned<UDateFormat>,
    interval: OnceCell<Interval>,
}

struct Interval {
    format: Owned<UDateIntervalFormat>,
    from: Owned<UCalendar>,
    to: Owned<UCalendar>,
}

/// `Intl.DateTimeFormat`'s formatters.
pub struct Dates {
    cache: Cache<Date>,
    systems: RefCell<Systems>,
    positions: Slot<UFieldPositionIterator>,
    result: Slot<UFormattedDateInterval>,
    fields: RefCell<Fields>,
    reader: Rc<Reader>,
}

impl Dates {
    pub(crate) fn new(reader: Rc<Reader>) -> Self {
        Self {
            reader,
            cache: Cache::new(),
            systems: RefCell::new(Systems::new()),
            positions: Slot::new(ufieldpositer_open, ufieldpositer_close),
            result: Slot::new(udtitvfmt_openResult, udtitvfmt_closeResult),
            fields: RefCell::new(Fields::new()),
        }
    }

    /// The id `resolvedOptions` answers for a time zone name, `""` for one V8 refuses.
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

    /// `GetSeparator`: the separator `Intl.DurationFormat` joins clock fields with in a locale,
    /// the time separator of its numbering system's symbols (`DateFormatSymbols`).
    #[inline(never)]
    pub fn time_separator(&self, tag: &str) -> Result<Bytes, Error> {
        let mut systems = self.systems.try_borrow_mut().map_err(|_| failed(-1))?;
        self.reader.with(|| {
            let locale = Id::tag(tag)?;
            let mut answer = Bytes::default();
            answer
                .writer()
                .text(match separator(&locale, &mut systems) {
                    Some(0x2e) => b".",
                    Some(0xff1a) => "\u{ff1a}".as_bytes(),
                    Some(0x066b) => "\u{066b}".as_bytes(),
                    _ => b":",
                });
            Ok(answer)
        })?
    }

    /// The hour cycle (`h11`, `h12`, `h23` or `h24`) a locale's times use
    /// (`getDefaultHourCycle`).
    #[inline(never)]
    pub fn cycle(&self, tag: &str) -> Result<Bytes, Error> {
        self.reader.with(|| {
            let generator = generator(&Id::tag(tag)?)?;
            let mut status = 0;
            // SAFETY: the generator is live.
            let cycle = unsafe { udatpg_getDefaultHourCycle(generator.ptr(), &raw mut status) };
            check(status)?;
            let mut answer = Bytes::default();
            answer.writer().text(match cycle {
                0 => b"h11",
                1 => b"h12",
                3 => b"h24",
                _ => b"h23",
            });
            Ok(answer)
        })?
    }

    /// The formatter for the locale `tag` (its calendar, numbering system and hour cycle the
    /// ones V8 resolved) and the shim's options string `spec` (`zone`; a `skeleton`, or `date`
    /// and `time` styles, `full` to `short`; `cycle`, the hour cycle V8 forces on the pattern;
    /// `plain=1` to match a skeleton as `DateFormat::createInstanceForSkeleton` does), and what
    /// it answered: its pattern, calendar, numbering system and the skeleton of its pattern.
    #[inline(never)]
    pub fn open(&mut self, tag: &str, spec: &str) -> Result<(u32, &[u8]), Error> {
        let (reader, systems) = (&self.reader, self.systems.get_mut());
        let at = self
            .cache
            .index(&[tag.as_bytes(), spec.as_bytes()], |out| {
                reader.with(|| open(tag, Spec(spec), systems, out))?
            })?;
        Ok((at, self.cache.answer(at)?))
    }

    /// `formatToParts` of the instant `ms`: type and value of each part.
    #[inline(never)]
    pub fn format(&self, format: u32, ms: f64) -> Result<Bytes, Error> {
        let date = self.cache.get(format)?;
        self.reader.with(|| {
            self.positions.with(|positions| {
                let text = Units::written(&mut |out, capacity, status| {
                    // SAFETY: the format and the iterator are live; `out` holds `capacity` units.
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
                let text = text.units();
                let mut answer = Bytes::default();
                if text.is_empty() {
                    return Ok(answer);
                }
                let mut fields = self.fields.try_borrow_mut().map_err(|_| failed(-1))?;
                let parts = fields.flattened(length(text)?, |regions| {
                    loop {
                        let (mut start, mut limit) = (0, 0);
                        // SAFETY: the iterator holds the fields the format just wrote.
                        let field = unsafe {
                            ufieldpositer_next(positions.ptr(), &raw mut start, &raw mut limit)
                        };
                        if field < 0 {
                            break;
                        }
                        regions.push(Span {
                            field,
                            start,
                            limit,
                        });
                    }
                });
                let mut out = answer.writer();
                for part in parts {
                    out.text(kind(part.field).as_bytes());
                    out.units_with(part.of(text), |unit| plain(unit, false));
                }
                Ok(answer)
            })
        })?
    }

    /// `formatRangeToParts` from `start` to `end`: type, value and source of each part.
    #[inline(never)]
    pub fn range(&self, format: u32, start: f64, end: f64) -> Result<Bytes, Error> {
        let date = self.cache.get(format)?;
        self.reader.with(|| {
            let interval = crate::lazily(&date.interval, || {
                let made = self.interval(format, date)?;
                Ok(made)
            })?;
            let mut status = 0;
            // SAFETY: both calendars are this formatter's own.
            unsafe {
                ucal_setMillis(interval.from.ptr(), start, &raw mut status);
                ucal_setMillis(interval.to.ptr(), end, &raw mut status);
            }
            check(status)?;
            self.result.with(|result| {
                // SAFETY: the format, both calendars and the result are live.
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
                // SAFETY: the value is the result's, read before it formats again.
                let value = unsafe { Formatted::new(value) };
                let text = value.text()?;
                let mut answer = Bytes::default();
                if text.is_empty() {
                    return Ok(answer);
                }
                let mut fields = self.fields.try_borrow_mut().map_err(|_| failed(-1))?;
                let (parts, ends) = fields.parts(
                    value,
                    text,
                    Some(CATEGORY_DATE),
                    Some(CATEGORY_DATE_INTERVAL_SPAN),
                )?;
                let within = |part: &Span, (start, limit): (i32, i32)| {
                    start != limit && part.within((start, limit))
                };
                let mut out = answer.writer();
                for part in parts {
                    out.text(kind(part.field).as_bytes());
                    out.units_with(part.of(text), |unit| plain(unit, true));
                    out.text(if within(part, ends[0]) {
                        b"startRange"
                    } else if within(part, ends[1]) {
                        b"endRange"
                    } else {
                        b"shared"
                    });
                }
                Ok(answer)
            })
        })?
    }

    /// The interval format of the formatter's skeleton, in its locale and time zone, and the
    /// two calendars a range hands it: clones of the formatter's own.
    fn interval(&self, at: u32, date: &Date) -> Result<Interval, Error> {
        let tag = self.cache.key(at)?.next().unwrap_or_default();
        let skeleton = crate::Strings(self.cache.answer(at)?)
            .nth(3)
            .unwrap_or_default();
        let skeleton: Vec<UChar> = skeleton.encode_utf16().collect();
        let locale = Id::tag(tag)?;
        // SAFETY: the format is live and owns its calendar.
        let calendar = unsafe { udat_getCalendar(date.format.ptr()) };
        let zone = Units::written(&mut |out, capacity, status| {
            // SAFETY: the calendar is live and `out` holds `capacity` units.
            unsafe { ucal_getTimeZoneID(calendar, out, capacity, status) }
        })?;
        let zone = zone.units();
        let mut status = 0;
        // SAFETY: the id is NUL-terminated and the skeleton and zone live for the call.
        let format = unsafe {
            udtitvfmt_open(
                locale.ptr(),
                skeleton.as_ptr(),
                length(&skeleton)?,
                zone.as_ptr(),
                length(zone)?,
                &raw mut status,
            )
        };
        let format = Owned::new(format, status, udtitvfmt_close)?;
        let clone = || {
            let mut status = 0;
            // SAFETY: the calendar is live.
            let made = unsafe { ucal_clone(calendar, &raw mut status) };
            Owned::new(made, status, ucal_close)
        };
        Ok(Interval {
            format,
            from: clone()?,
            to: clone()?,
        })
    }
}

fn length(units: &[UChar]) -> Result<i32, Error> {
    i32::try_from(units.len()).map_err(|_| failed(-1))
}

fn generator(locale: &Id) -> Result<Owned<UDateTimePatternGenerator>, Error> {
    let mut status = 0;
    // SAFETY: the id is NUL-terminated.
    let made = unsafe { udatpg_open(locale.ptr(), &raw mut status) };
    Owned::new(made, status, udatpg_close)
}

/// A resource bundle opened from `open`, which answers it and its status.
fn bundle(
    open: impl FnOnce(&mut Status) -> *mut UResourceBundle,
) -> Option<Owned<UResourceBundle>> {
    let mut status = 0;
    let made = open(&mut status);
    Owned::new(made, status, ures_close).ok()
}

/// The time separator of the locale's numbering system (`NumberElements/<system>/symbols/
/// timeSeparator`, each with fallback), where it is one unit.
fn separator(locale: &Id, systems: &mut Systems) -> Option<UChar> {
    let (system, _) = systems.of(locale).ok()?;
    let system = crate::Chars::of(std::str::from_utf8(system).ok()?);
    // SAFETY: the id is NUL-terminated.
    let root = bundle(|status| unsafe { ures_open(ptr::null(), locale.ptr(), status) })?;
    let mut table = root;
    for key in [
        c"NumberElements".as_ptr(),
        system.ptr(),
        c"symbols".as_ptr(),
    ] {
        // SAFETY: the bundle is live and the key NUL-terminated.
        table = bundle(|status| unsafe {
            ures_getByKeyWithFallback(table.ptr(), key, ptr::null_mut(), status)
        })?;
    }
    let (mut length, mut status) = (0, 0);
    // SAFETY: as above; the string is the bundle's data, read before the bundle closes.
    let text = unsafe {
        ures_getStringByKey(
            table.ptr(),
            c"timeSeparator".as_ptr(),
            &raw mut length,
            &raw mut status,
        )
    };
    if status > 0 || text.is_null() || length != 1 {
        return None;
    }
    // SAFETY: ICU answered one unit at `text`.
    Some(unsafe { *text })
}

/// V8 reverts ICU 72's narrow no-break space before a day period (<https://crbug.com/1414292>), and
/// in a range the thin space too.
const fn plain(unit: UChar, thin: bool) -> UChar {
    match unit {
        0x202f => 0x20,
        0x2009 if thin => 0x20,
        _ => unit,
    }
}

/// The `formatToParts` type of a `UDateFormatField`.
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
    let style = |name: &str| match name {
        "full" => 0,
        "long" => 1,
        "medium" => 2,
        "short" => 3,
        _ => NONE,
    };
    let (date_style, time_style) = (style(spec.get("date")), style(spec.get("time")));
    let cycle = spec.get("cycle");
    let locale = Id::tag(tag)?;
    let zone = Zone::of(spec.get("zone")).ok_or_else(|| failed(ILLEGAL_ARGUMENT))?;
    let zone = zone.icu.as_slice();
    let wanted: Vec<UChar> = spec.get("skeleton").encode_utf16().collect();
    let held = OnceCell::new();
    let best = |skeleton: &[UChar], options: i32| -> Result<Units, Error> {
        let generator = crate::lazily(&held, || {
            let made = generator(&locale)?;
            Ok(made)
        })?;
        let length = length(skeleton)?;
        Units::written(&mut |out, capacity, status| {
            // SAFETY: the generator is live, the skeleton lives for the call and `out` holds
            // `capacity` units.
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
        let mut status = 0;
        // SAFETY: the id is NUL-terminated and the zone and pattern live for the call.
        let made = unsafe {
            udat_open(
                time,
                date,
                locale.ptr(),
                zone.as_ptr(),
                length(zone)?,
                if pattern.is_empty() {
                    ptr::null()
                } else {
                    pattern.as_ptr()
                },
                length(pattern)?,
                &raw mut status,
            )
        };
        Owned::new(made, status, udat_close)
    };
    let format = if spec.get("plain") == "1" {
        opened(PATTERN, PATTERN, best(&wanted, 0)?.units())?
    } else if date_style == NONE && time_style == NONE {
        let pattern = best(&wanted, MATCH_HOUR_FIELD_LENGTH)?;
        opened(PATTERN, PATTERN, &replace_cycle(pattern.units(), cycle))?
    } else {
        let made = opened(time_style, date_style, &[])?;
        let pattern = pattern(&made)?;
        if time_style != NONE && !cycle.is_empty() && pattern_cycle(pattern.units()) != cycle {
            let shape = skeleton(pattern.units())?;
            let pattern = best(
                &replace_skeleton(shape.units(), cycle),
                MATCH_HOUR_FIELD_LENGTH,
            )?;
            opened(PATTERN, PATTERN, &replace_cycle(pattern.units(), cycle))?
        } else {
            made
        }
    };
    // SAFETY: the format is live and owns its calendar.
    let calendar = unsafe { udat_getCalendar(format.ptr()) };
    let mut status = 0;
    // SAFETY: the calendar is live; its type is a static string.
    let kind = unsafe { CStr::from_ptr(ucal_getType(calendar, &raw mut status)) };
    check(status)?;
    if kind == c"gregorian" {
        // SAFETY: the calendar is the format's own and nothing else holds it; V8 sets the
        // Gregorian change on the calendar it hands the format, here set on it in place.
        unsafe { ucal_setGregorianChange(calendar.cast_mut(), GREGORIAN_CHANGE, &raw mut status) };
        check(status)?;
    }
    let pattern = pattern(&format)?;
    let shape = skeleton(pattern.units())?;
    // SAFETY: the type is NUL-terminated; ICU answers a static string or null.
    let unicode = unsafe { uloc_toUnicodeLocaleType(c"calendar".as_ptr(), kind.as_ptr()) };
    let (system, _) = systems.of(&locale)?;
    out.units(pattern.units());
    let calendar = if unicode.is_null() {
        kind
    } else {
        // SAFETY: a non-null answer is ICU's static NUL-terminated string.
        unsafe { CStr::from_ptr(unicode) }
    };
    out.text(calendar.to_bytes());
    out.text(system);
    out.units(shape.units());
    Ok(Date {
        format,
        interval: OnceCell::new(),
    })
}

fn pattern(format: &Owned<UDateFormat>) -> Result<Units, Error> {
    Units::written(&mut |out, capacity, status| {
        // SAFETY: the format is live and `out` holds `capacity` units.
        unsafe { udat_toPattern(format.ptr(), 0, out, capacity, status) }
    })
}

/// `DateTimePatternGenerator::staticGetSkeleton`.
fn skeleton(pattern: &[UChar]) -> Result<Units, Error> {
    let length = length(pattern)?;
    Units::written(&mut |out, capacity, status| {
        // SAFETY: the pattern lives for the call and `out` holds `capacity` units.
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

/// The pattern character of an hour cycle.
fn hour(cycle: &str) -> Option<UChar> {
    Some(UChar::from(match cycle {
        "h11" => b'K',
        "h12" => b'h',
        "h23" => b'H',
        "h24" => b'k',
        _ => return None,
    }))
}

fn hourly(unit: UChar) -> bool {
    matches!(u8::try_from(unit), Ok(b'H' | b'h' | b'K' | b'k'))
}

/// `ReplaceHourCycleInPattern`.
fn replace_cycle(pattern: &[UChar], cycle: &str) -> Vec<UChar> {
    let Some(to) = hour(cycle) else {
        return pattern.to_vec();
    };
    let mut replace = true;
    let mut out = Vec::with_capacity(pattern.len() + 1);
    let mut last = 0;
    for &unit in pattern {
        if unit == UChar::from(b'\'') {
            replace = !replace;
            out.push(unit);
        } else if hourly(unit) {
            if replace && last == UChar::from(b'd') {
                out.push(UChar::from(b' '));
            }
            out.push(if replace { to } else { unit });
        } else {
            out.push(unit);
        }
        last = unit;
    }
    out
}

/// `HourCycleFromPattern`.
fn pattern_cycle(pattern: &[UChar]) -> &'static str {
    let mut quoted = false;
    for &unit in pattern {
        match u8::try_from(unit) {
            Ok(b'\'') => quoted = !quoted,
            Ok(b'K') if !quoted => return "h11",
            Ok(b'h') if !quoted => return "h12",
            Ok(b'H') if !quoted => return "h23",
            Ok(b'k') if !quoted => return "h24",
            _ => {}
        }
    }
    ""
}

/// `ReplaceSkeleton`: the hours in the cycle's character, the day periods out.
fn replace_skeleton(skeleton: &[UChar], cycle: &str) -> Vec<UChar> {
    let to = hour(cycle).unwrap_or(0);
    skeleton
        .iter()
        .filter(|&&unit| !matches!(u8::try_from(unit), Ok(b'a' | b'b' | b'B')))
        .map(|&unit| if hourly(unit) { to } else { unit })
        .collect()
}

/// A time zone V8 accepts: the id ICU opens it by, and the one `resolvedOptions` answers.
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
        let canonical = Units::written(&mut |out, capacity, status| {
            // SAFETY: the id lives for the call and `out` holds `capacity` units.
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
        let resolved = match String::from_utf16(canonical.units()).ok()?.as_str() {
            "Etc/Unknown" => return None,
            "Etc/UTC" | "Etc/GMT" => "UTC".to_owned(),
            canonical => canonical.to_owned(),
        };
        Some(Self { icu, resolved })
    }
}

/// `GetOffsetTimeZone`: `±hh`, `±hhmm` or `±hh:mm` in minutes.
fn offset(name: &str) -> Option<i32> {
    let (sign, rest) = if let Some(rest) = name.strip_prefix('+') {
        (1, rest)
    } else if let Some(rest) = name.strip_prefix('-') {
        (-1, rest)
    } else {
        (-1, name.strip_prefix('\u{2212}')?)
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

/// `ToTitleCaseTimezoneLocation`.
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

/// `CanonicalizeTimeZoneID`: the case ICU names a zone in, or none for a name V8 refuses.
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
        if out.len() >= 2 {
            out.replace_range(1..2, "S");
        }
        return Some(out).filter(|out| !out.is_empty());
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
