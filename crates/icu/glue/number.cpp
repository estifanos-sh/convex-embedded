// `Intl.NumberFormat` and `Intl.PluralRules` as V8 14.9 builds them on ICU4C
// (`src/objects/js-number-format.cc`, `js-plural-rules.cc`): the same formatter settings, the same
// parts flattened from ICU's field positions, the same range formatter.

#include <math.h>
#include <string.h>

#include <algorithm>
#include <memory>
#include <vector>

#include "glue.h"
#include "unicode/formattedvalue.h"
#include "unicode/fmtable.h"
#include "unicode/locid.h"
#include "unicode/measunit.h"
#include "unicode/numberformatter.h"
#include "unicode/numberrangeformatter.h"
#include "unicode/numsys.h"
#include "unicode/plurrule.h"
#include "unicode/ucurr.h"

namespace number = icu::number;

U_CDECL_BEGIN

typedef struct {
    int32_t min_integer;
    int32_t min_fraction;
    int32_t max_fraction;
    int32_t min_significant;
    int32_t max_significant;
    int32_t increment;
    uint8_t rounding;
    uint8_t mode;
    uint8_t strip;
} IcuDigits;

typedef struct {
    IcuDigits digits;
    uint8_t style;
    uint8_t currency_display;
    uint8_t currency_sign;
    uint8_t unit_display;
    uint8_t notation;
    uint8_t compact_display;
    uint8_t grouping;
    uint8_t sign;
    char currency[4];
    char unit[64];
} IcuNumberOptions;

U_CDECL_END

namespace {

enum Style { DECIMAL, PERCENT, CURRENCY, UNIT };
enum Rounding { FRACTION, SIGNIFICANT, MORE, LESS };
enum Grouping { GROUPING_AUTO, GROUPING_OFF, GROUPING_MIN2, GROUPING_ALWAYS };

const UNumberFormatRoundingMode MODES[] = {
    UNUM_ROUND_CEILING,      UNUM_ROUND_FLOOR,      UNUM_ROUND_UP,
    UNUM_ROUND_DOWN,         UNUM_ROUND_HALF_CEILING, UNUM_ROUND_HALF_FLOOR,
    UNUM_ROUND_HALFUP,       UNUM_ROUND_HALFDOWN,   UNUM_ROUND_HALFEVEN,
};

number::Notation notation(uint8_t notation, uint8_t compact) {
    switch (notation) {
        case 1:
            return number::Notation::scientific();
        case 2:
            return number::Notation::engineering();
        case 3:
            return compact == 0 ? number::Notation::compactShort() : number::Notation::compactLong();
        default:
            return number::Notation::simple();
    }
}

number::UnlocalizedNumberFormatter digits(const number::UnlocalizedNumberFormatter &settings,
                                          const IcuDigits &digits) {
    number::UnlocalizedNumberFormatter result =
        settings.roundingMode(MODES[digits.mode < 9 ? digits.mode : 6]);
    if (digits.min_integer > 1) {
        result = result.integerWidth(number::IntegerWidth::zeroFillTo(digits.min_integer));
    }
    number::Precision precision = number::Precision::unlimited();
    switch (digits.rounding) {
        case SIGNIFICANT:
            precision = number::Precision::minMaxSignificantDigits(digits.min_significant,
                                                                   digits.max_significant);
            break;
        case FRACTION:
            precision = number::Precision::minMaxFraction(digits.min_fraction, digits.max_fraction);
            break;
        default:
            precision =
                number::Precision::minMaxFraction(digits.min_fraction, digits.max_fraction)
                    .withSignificantDigits(digits.min_significant, digits.max_significant,
                                           digits.rounding == MORE ? UNUM_ROUNDING_PRIORITY_RELAXED
                                                                   : UNUM_ROUNDING_PRIORITY_STRICT);
            break;
    }
    if (digits.increment != 1) {
        precision = number::Precision::incrementExact(digits.increment, -digits.max_fraction)
                        .withMinFraction(digits.min_fraction);
    }
    if (digits.strip != 0) {
        precision = precision.trailingZeroDisplay(UNUM_TRAILING_ZERO_HIDE_IF_WHOLE);
    }
    return result.precision(precision);
}

UNumberSignDisplay sign(uint8_t sign, bool accounting) {
    switch (sign) {
        case 1:
            return UNUM_SIGN_NEVER;
        case 2:
            return accounting ? UNUM_SIGN_ACCOUNTING_ALWAYS : UNUM_SIGN_ALWAYS;
        case 3:
            return accounting ? UNUM_SIGN_ACCOUNTING_EXCEPT_ZERO : UNUM_SIGN_EXCEPT_ZERO;
        case 4:
            return accounting ? UNUM_SIGN_ACCOUNTING_NEGATIVE : UNUM_SIGN_NEGATIVE;
        default:
            return accounting ? UNUM_SIGN_ACCOUNTING : UNUM_SIGN_AUTO;
    }
}

/** A sanctioned simple unit's `MeasureUnit`, or the empty unit (`IsSanctionedUnitIdentifier`). */
icu::MeasureUnit sanctioned(const std::string &unit) {
    static const char *const SANCTIONED[] = {
        "acre",       "bit",        "byte",      "celsius",     "centimeter",  "day",
        "degree",     "fahrenheit", "fluid-ounce", "foot",      "gallon",      "gigabit",
        "gigabyte",   "gram",       "hectare",   "hour",        "inch",        "kilobit",
        "kilobyte",   "kilogram",   "kilometer", "liter",       "megabit",     "megabyte",
        "meter",      "microsecond", "mile",     "mile-scandinavian", "milliliter", "millimeter",
        "millisecond", "minute",    "month",     "nanosecond",  "ounce",       "percent",
        "petabyte",   "pound",      "second",    "stone",       "terabit",     "terabyte",
        "week",       "yard",       "year",
    };
    bool known = false;
    for (const char *name : SANCTIONED) {
        known = known || unit == name;
    }
    if (!known) {
        return icu::MeasureUnit();
    }
    UErrorCode status = U_ZERO_ERROR;
    int32_t total = icu::MeasureUnit::getAvailable(nullptr, 0, status);
    status = U_ZERO_ERROR;
    std::vector<icu::MeasureUnit> units(total);
    total = icu::MeasureUnit::getAvailable(units.data(), total, status);
    for (int32_t at = 0; U_SUCCESS(status) && at < total; at++) {
        if (unit == units[at].getSubtype() && strcmp("none", units[at].getType()) != 0) {
            return units[at];
        }
    }
    return icu::MeasureUnit();
}

std::string numbering(const icu::Locale &locale) {
    UErrorCode status = U_ZERO_ERROR;
    std::unique_ptr<icu::NumberingSystem> system(icu::NumberingSystem::createInstance(locale, status));
    if (U_SUCCESS(status) && !system->isAlgorithmic()) {
        return system->getName();
    }
    return "latn";
}

struct Number {
    number::LocalizedNumberFormatter formatter;
    std::string locale;
    bool unit;
    std::unique_ptr<number::LocalizedNumberRangeFormatter> range;
};

struct Plural {
    number::LocalizedNumberFormatter formatter;
    std::unique_ptr<icu::PluralRules> rules;
    std::string locale;
    std::unique_ptr<number::LocalizedNumberRangeFormatter> range;
};

struct Span {
    int32_t field;
    int32_t start;
    int32_t limit;
};

bool before(const Span &a, const Span &b) {
    if (a.start != b.start) return a.start < b.start;
    if (a.limit != b.limit) return a.limit > b.limit;
    return a.field < b.field;
}

/** `FlattenRegionsToParts`: nested field spans as the run of innermost fields they cover. */
std::vector<Span> flatten(std::vector<Span> &regions) {
    std::sort(regions.begin(), regions.end(), before);
    std::vector<size_t> stack;
    stack.push_back(0);
    Span top = regions.at(0);
    size_t next = 1;
    int32_t size = top.limit;
    std::vector<Span> out;
    int32_t climber = 0;
    while (climber < size) {
        int32_t begin = next < regions.size() ? regions.at(next).start : size;
        if (climber < begin) {
            while (top.limit < begin) {
                if (climber < top.limit) {
                    out.push_back({top.field, climber, top.limit});
                    climber = top.limit;
                }
                stack.pop_back();
                top = regions.at(stack.back());
            }
            if (climber < begin) {
                out.push_back({top.field, climber, begin});
                climber = begin;
            }
        }
        if (next < regions.size()) {
            stack.push_back(next++);
            top = regions.at(stack.back());
        }
    }
    return out;
}

const char *type(const Span &part, const icu::UnicodeString &text, bool nan) {
    switch (static_cast<UNumberFormatFields>(part.field)) {
        case UNUM_INTEGER_FIELD:
            if (nan) return "nan";
            if (text.charAt(part.start) == 0x221E ||
                (part.limit - part.start == 3 && text.tempSubString(part.start, 3) == icu::UnicodeString(u"INF"))) {
                return "infinity";
            }
            return "integer";
        case UNUM_FRACTION_FIELD:
            return "fraction";
        case UNUM_DECIMAL_SEPARATOR_FIELD:
            return "decimal";
        case UNUM_GROUPING_SEPARATOR_FIELD:
            return "group";
        case UNUM_CURRENCY_FIELD:
            return "currency";
        case UNUM_PERCENT_FIELD:
            return "percentSign";
        case UNUM_SIGN_FIELD:
            return text.charAt(part.start) == '+' ? "plusSign" : "minusSign";
        case UNUM_EXPONENT_SYMBOL_FIELD:
            return "exponentSeparator";
        case UNUM_EXPONENT_SIGN_FIELD:
            return "exponentMinusSign";
        case UNUM_EXPONENT_FIELD:
            return "exponentInteger";
        case UNUM_COMPACT_FIELD:
            return "compact";
        case UNUM_MEASURE_UNIT_FIELD:
            return "unit";
        case UNUM_APPROXIMATELY_SIGN_FIELD:
            return "approximatelySign";
        default:
            return "literal";
    }
}

/** `ConstructParts`: each part's type and text, and its source when `sources`. */
UErrorCode parts(const icu::FormattedValue &formatted, bool unit, bool nan, bool sources,
                 convex::Out &out) {
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString text = formatted.toString(status);
    if (U_FAILURE(status)) return status;
    if (text.length() == 0) return U_ZERO_ERROR;
    std::vector<Span> regions;
    regions.push_back({-1, 0, text.length()});
    int32_t start[2] = {0, 0};
    int32_t limit[2] = {0, 0};
    icu::ConstrainedFieldPosition position;
    while (formatted.nextPosition(position, status)) {
        if (position.getCategory() == UFIELD_CATEGORY_NUMBER_RANGE_SPAN) {
            int32_t field = position.getField();
            if (field < 2) {
                start[field] = position.getStart();
                limit[field] = position.getLimit();
            }
        } else {
            regions.push_back({position.getField(), position.getStart(), position.getLimit()});
        }
    }
    if (U_FAILURE(status)) return status;
    auto contains = [&](int field, const Span &part) {
        return start[field] <= part.start && part.start <= limit[field] &&
               start[field] <= part.limit && part.limit <= limit[field];
    };
    for (const Span &part : flatten(regions)) {
        const char *kind = "literal";
        if (part.field != -1) {
            kind = unit && part.field == UNUM_PERCENT_FIELD ? "unit" : type(part, text, nan);
        }
        out.text(kind);
        out.text(text.tempSubString(part.start, part.limit - part.start));
        if (sources) {
            out.text(contains(0, part) ? "startRange" : contains(1, part) ? "endRange" : "shared");
        }
    }
    return U_ZERO_ERROR;
}

/** A number of the shim's: a double, or an exact decimal string when `decimal` is set. */
number::FormattedNumber format(const number::LocalizedNumberFormatter &formatter, double value,
                               const char *decimal, size_t length, UErrorCode &status) {
    if (decimal != nullptr) {
        return formatter.formatDecimal(icu::StringPiece(decimal, static_cast<int32_t>(length)),
                                       status);
    }
    return formatter.formatDouble(value, status);
}

icu::Formattable formattable(double value, const char *decimal, size_t length,
                             UErrorCode &status) {
    if (decimal != nullptr) {
        return icu::Formattable(icu::StringPiece(decimal, static_cast<int32_t>(length)), status);
    }
    return icu::Formattable(value);
}

/** `GetRangeFormatter`: the formatter's settings through its skeleton, in the resolved locale. */
UErrorCode ranged(const number::LocalizedNumberFormatter &formatter, const std::string &locale,
                  std::unique_ptr<number::LocalizedNumberRangeFormatter> &range) {
    if (range != nullptr) return U_ZERO_ERROR;
    UErrorCode status = U_ZERO_ERROR;
    UParseError error;
    number::LocalizedNumberRangeFormatter made =
        number::UnlocalizedNumberRangeFormatter()
            .numberFormatterBoth(
                number::NumberFormatter::forSkeleton(formatter.toSkeleton(status), error, status))
            .locale(icu::Locale::forLanguageTag(locale, status));
    if (U_FAILURE(status)) return status;
    range = std::make_unique<number::LocalizedNumberRangeFormatter>(std::move(made));
    return U_ZERO_ERROR;
}

}  // namespace

U_CDECL_BEGIN

/** A number formatter for the resolved `locale`, its numbering system `system` (or ""), and
 * `options`; answers its numbering system. */
UErrorCode icu_number_open(const char *locale, const char *system, const IcuNumberOptions *options,
                           void **handle, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale resolved = icu::Locale::forLanguageTag(locale, status);
    if (U_FAILURE(status)) return status;
    if (system[0] != '\0') {
        resolved.setUnicodeKeywordValue("nu", system, status);
        if (U_FAILURE(status)) return status;
    }
    std::string nu = numbering(resolved);
    number::UnlocalizedNumberFormatter settings =
        number::UnlocalizedNumberFormatter().roundingMode(UNUM_ROUND_HALFUP);
    if (!nu.empty() && nu != "latn") {
        settings = settings.adoptSymbols(icu::NumberingSystem::createInstanceByName(nu.c_str(), status));
        if (U_FAILURE(status)) return status;
    }
    bool accounting = options->currency_sign == 1;
    if (options->style == CURRENCY) {
        icu::UnicodeString code(options->currency, -1, US_INV);
        settings = settings.unit(icu::CurrencyUnit(code.getTerminatedBuffer(), status));
        if (U_FAILURE(status)) return status;
        static const UNumberUnitWidth WIDTHS[] = {UNUM_UNIT_WIDTH_SHORT, UNUM_UNIT_WIDTH_ISO_CODE,
                                                  UNUM_UNIT_WIDTH_FULL_NAME, UNUM_UNIT_WIDTH_NARROW};
        if (options->currency_display != 0 && options->currency_display < 4) {
            settings = settings.unitWidth(WIDTHS[options->currency_display]);
        }
    }
    if (options->style == UNIT) {
        std::string unit(options->unit);
        std::string numerator = unit;
        std::string denominator;
        size_t per = unit.find("-per-");
        if (per != std::string::npos) {
            numerator = unit.substr(0, per);
            denominator = unit.substr(per + 5);
        }
        icu::MeasureUnit none;
        icu::MeasureUnit first = sanctioned(numerator);
        if (first != none) settings = settings.unit(first);
        if (!denominator.empty()) {
            icu::MeasureUnit second = sanctioned(denominator);
            if (second != none) settings = settings.perUnit(second);
        }
        static const UNumberUnitWidth WIDTHS[] = {UNUM_UNIT_WIDTH_SHORT, UNUM_UNIT_WIDTH_NARROW,
                                                  UNUM_UNIT_WIDTH_FULL_NAME};
        if (options->unit_display != 0 && options->unit_display < 3) {
            settings = settings.unitWidth(WIDTHS[options->unit_display]);
        }
    }
    if (options->style == PERCENT) {
        settings = settings.unit(icu::MeasureUnit::getPercent()).scale(number::Scale::powerOfTen(2));
    }
    settings = digits(settings, options->digits);
    if (options->notation != 0) {
        settings = settings.notation(notation(options->notation, options->compact_display));
    }
    static const UNumberGroupingStrategy GROUPINGS[] = {UNUM_GROUPING_AUTO, UNUM_GROUPING_OFF,
                                                         UNUM_GROUPING_MIN2,
                                                         UNUM_GROUPING_ON_ALIGNED};
    if (options->grouping != GROUPING_AUTO && options->grouping < 4) {
        settings = settings.grouping(GROUPINGS[options->grouping]);
    }
    if (options->sign != 0 || accounting) {
        settings = settings.sign(sign(options->sign, accounting));
    }
    Number *made = new Number{settings.locale(resolved), locale, options->style == UNIT, nullptr};
    *handle = made;
    convex::Out out;
    out.text(nu);
    out.release(answer);
    return U_ZERO_ERROR;
}

UErrorCode icu_number_format(const void *handle, double value, const char *decimal, size_t length,
                             IcuBytes *answer) {
    const Number *held = static_cast<const Number *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    number::FormattedNumber formatted = format(held->formatter, value, decimal, length, status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    status = parts(formatted, held->unit, decimal == nullptr && isnan(value), false, out);
    if (U_FAILURE(status)) return status;
    out.release(answer);
    return U_ZERO_ERROR;
}

UErrorCode icu_number_range(void *handle, double start, const char *start_decimal,
                            size_t start_length, double end, const char *end_decimal,
                            size_t end_length, IcuBytes *answer) {
    Number *held = static_cast<Number *>(handle);
    UErrorCode status = ranged(held->formatter, held->locale, held->range);
    if (U_FAILURE(status)) return status;
    icu::Formattable x = formattable(start, start_decimal, start_length, status);
    icu::Formattable y = formattable(end, end_decimal, end_length, status);
    if (U_FAILURE(status)) return status;
    number::FormattedNumberRange formatted = held->range->formatFormattableRange(x, y, status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    status = parts(formatted, held->unit, false, true, out);
    if (U_FAILURE(status)) return status;
    out.release(answer);
    return U_ZERO_ERROR;
}

void icu_number_close(void *handle) { delete static_cast<Number *>(handle); }

/** ISO 4217's fraction digits for an upper-case currency code, or 2 (`CurrencyDigits`). */
int32_t icu_currency_digits(const char *code) {
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString currency(code, -1, US_INV);
    int32_t digits = ucurr_getDefaultFractionDigits(currency.getTerminatedBuffer(), &status);
    return U_SUCCESS(status) ? digits : 2;
}

/** Plural rules for `locale`, cardinal or `ordinal`, rounding as `options` says; answers its
 * categories in V8's order. */
UErrorCode icu_plural_open(const char *locale, uint8_t ordinal, const IcuNumberOptions *options,
                           void **handle, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale resolved = icu::Locale::forLanguageTag(locale, status);
    if (U_FAILURE(status)) return status;
    UPluralType kind = ordinal != 0 ? UPLURAL_TYPE_ORDINAL : UPLURAL_TYPE_CARDINAL;
    std::unique_ptr<icu::PluralRules> rules(icu::PluralRules::forLocale(resolved, kind, status));
    if (U_FAILURE(status) || rules == nullptr) {
        status = U_ZERO_ERROR;
        resolved = icu::Locale(resolved.getBaseName());
        rules.reset(icu::PluralRules::forLocale(resolved, kind, status));
        if (U_FAILURE(status) || rules == nullptr) return U_FAILURE(status) ? status : U_INTERNAL_PROGRAM_ERROR;
    }
    number::UnlocalizedNumberFormatter settings =
        number::UnlocalizedNumberFormatter().roundingMode(UNUM_ROUND_HALFUP);
    if (options->notation != 0) {
        settings = settings.notation(notation(options->notation, options->compact_display));
    }
    settings = digits(settings, options->digits);
    std::unique_ptr<icu::StringEnumeration> keywords(rules->getKeywords(status));
    if (U_FAILURE(status)) return status;
    int32_t count = keywords->count(status);
    convex::Out out;
    static const char *const CATEGORIES[] = {"zero", "one", "two", "few", "many", "other"};
    for (const char *category : CATEGORIES) {
        keywords->reset(status);
        for (int32_t at = 0; U_SUCCESS(status) && at < count; at++) {
            const char *found = keywords->next(nullptr, status);
            if (found != nullptr && strcmp(found, category) == 0) {
                out.text(category);
            }
        }
    }
    if (U_FAILURE(status)) return status;
    Plural *made = new Plural{settings.locale(resolved), std::move(rules), locale, nullptr};
    *handle = made;
    out.release(answer);
    return U_ZERO_ERROR;
}

UErrorCode icu_plural_select(const void *handle, double value, IcuBytes *answer) {
    const Plural *held = static_cast<const Plural *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    number::FormattedNumber formatted = held->formatter.formatDouble(value, status);
    if (U_FAILURE(status)) return status;
    icu::UnicodeString category = held->rules->select(formatted, status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(category);
    out.release(answer);
    return U_ZERO_ERROR;
}

UErrorCode icu_plural_range(void *handle, double start, double end, IcuBytes *answer) {
    Plural *held = static_cast<Plural *>(handle);
    UErrorCode status = ranged(held->formatter, held->locale, held->range);
    if (U_FAILURE(status)) return status;
    number::FormattedNumberRange formatted =
        held->range->formatFormattableRange(icu::Formattable(start), icu::Formattable(end), status);
    if (U_FAILURE(status)) return status;
    icu::UnicodeString category = held->rules->select(formatted, status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(category);
    out.release(answer);
    return U_ZERO_ERROR;
}

void icu_plural_close(void *handle) { delete static_cast<Plural *>(handle); }

U_CDECL_END
