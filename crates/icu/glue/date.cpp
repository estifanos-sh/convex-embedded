// `Intl.DateTimeFormat` as V8 14.9 builds it on ICU4C (`src/objects/js-date-time-format.cc`): the
// time zone and calendar, the pattern chosen from a skeleton or styles with the hour cycle V8
// forces, the instant written in parts, and the interval format of a range.

#include <stdio.h>
#include <string.h>

#include <algorithm>
#include <memory>
#include <string>
#include <utility>
#include <vector>

#include "glue.h"
#include "unicode/calendar.h"
#include "unicode/datefmt.h"
#include "unicode/dtfmtsym.h"
#include "unicode/dtitvfmt.h"
#include "unicode/dtptngen.h"
#include "unicode/fieldpos.h"
#include "unicode/fmtable.h"
#include "unicode/gregocal.h"
#include "unicode/locid.h"
#include "unicode/numsys.h"
#include "unicode/smpdtfmt.h"
#include "unicode/timezone.h"
#include "unicode/uloc.h"

namespace {

struct Date {
    std::unique_ptr<icu::SimpleDateFormat> format;
    std::unique_ptr<icu::DateIntervalFormat> interval;
    icu::Locale locale;
    std::string skeleton;
};

const UDate GREGORIAN_CHANGE = -8.64e15;

/** `ToTitleCaseTimezoneLocation`. */
std::string title(const std::string &input) {
    std::string out;
    int word = 0;
    for (char b : input) {
        bool alpha = (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z');
        if (alpha) {
            if (word == 0) {
                out.push_back(b >= 'a' && b <= 'z' ? static_cast<char>(b - 32) : b);
            } else {
                out.push_back(b >= 'A' && b <= 'Z' ? static_cast<char>(b + 32) : b);
            }
            word++;
        } else if (b == '_' || b == '-' || b == '/') {
            if (word == 2) {
                std::string tail = out.substr(out.size() - 2);
                if (tail == "Of" || tail == "Es" || tail == "Au") {
                    out[out.size() - 2] = static_cast<char>(out[out.size() - 2] + 32);
                }
            }
            out.push_back(b);
            word = 0;
        } else {
            return std::string();
        }
    }
    return out;
}

std::string upper(std::string text) {
    for (char &c : text) {
        if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 32);
    }
    return text;
}

/** `CanonicalizeTimeZoneID`: the case ICU names a zone in, or "" for a name V8 refuses. */
std::string cased(const std::string &input) {
    static const char *const SPECIAL[] = {
        "America/Argentina/ComodRivadavia", "America/Knox_IN", "Antarctica/DumontDUrville",
        "Antarctica/McMurdo", "Australia/ACT", "Australia/LHI", "Australia/NSW",
        "Brazil/DeNoronha", "Chile/EasterIsland", "GB", "GB-Eire", "Mexico/BajaNorte",
        "Mexico/BajaSur", "NZ", "NZ-CHAT", "W-SU",
    };
    std::string up = upper(input);
    if (up.size() == 3) {
        return up == "GMT" ? "UTC" : up;
    }
    if (up.size() == 7 && up[3] >= '0' && up[3] <= '9') {
        return up;
    }
    if (up.compare(0, 4, "ETC/") == 0) {
        std::string rest = up.substr(4);
        if (rest == "UTC" || rest == "GMT" || rest == "UCT") return "UTC";
        if (rest.compare(0, 3, "GMT") == 0) {
            std::string tail = input.size() > 7 ? input.substr(7) : std::string();
            bool signs = !tail.empty() && (tail[0] == '+' || tail[0] == '-');
            bool valid = tail == "0" ||
                         (tail.size() == 2 && signs && tail[1] >= '0' && tail[1] <= '9') ||
                         (tail.size() == 3 && signs && tail[1] == '1' && tail[2] >= '0' &&
                          tail[2] <= '4');
            return valid ? "Etc/GMT" + tail : std::string();
        }
    } else if (up.compare(0, 3, "GMT") == 0) {
        if (up == "GMT0" || up == "GMT+0" || up == "GMT-0") return "UTC";
    } else if (up.compare(0, 3, "US/") == 0) {
        std::string out = title(input);
        if (out.size() >= 2) out[1] = 'S';
        return out;
    } else if (up.compare(0, 8, "SYSTEMV/") == 0) {
        return "SystemV/" + up.substr(8);
    }
    for (const char *special : SPECIAL) {
        if (upper(special) == up) return special;
    }
    return title(input);
}

/** `GetOffsetTimeZone`: `±hh`, `±hhmm` or `±hh:mm` in minutes, or false. */
bool offset(const std::string &name, int32_t *minutes) {
    if (name.empty()) return false;
    int sign = 0;
    size_t at = 0;
    if (name[0] == '+') {
        sign = 1;
        at = 1;
    } else if (name[0] == '-') {
        sign = -1;
        at = 1;
    } else if (name.compare(0, 3, "\xE2\x88\x92") == 0) {
        sign = -1;
        at = 3;
    } else {
        return false;
    }
    std::string rest = name.substr(at);
    auto digit = [&](size_t index) { return index < rest.size() && rest[index] >= '0' && rest[index] <= '9'; };
    if (!digit(0) || !digit(1)) return false;
    int hours = (rest[0] - '0') * 10 + (rest[1] - '0');
    if (hours > 23) return false;
    int mins = 0;
    if (rest.size() == 2) {
        mins = 0;
    } else if (rest.size() == 4 && digit(2) && digit(3)) {
        mins = (rest[2] - '0') * 10 + (rest[3] - '0');
    } else if (rest.size() == 5 && rest[2] == ':' && digit(3) && digit(4)) {
        mins = (rest[3] - '0') * 10 + (rest[4] - '0');
    } else {
        return false;
    }
    if (mins > 59) return false;
    *minutes = sign * (hours * 60 + mins);
    return true;
}

/** The zone V8 accepts for `name`, and the id `resolvedOptions` answers; null for a refused one. */
icu::TimeZone *zone(const std::string &name, std::string *resolved) {
    int32_t minutes = 0;
    if (offset(name, &minutes)) {
        int32_t total = minutes < 0 ? -minutes : minutes;
        char id[16];
        snprintf(id, sizeof(id), "%c%02d:%02d", minutes < 0 ? '-' : '+', total / 60, total % 60);
        *resolved = id;
        char custom[16];
        snprintf(custom, sizeof(custom), "GMT%c%02d:%02d", minutes < 0 ? '-' : '+', total / 60,
                 total % 60);
        return icu::TimeZone::createTimeZone(icu::UnicodeString(custom, -1, US_INV));
    }
    std::string canonical = cased(name);
    if (canonical.empty()) return nullptr;
    std::unique_ptr<icu::TimeZone> made(
        icu::TimeZone::createTimeZone(icu::UnicodeString(canonical.c_str(), -1, US_INV)));
    icu::UnicodeString id;
    made->getID(id);
    if (id == icu::UnicodeString("Etc/Unknown", -1, US_INV)) return nullptr;
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString canon;
    icu::TimeZone::getCanonicalID(id, canon, status);
    if (U_FAILURE(status)) return nullptr;
    if (canon == icu::UnicodeString("Etc/UTC", -1, US_INV) ||
        canon == icu::UnicodeString("Etc/GMT", -1, US_INV)) {
        canon = icu::UnicodeString("UTC", -1, US_INV);
    }
    canon.toUTF8String(*resolved);
    return made.release();
}

char hourChar(const std::string &cycle) {
    if (cycle == "h11") return 'K';
    if (cycle == "h12") return 'h';
    if (cycle == "h23") return 'H';
    if (cycle == "h24") return 'k';
    return 0;
}

/** `ReplaceHourCycleInPattern`. */
icu::UnicodeString replaceCycle(const icu::UnicodeString &pattern, const std::string &cycle) {
    char to = hourChar(cycle);
    if (to == 0) return pattern;
    bool replace = true;
    icu::UnicodeString result;
    char16_t last = 0;
    for (int32_t at = 0; at < pattern.length(); at++) {
        char16_t ch = pattern.charAt(at);
        switch (ch) {
            case u'\'':
                replace = !replace;
                result.append(ch);
                break;
            case u'H':
            case u'h':
            case u'K':
            case u'k':
                if (replace && last == u'd') result.append(u' ');
                result.append(replace ? static_cast<char16_t>(to) : ch);
                break;
            default:
                result.append(ch);
                break;
        }
        last = ch;
    }
    return result;
}

/** `HourCycleFromPattern`. */
std::string patternCycle(const icu::UnicodeString &pattern) {
    bool quoted = false;
    for (int32_t at = 0; at < pattern.length(); at++) {
        char16_t ch = pattern.charAt(at);
        if (ch == u'\'') {
            quoted = !quoted;
        } else if (!quoted) {
            if (ch == u'K') return "h11";
            if (ch == u'h') return "h12";
            if (ch == u'H') return "h23";
            if (ch == u'k') return "h24";
        }
    }
    return std::string();
}

/** `ReplaceSkeleton`: the hours in the cycle's character, the day periods out. */
icu::UnicodeString replaceSkeleton(const icu::UnicodeString &skeleton, const std::string &cycle) {
    char16_t to = static_cast<char16_t>(hourChar(cycle));
    icu::UnicodeString result;
    for (int32_t at = 0; at < skeleton.length(); at++) {
        char16_t ch = skeleton.charAt(at);
        if (ch == u'a' || ch == u'b' || ch == u'B') continue;
        result.append(ch == u'h' || ch == u'H' || ch == u'K' || ch == u'k' ? to : ch);
    }
    return result;
}

icu::SimpleDateFormat *simple_format(icu::DateFormat *format) {
    if (format == nullptr || format->getDynamicClassID() != icu::SimpleDateFormat::getStaticClassID()) {
        return nullptr;
    }
    return static_cast<icu::SimpleDateFormat *>(format);
}

std::string utf8(const icu::UnicodeString &text) {
    std::string out;
    text.toUTF8String(out);
    return out;
}

const char *kind(int32_t field) {
    switch (field) {
        case UDAT_YEAR_FIELD:
        case UDAT_EXTENDED_YEAR_FIELD:
        case UDAT_YEAR_WOY_FIELD:
            return "year";
        case UDAT_YEAR_NAME_FIELD:
            return "yearName";
        case UDAT_MONTH_FIELD:
        case UDAT_STANDALONE_MONTH_FIELD:
            return "month";
        case UDAT_DATE_FIELD:
            return "day";
        case UDAT_HOUR_OF_DAY1_FIELD:
        case UDAT_HOUR_OF_DAY0_FIELD:
        case UDAT_HOUR1_FIELD:
        case UDAT_HOUR0_FIELD:
            return "hour";
        case UDAT_MINUTE_FIELD:
            return "minute";
        case UDAT_SECOND_FIELD:
            return "second";
        case UDAT_DAY_OF_WEEK_FIELD:
        case UDAT_DOW_LOCAL_FIELD:
        case UDAT_STANDALONE_DAY_FIELD:
            return "weekday";
        case UDAT_AM_PM_FIELD:
        case UDAT_AM_PM_MIDNIGHT_NOON_FIELD:
        case UDAT_FLEXIBLE_DAY_PERIOD_FIELD:
            return "dayPeriod";
        case UDAT_TIMEZONE_FIELD:
        case UDAT_TIMEZONE_RFC_FIELD:
        case UDAT_TIMEZONE_GENERIC_FIELD:
        case UDAT_TIMEZONE_SPECIAL_FIELD:
        case UDAT_TIMEZONE_LOCALIZED_GMT_OFFSET_FIELD:
        case UDAT_TIMEZONE_ISO_FIELD:
        case UDAT_TIMEZONE_ISO_LOCAL_FIELD:
            return "timeZoneName";
        case UDAT_ERA_FIELD:
            return "era";
        case UDAT_FRACTIONAL_SECOND_FIELD:
            return "fractionalSecond";
        case UDAT_RELATED_YEAR_FIELD:
            return "relatedYear";
        default:
            return "unknown";
    }
}

/** V8 reverts ICU 72's narrow no-break space before a day period (https://crbug.com/1414292). */
icu::UnicodeString plain(icu::UnicodeString text, bool thin) {
    text.findAndReplace(icu::UnicodeString(static_cast<char16_t>(0x202f)),
                        icu::UnicodeString(static_cast<char16_t>(0x20)));
    if (thin) {
        text.findAndReplace(icu::UnicodeString(static_cast<char16_t>(0x2009)),
                            icu::UnicodeString(static_cast<char16_t>(0x20)));
    }
    return text;
}

}  // namespace

U_CDECL_BEGIN

/** `timeZone`: the id `resolvedOptions` answers for a zone name, or "" for one V8 refuses. */
UErrorCode icu_zone(const char *name, IcuBytes *answer) {
    std::string resolved;
    std::unique_ptr<icu::TimeZone> made(zone(name, &resolved));
    convex::Out out;
    out.text(made == nullptr ? std::string() : resolved);
    return out.release(answer);
}

/** `GetSeparator`: the time separator Intl.DurationFormat joins clock fields with. */
UErrorCode icu_time_separator(const char *tag, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(tag, status);
    if (U_FAILURE(status)) return status;
    icu::DateFormatSymbols symbols(locale, status);
    convex::Out out;
    icu::UnicodeString separator;
    if (U_SUCCESS(status)) symbols.getTimeSeparatorString(separator);
    char16_t found = separator.length() == 1 ? separator.charAt(0) : u':';
    out.text(found == u'.' ? "." : found == 0xFF1A ? "\xEF\xBC\x9A" : found == 0x066B ? "\xD9\xAB" : ":");
    return out.release(answer);
}

/** The hour cycle of a locale's times (`getDefaultHourCycle`). */
UErrorCode icu_cycle(const char *tag, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(tag, status);
    if (U_FAILURE(status)) return status;
    std::unique_ptr<icu::DateTimePatternGenerator> generator(
        icu::DateTimePatternGenerator::createInstance(locale, status));
    if (U_FAILURE(status)) return status;
    UDateFormatHourCycle cycle = generator->getDefaultHourCycle(status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(cycle == UDAT_HOUR_CYCLE_11   ? "h11"
             : cycle == UDAT_HOUR_CYCLE_12 ? "h12"
             : cycle == UDAT_HOUR_CYCLE_24 ? "h24"
                                           : "h23");
    return out.release(answer);
}

/** A date formatter for the locale `tag` (its calendar, numbering system and hour cycle the
 * ones V8 resolved) and the options of `spec`: `zone`; a `skeleton`, or `date` and `time` styles
 * (`full` to `short`); `cycle`, the hour cycle V8 forces on the pattern; `plain=1` to match a
 * skeleton as `DateFormat::createInstanceForSkeleton` does. Answers its pattern, calendar,
 * numbering system and the skeleton of its pattern. */
UErrorCode icu_date_open(const char *tag, size_t tag_length, const char *text, size_t length,
                         void **handle, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    convex::Spec spec(text, length);
    static const std::pair<const char *, int32_t> STYLES[] = {
        {"full", 0}, {"long", 1}, {"medium", 2}, {"short", 3}};
    int32_t date_style = convex::find(spec.get("date"), STYLES).value_or(-1);
    int32_t time_style = convex::find(spec.get("time"), STYLES).value_or(-1);
    std::string_view skeleton = spec.get("skeleton");
    std::string zone_name(spec.get("zone"));
    bool simple = spec.get("plain") == "1";
    icu::Locale locale =
        icu::Locale::forLanguageTag(icu::StringPiece(tag, static_cast<int32_t>(tag_length)), status);
    if (U_FAILURE(status)) return status;
    std::string resolved;
    std::unique_ptr<icu::TimeZone> time_zone(zone(zone_name, &resolved));
    if (time_zone == nullptr) return U_ILLEGAL_ARGUMENT_ERROR;
    std::unique_ptr<icu::Calendar> calendar(icu::Calendar::createInstance(time_zone.release(), locale, status));
    if (U_FAILURE(status)) return status;
    if (calendar->getDynamicClassID() == icu::GregorianCalendar::getStaticClassID()) {
        static_cast<icu::GregorianCalendar *>(calendar.get())->setGregorianChange(GREGORIAN_CHANGE, status);
    }
    std::unique_ptr<icu::DateTimePatternGenerator> generator(
        icu::DateTimePatternGenerator::createInstance(locale, status));
    if (U_FAILURE(status)) return status;
    std::string hc(spec.get("cycle"));
    std::unique_ptr<icu::SimpleDateFormat> format;
    icu::UnicodeString pattern;
    icu::UnicodeString wanted = convex::unicode(skeleton.data(), skeleton.size());
    if (simple) {
        std::unique_ptr<icu::DateFormat> made(icu::DateFormat::createInstanceForSkeleton(
            wanted, locale, status));
        if (U_FAILURE(status)) return status;
        icu::SimpleDateFormat *simple = simple_format(made.get());
        if (simple != nullptr) {
            made.release();
            format.reset(simple);
        }
    } else if (date_style < 0 && time_style < 0) {
        pattern = generator->getBestPattern(wanted, UDATPG_MATCH_HOUR_FIELD_LENGTH, status);
        pattern = replaceCycle(pattern, hc);
        format = std::make_unique<icu::SimpleDateFormat>(pattern, locale, status);
    } else {
        if (date_style > 3 || time_style > 3) return U_ILLEGAL_ARGUMENT_ERROR;
        icu::DateFormat::EStyle date = static_cast<icu::DateFormat::EStyle>(date_style);
        icu::DateFormat::EStyle time = static_cast<icu::DateFormat::EStyle>(time_style);
        std::unique_ptr<icu::DateFormat> made;
        if (date_style >= 0 && time_style >= 0) {
            made.reset(icu::DateFormat::createDateTimeInstance(date, time, locale));
        } else if (date_style >= 0) {
            made.reset(icu::DateFormat::createDateInstance(date, locale));
        } else {
            made.reset(icu::DateFormat::createTimeInstance(time, locale));
        }
        icu::SimpleDateFormat *styled = simple_format(made.get());
        if (styled == nullptr) return U_INTERNAL_PROGRAM_ERROR;
        styled->toPattern(pattern);
        if (time_style >= 0 && !hc.empty() && patternCycle(pattern) != hc) {
            icu::UnicodeString shape = icu::DateTimePatternGenerator::staticGetSkeleton(pattern, status);
            if (U_FAILURE(status)) return status;
            pattern = generator->getBestPattern(replaceSkeleton(shape, hc),
                                                UDATPG_MATCH_HOUR_FIELD_LENGTH, status);
            pattern = replaceCycle(pattern, hc);
            format = std::make_unique<icu::SimpleDateFormat>(pattern, locale, status);
        } else {
            made.release();
            format.reset(styled);
        }
    }
    if (U_FAILURE(status) || format == nullptr) {
        return U_FAILURE(status) ? status : U_INTERNAL_PROGRAM_ERROR;
    }
    format->adoptCalendar(calendar.release());
    format->toPattern(pattern);
    icu::UnicodeString shape = icu::DateTimePatternGenerator::staticGetSkeleton(pattern, status);
    if (U_FAILURE(status)) return status;
    std::string type = format->getCalendar()->getType();
    const char *unicode = uloc_toUnicodeLocaleType("calendar", type.c_str());
    std::unique_ptr<icu::NumberingSystem> numbering(icu::NumberingSystem::createInstance(locale, status));
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(pattern);
    out.text(unicode != nullptr ? unicode : type.c_str());
    out.text(numbering->getName());
    out.text(shape);
    status = out.release(answer);
    if (U_FAILURE(status)) return status;
    *handle = std::make_unique<Date>(Date{std::move(format), nullptr, locale, utf8(shape)}).release();
    return U_ZERO_ERROR;
}

/** `formatToParts`: the parts of the instant `ms`, flat as type, value. */
UErrorCode icu_date_format(const void *handle, double ms, IcuBytes *answer) {
    const Date *held = static_cast<const Date *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString text;
    icu::FieldPositionIterator positions;
    held->format->format(ms, text, &positions, status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    if (text.length() == 0) {
        return out.release(answer);
    }
    text = plain(text, false);
    std::vector<convex::Span> regions;
    regions.push_back({-1, 0, text.length()});
    icu::FieldPosition position;
    while (positions.next(position)) {
        regions.push_back({position.getField(), position.getBeginIndex(), position.getEndIndex()});
    }
    for (const convex::Span &part : convex::flatten(regions)) {
        out.text(part.field == -1 ? "literal" : kind(part.field));
        out.text(text.tempSubString(part.start, part.limit - part.start));
    }
    return out.release(answer);
}

/** `formatRangeToParts`: the parts of the range from `start` to `end`, flat as type, value,
 * source. */
UErrorCode icu_date_range(void *handle, double start, double end, IcuBytes *answer) {
    Date *held = static_cast<Date *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    if (held->interval == nullptr) {
        held->interval.reset(icu::DateIntervalFormat::createInstance(
            icu::UnicodeString::fromUTF8(held->skeleton), held->locale, status));
        if (U_FAILURE(status)) return status;
        held->interval->setTimeZone(held->format->getTimeZone());
    }
    std::unique_ptr<icu::Calendar> from(held->format->getCalendar()->clone());
    std::unique_ptr<icu::Calendar> to(held->format->getCalendar()->clone());
    from->setTime(start, status);
    to->setTime(end, status);
    if (U_FAILURE(status)) return status;
    icu::FormattedDateInterval formatted = held->interval->formatToValue(*from, *to, status);
    if (U_FAILURE(status)) return status;
    icu::UnicodeString text = formatted.toString(status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    if (text.length() == 0) {
        return out.release(answer);
    }
    text = plain(text, true);
    std::vector<convex::Span> regions;
    regions.push_back({-1, 0, text.length()});
    int32_t spans[2][2] = {{0, 0}, {0, 0}};
    icu::ConstrainedFieldPosition position;
    while (formatted.nextPosition(position, status)) {
        if (position.getCategory() == UFIELD_CATEGORY_DATE_INTERVAL_SPAN) {
            int32_t field = position.getField();
            if (field < 2) {
                spans[field][0] = position.getStart();
                spans[field][1] = position.getLimit();
            }
        } else if (position.getCategory() == UFIELD_CATEGORY_DATE) {
            regions.push_back({position.getField(), position.getStart(), position.getLimit()});
        }
    }
    if (U_FAILURE(status)) return status;
    for (const convex::Span &part : convex::flatten(regions)) {
        out.text(part.field == -1 ? "literal" : kind(part.field));
        out.text(text.tempSubString(part.start, part.limit - part.start));
        bool first = spans[0][0] <= part.start && part.limit <= spans[0][1] && spans[0][0] != spans[0][1];
        bool second = spans[1][0] <= part.start && part.limit <= spans[1][1] && spans[1][0] != spans[1][1];
        out.text(first ? "startRange" : second ? "endRange" : "shared");
    }
    return out.release(answer);
}

void icu_date_close(void *handle) { delete static_cast<Date *>(handle); }

U_CDECL_END
