// Locales as V8 14.9 reads them from ICU (`src/objects/intl-objects.cc`): canonical language
// tags, each service's available locales, and the extension values ICU accepts. V8 builds a
// service's whole set of available locales at its first use, opening every locale's bundle to
// validate it; here one candidate's membership is decided by the same test over the locales that
// could produce it, so only their bundles are read.

#include <string.h>

#include <algorithm>
#include <memory>
#include <string>
#include <vector>

#include "glue.h"
#include "unicode/calendar.h"
#include "unicode/coll.h"
#include "unicode/currunit.h"
#include "unicode/dtptngen.h"
#include "unicode/measunit.h"
#include "unicode/timezone.h"
#include "unicode/ucurr.h"
#include "unicode/localebuilder.h"
#include "unicode/locid.h"
#include "unicode/numsys.h"
#include "unicode/plurrule.h"
#include "unicode/strenum.h"
#include "unicode/uenum.h"
#include "unicode/uloc.h"
#include "unicode/ures.h"
#include "unicode/ustring.h"
#include "unicode/udata.h"

namespace {

/** A service whose available locales V8 resolves against, as the shim names it (`intl/icu.ts`). */
enum Service { COLLATOR, NUMBER, DATE, PLURAL, LIST, SEGMENTER };

const std::pair<const char *, Service> SERVICES[] = {
    {"collator", COLLATOR}, {"number", NUMBER}, {"date", DATE},
    {"plural", PLURAL},     {"list", LIST},     {"segmenter", SEGMENTER},
};

using Enumeration = std::unique_ptr<UEnumeration, decltype(&uenum_close)>;

std::string tag(const icu::Locale &locale) {
    UErrorCode status = U_ZERO_ERROR;
    std::string out = locale.toLanguageTag<std::string>(status);
    return U_SUCCESS(status) ? out : std::string();
}

/** `ValidateResource`: the locale's own bundle (or its parent's, without country, then without
 * script) holds `key`. */
bool validates(const icu::Locale &locale, const char *path, const char *key) {
    bool result = false;
    UErrorCode status = U_ZERO_ERROR;
    UResourceBundle *bundle = ures_open(path, locale.getName(), &status);
    if (bundle != nullptr && status == U_ZERO_ERROR) {
        if (key == nullptr) {
            result = true;
        } else {
            UResourceBundle *found = ures_getByKey(bundle, key, nullptr, &status);
            result = found != nullptr && status == U_ZERO_ERROR;
            ures_close(found);
        }
    }
    ures_close(bundle);
    if (!result) {
        if (locale.getCountry()[0] != '\0' && locale.getScript()[0] != '\0') {
            std::string without(locale.getLanguage());
            without.append("-").append(locale.getScript());
            return validates(icu::Locale(without.c_str()), path, key);
        }
        if (locale.getCountry()[0] != '\0' || locale.getScript()[0] != '\0') {
            return validates(icu::Locale(locale.getLanguage()), path, key);
        }
    }
    return result;
}

/** `RemoveLocaleScriptTag`: `xx-Yyyy-ZZ` as `xx-ZZ`, or "" for a locale without a script. */
std::string shortened(const std::string &name) {
    icu::Locale locale = icu::Locale::createCanonical(name.c_str());
    const char *script = locale.getScript();
    if (script == nullptr || script[0] == '\0') return std::string();
    std::string out = icu::Locale(locale.getLanguage(), locale.getCountry()).getName();
    std::replace(out.begin(), out.end(), '_', '-');
    return out;
}

/** The locales ICU lists for a service, written as V8 writes them before it builds its set. */
std::vector<std::string> listed(Service service) {
    std::vector<std::string> out;
    UErrorCode status = U_ZERO_ERROR;
    if (service == COLLATOR) {
        int32_t count = 0;
        const icu::Locale *locales = icu::Collator::getAvailableLocales(count);
        for (int32_t at = 0; at < count; at++) out.push_back(tag(locales[at]));
        return out;
    }
    if (service == PLURAL) {
        std::unique_ptr<icu::StringEnumeration> locales(icu::PluralRules::getAvailableLocales(status));
        int32_t length = 0;
        const char *locale = nullptr;
        while (U_SUCCESS(status) && (locale = locales->next(&length, status)) != nullptr) {
            std::string name(locale);
            if (length > 3) std::replace(name.begin(), name.end(), '_', '-');
            out.push_back(name);
        }
        return out;
    }
    Enumeration locales(uloc_openAvailableByType(ULOC_AVAILABLE_WITH_LEGACY_ALIASES, &status),
                        uenum_close);
    const char *locale = nullptr;
    while (U_SUCCESS(status) && (locale = uenum_next(locales.get(), nullptr, &status)) != nullptr) {
        std::string name(locale);
        std::replace(name.begin(), name.end(), '_', '-');
        if (name == "en-US-POSIX") name = "en-US-u-va-posix";
        out.push_back(name);
    }
    return out;
}

/** Whether `BuildLocaleSet` keeps a listed locale for a service. */
bool kept(Service service, const std::string &name) {
    const char *path = nullptr;
    const char *key = nullptr;
    switch (service) {
        case COLLATOR:
            path = U_ICUDATA_NAME U_TREE_SEPARATOR_STRING "coll";
            break;
        case NUMBER:
            key = "NumberElements";
            break;
        case DATE:
            key = "calendar";
            break;
        case LIST:
            key = "listPattern";
            break;
        default:
            return true;
    }
    if (validates(icu::Locale(name.c_str()), path, key)) return true;
    return name == "nb" && validates(icu::Locale("no"), path, key);
}


/** The Unicode extension type of a keyword value ICU lists, or the value itself. */
std::string type_of(const char *key, const char *value) {
    const char *converted = uloc_toUnicodeLocaleType(key, value);
    return converted != nullptr ? converted : value;
}

void list(icu::StringEnumeration *values, const char *key, bool collation, std::vector<std::string> &out) {
    UErrorCode status = U_ZERO_ERROR;
    if (values == nullptr) return;
    const char *value = nullptr;
    while (U_SUCCESS(status) && (value = values->next(nullptr, status)) != nullptr) {
        std::string type = type_of(key, value);
        if (collation && (type == "standard" || type == "search")) continue;
        out.push_back(type);
    }
}

void flat(std::vector<std::string> values, bool sorted, convex::Out &out) {
    if (sorted) std::sort(values.begin(), values.end());
    for (const std::string &value : values) out.text(value);
}

/** `AddIfAvailable`: whether the English name of a currency differs from its code. */
bool named(const char *code) {
    icu::UnicodeString currency(code, -1, US_INV);
    UErrorCode status = U_ZERO_ERROR;
    int32_t length = 0;
    const UChar *name = ucurr_getName(currency.getTerminatedBuffer(), "en", UCURR_LONG_NAME, nullptr,
                                      &length, &status);
    return U_SUCCESS(status) && u_strcmp(name, currency.getTerminatedBuffer()) != 0;
}

const char *const UNITS[] = {
    "acre", "bit", "byte", "celsius", "centimeter", "day", "degree", "fahrenheit", "fluid-ounce",
    "foot", "gallon", "gigabit", "gigabyte", "gram", "hectare", "hour", "inch", "kilobit",
    "kilobyte", "kilogram", "kilometer", "liter", "megabit", "megabyte", "meter", "microsecond",
    "mile", "mile-scandinavian", "milliliter", "millimeter", "millisecond", "minute", "month",
    "nanosecond", "ounce", "percent", "petabyte", "pound", "second", "stone", "terabit",
    "terabyte", "week", "yard", "year",
};

}  // namespace

U_CDECL_BEGIN

/** `ValidateAndCanonicalizeUnicodeLocaleId` past its structural check and its fast path: the
 * canonical tag of a lower-cased, structurally valid one, or "" where V8 throws. */
UErrorCode icu_canonical(const char *text, IcuBytes *answer) {
    std::string lower(text);
    std::transform(lower.begin(), lower.end(), lower.begin(),
                   [](char c) { return c >= 'A' && c <= 'Z' ? static_cast<char>(c - 'A' + 'a') : c; });
    convex::Out out;
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(lower, status);
    if (U_SUCCESS(status) && !locale.isBogus()) {
        locale = icu::LocaleBuilder().setLocale(locale).build(status);
        locale.canonicalize(status);
    }
    if (U_SUCCESS(status) && !locale.isBogus()) {
        std::string canonical = locale.toLanguageTag<std::string>(status);
        out.text(U_SUCCESS(status) ? canonical : std::string());
    } else {
        out.text("");
    }
    return out.release(answer);
}

/** Whether `candidate` is in the available locales V8 builds for the service named `name`. */
int32_t icu_available(const char *name, const char *candidate) {
    std::optional<Service> found = convex::find(name, SERVICES);
    if (!found) return 0;
    Service service = *found;
    std::string wanted(candidate);
    for (const std::string &listedName : listed(service)) {
        if ((listedName == wanted || shortened(listedName) == wanted) && kept(service, listedName)) {
            return 1;
        }
    }
    return 0;
}

/** Whether ICU accepts `value` for the Unicode extension `key` of the locale `base`
 * (`IsValidNumberingSystem`, `IsValidCalendar`, `IsValidCollation`). */
int32_t icu_valid(const char *key, const char *value, const char *base) {
    UErrorCode status = U_ZERO_ERROR;
    if (strcmp(key, "nu") == 0) {
        if (strcmp(value, "native") == 0 || strcmp(value, "traditio") == 0 ||
            strcmp(value, "finance") == 0) {
            return 0;
        }
        std::unique_ptr<icu::NumberingSystem> system(icu::NumberingSystem::createInstanceByName(value, status));
        return U_SUCCESS(status) && system != nullptr && !system->isAlgorithmic() ? 1 : 0;
    }
    std::vector<std::string> values;
    if (strcmp(key, "ca") == 0) {
        std::unique_ptr<icu::StringEnumeration> found(
            icu::Calendar::getKeywordValuesForLocale("ca", icu::Locale::getRoot(), false, status));
        if (U_FAILURE(status)) return 0;
        list(found.get(), "calendar", false, values);
    } else if (strcmp(key, "co") == 0) {
        if (strcmp(value, "standard") == 0 || strcmp(value, "search") == 0) return 0;
        icu::Locale locale = icu::Locale::forLanguageTag(base, status);
        if (U_FAILURE(status)) return 0;
        std::unique_ptr<icu::StringEnumeration> found(
            icu::Collator::getKeywordValuesForLocale("co", locale, false, status));
        if (U_FAILURE(status)) return 0;
        list(found.get(), "collation", false, values);
    } else {
        return 0;
    }
    return std::find(values.begin(), values.end(), value) != values.end() ? 1 : 0;
}

/** `Maximize` and `Minimize`: the likely subtags added to a tag or removed from it. */
UErrorCode icu_likely(const char *text, int32_t minimize, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(text, status);
    if (U_FAILURE(status)) return status;
    if (minimize != 0) {
        locale.minimizeSubtags(status);
    } else {
        locale.addLikelySubtags(status);
    }
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(tag(locale));
    return out.release(answer);
}

/** The calendars (kind 0) or collations (kind 1) in common use where a locale is. */
UErrorCode icu_keywords(int32_t kind, const char *text, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(text, status);
    if (U_FAILURE(status)) return status;
    std::vector<std::string> values;
    if (kind == 0) {
        std::unique_ptr<icu::StringEnumeration> found(
            icu::Calendar::getKeywordValuesForLocale("ca", locale, true, status));
        if (U_FAILURE(status)) return status;
        list(found.get(), "calendar", false, values);
    } else {
        std::unique_ptr<icu::StringEnumeration> found(
            icu::Collator::getKeywordValuesForLocale("co", locale, true, status));
        if (U_FAILURE(status)) return status;
        list(found.get(), "collation", true, values);
    }
    convex::Out out;
    flat(values, false, out);
    return out.release(answer);
}

/** The numbering system a locale writes in. */
UErrorCode icu_numbering(const char *text, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(text, status);
    if (U_FAILURE(status)) return status;
    std::unique_ptr<icu::NumberingSystem> system(icu::NumberingSystem::createInstance(locale, status));
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(system->getName());
    return out.release(answer);
}

/** The canonical time zones of a region. */
UErrorCode icu_zones(const char *region, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    std::unique_ptr<icu::StringEnumeration> found(
        icu::TimeZone::createTimeZoneIDEnumeration(UCAL_ZONE_TYPE_CANONICAL_LOCATION, region, nullptr, status));
    if (U_FAILURE(status)) return status;
    std::vector<std::string> values;
    int32_t length = 0;
    const char *id = nullptr;
    while (U_SUCCESS(status) && found != nullptr && (id = found->next(&length, status)) != nullptr) {
        values.push_back(id);
    }
    if (U_FAILURE(status)) return status;
    convex::Out out;
    flat(values, true, out);
    return out.release(answer);
}

/** Whether a locale is written right to left. */
int32_t icu_direction(const char *text) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(text, status);
    return U_SUCCESS(status) && locale.isRightToLeft() ? 1 : 0;
}

/** A locale's first day of the week, then its weekend days, `1` Monday to `7` Sunday. */
UErrorCode icu_week(const char *text, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(text, status);
    if (U_FAILURE(status)) return status;
    std::unique_ptr<icu::Calendar> calendar(icu::Calendar::createInstance(locale, status));
    if (U_FAILURE(status)) return status;
    auto weekday = [](int32_t day) { return day == UCAL_SUNDAY ? 7 : day - 1; };
    convex::Out out;
    out.number(weekday(calendar->getFirstDayOfWeek()));
    static const int32_t DAYS[] = {UCAL_MONDAY, UCAL_TUESDAY, UCAL_WEDNESDAY, UCAL_THURSDAY,
                                   UCAL_FRIDAY, UCAL_SATURDAY, UCAL_SUNDAY};
    for (int32_t day : DAYS) {
        UCalendarWeekdayType type =
            calendar->getDayOfWeekType(static_cast<UCalendarDaysOfWeek>(day), status);
        if (U_FAILURE(status)) return status;
        if (type != UCAL_WEEKDAY) out.number(weekday(day));
    }
    return out.release(answer);
}

/** `Intl.supportedValuesOf(key)`: kind 0 calendar, 1 collation, 2 currency, 3 numberingSystem,
 * 4 timeZone, 5 unit. */
UErrorCode icu_values(int32_t kind, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    std::vector<std::string> values;
    switch (kind) {
        case 0: {
            std::unique_ptr<icu::StringEnumeration> found(
                icu::Calendar::getKeywordValuesForLocale("ca", icu::Locale::getRoot(), false, status));
            if (U_FAILURE(status)) return status;
            list(found.get(), "calendar", false, values);
            break;
        }
        case 1: {
            std::unique_ptr<icu::StringEnumeration> found(
                icu::Collator::getKeywordValues("collation", status));
            if (U_FAILURE(status)) return status;
            list(found.get(), "collation", true, values);
            break;
        }
        case 2: {
            Enumeration found(ucurr_openISOCurrencies(UCURR_COMMON | UCURR_NON_DEPRECATED, &status),
                              uenum_close);
            const char *code = nullptr;
            while (U_SUCCESS(status) && (code = uenum_next(found.get(), nullptr, &status)) != nullptr) {
                if (strcmp(code, "VEF") != 0 && named(code)) values.push_back(code);
            }
            for (const char *code : {"SVC", "XDR", "XSU", "ZWL"}) {
                if (named(code)) values.push_back(code);
            }
            break;
        }
        case 3: {
            std::unique_ptr<icu::StringEnumeration> found(icu::NumberingSystem::getAvailableNames(status));
            if (U_FAILURE(status)) return status;
            const char *name = nullptr;
            while (U_SUCCESS(status) && (name = found->next(nullptr, status)) != nullptr) {
                std::unique_ptr<icu::NumberingSystem> system(
                    icu::NumberingSystem::createInstanceByName(name, status));
                if (U_SUCCESS(status) && system != nullptr && !system->isAlgorithmic()) {
                    values.push_back(name);
                }
                status = U_ZERO_ERROR;
            }
            break;
        }
        case 4: {
            std::unique_ptr<icu::StringEnumeration> found(icu::TimeZone::createTimeZoneIDEnumeration(
                UCAL_ZONE_TYPE_CANONICAL_LOCATION, nullptr, nullptr, status));
            if (U_FAILURE(status)) return status;
            const char *id = nullptr;
            while (U_SUCCESS(status) && (id = found->next(nullptr, status)) != nullptr) {
                values.push_back(id);
            }
            break;
        }
        default:
            for (const char *unit : UNITS) values.push_back(unit);
            break;
    }
    if (U_FAILURE(status)) return status;
    convex::Out out;
    flat(values, true, out);
    return out.release(answer);
}

U_CDECL_END
