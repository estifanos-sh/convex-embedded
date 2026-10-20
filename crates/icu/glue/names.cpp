// `Intl.DisplayNames` as V8 14.9 builds it on ICU4C (`src/objects/js-display-names.cc`).

#include <string.h>

#include <memory>
#include <string>

#include "glue.h"
#include "unicode/dtptngen.h"
#include "unicode/locdspnm.h"
#include "unicode/locid.h"
#include "unicode/ucurr.h"
#include "unicode/uloc.h"

namespace {

struct Names {
    std::unique_ptr<icu::LocaleDisplayNames> names;
    std::unique_ptr<icu::DateTimePatternGenerator> generator;
    icu::Locale locale;
};

enum Type { LANGUAGE, REGION, SCRIPT, CURRENCY, CALENDAR, FIELD };

}  // namespace

U_CDECL_BEGIN

/** The display names of the resolved `locale` and the options of `spec`: `style` 0 long, 1 short,
 * 2 narrow; `dialect=1` for dialect names; `substitute=1` to fall back to the code. */
UErrorCode icu_names_open(const char *tag, size_t tag_length, const char *text, size_t length,
                          void **handle) {
    UErrorCode status = U_ZERO_ERROR;
    convex::Spec spec(text, length);
    icu::Locale locale = icu::Locale::forLanguageTag(
        icu::StringPiece(tag, static_cast<int32_t>(tag_length)), status);
    if (U_FAILURE(status)) return status;
    UDisplayContext contexts[] = {
        spec.get("substitute") == "1" ? UDISPCTX_SUBSTITUTE : UDISPCTX_NO_SUBSTITUTE,
        spec.get("dialect") == "1" ? UDISPCTX_DIALECT_NAMES : UDISPCTX_STANDARD_NAMES,
        UDISPCTX_CAPITALIZATION_NONE,
        spec.number("style") == 0 ? UDISPCTX_LENGTH_FULL : UDISPCTX_LENGTH_SHORT,
    };
    std::unique_ptr<icu::LocaleDisplayNames> names(
        icu::LocaleDisplayNames::createInstance(locale, contexts, 4));
    if (names == nullptr) return U_MEMORY_ALLOCATION_ERROR;
    *handle = std::make_unique<Names>(Names{std::move(names), nullptr, locale}).release();
    return U_ZERO_ERROR;
}

/** `Of`: the name of `code` (a canonical language tag, region, script, currency, calendar or
 * date field), or none. */
UErrorCode icu_names_of(void *handle, int32_t type, const char *text, size_t length, int32_t style,
                        uint8_t substitute, IcuBytes *answer) {
    Names *held = static_cast<Names *>(handle);
    std::string name(text, length);
    const char *code = name.c_str();
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString result;
    convex::Out out;
    switch (type) {
        case LANGUAGE: {
            icu::Locale locale = icu::Locale::forLanguageTag(code, status);
            if (U_FAILURE(status)) return status;
            held->names->localeDisplayName(locale, result);
            break;
        }
        case REGION:
            held->names->regionDisplayName(code, result);
            break;
        case SCRIPT:
            held->names->scriptDisplayName(code, result);
            break;
        case CURRENCY: {
            icu::UnicodeString written(code, static_cast<int32_t>(name.size()), US_INV);
            icu::UnicodeString currency(written);
            currency.toUpper();
            UBool choice = false;
            int32_t length = 0;
            const UChar *name = ucurr_getName(currency.getTerminatedBuffer(),
                                              held->locale.getName(), UCURR_LONG_NAME, &choice,
                                              &length, &status);
            if (U_FAILURE(status)) return status;
            if (status == U_USING_DEFAULT_WARNING) {
                if (substitute != 0) result = written;
            } else {
                result = icu::UnicodeString(name, length);
            }
            break;
        }
        case CALENDAR: {
            const char *legacy = uloc_toLegacyType("calendar", code);
            held->names->keyValueDisplayName("calendar", legacy != nullptr ? legacy : code, result);
            break;
        }
        default: {
            if (held->generator == nullptr) {
                held->generator.reset(
                    icu::DateTimePatternGenerator::createInstance(held->locale, status));
                if (U_FAILURE(status)) return status;
            }
            static const char *const FIELDS[] = {"era",    "year",      "quarter",  "month",
                                                 "weekOfYear", "weekday", "day",    "dayPeriod",
                                                 "hour",   "minute",    "second",   "timeZoneName"};
            static const UDateTimePatternField IDS[] = {
                UDATPG_ERA_FIELD,    UDATPG_YEAR_FIELD,    UDATPG_QUARTER_FIELD,
                UDATPG_MONTH_FIELD,  UDATPG_WEEK_OF_YEAR_FIELD, UDATPG_WEEKDAY_FIELD,
                UDATPG_DAY_FIELD,    UDATPG_DAYPERIOD_FIELD, UDATPG_HOUR_FIELD,
                UDATPG_MINUTE_FIELD, UDATPG_SECOND_FIELD,  UDATPG_ZONE_FIELD};
            for (size_t at = 0; at < sizeof(FIELDS) / sizeof(FIELDS[0]); at++) {
                if (strcmp(FIELDS[at], code) == 0) {
                    result = held->generator->getFieldDisplayName(
                        IDS[at], style == 0   ? UDATPG_WIDE
                                 : style == 1 ? UDATPG_ABBREVIATED
                                              : UDATPG_NARROW);
                    break;
                }
            }
            break;
        }
    }
    if (!result.isBogus() && result.length() > 0) out.text(result);
    return out.release(answer);
}

void icu_names_close(void *handle) { delete static_cast<Names *>(handle); }

U_CDECL_END
