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

namespace {

/** Whether V8 sets a notation: any but the standard one. */
bool notable(const convex::Spec &spec) {
    std::string_view notation = spec.get("notation");
    return !notation.empty() && notation != "standard";
}

number::Notation notation(const convex::Spec &spec) {
    std::string_view notation = spec.get("notation");
    if (notation == "scientific") return number::Notation::scientific();
    if (notation == "engineering") return number::Notation::engineering();
    if (notation == "compact") {
        return spec.get("compactDisplay") == "long" ? number::Notation::compactLong()
                                                    : number::Notation::compactShort();
    }
    return number::Notation::simple();
}

number::UnlocalizedNumberFormatter digits(const number::UnlocalizedNumberFormatter &settings,
                                          const convex::Spec &spec) {
    static const std::pair<const char *, UNumberFormatRoundingMode> MODES[] = {
        {"ceil", UNUM_ROUND_CEILING},           {"floor", UNUM_ROUND_FLOOR},
        {"expand", UNUM_ROUND_UP},              {"trunc", UNUM_ROUND_DOWN},
        {"halfCeil", UNUM_ROUND_HALF_CEILING},  {"halfFloor", UNUM_ROUND_HALF_FLOOR},
        {"halfTrunc", UNUM_ROUND_HALFDOWN},     {"halfEven", UNUM_ROUND_HALFEVEN},
    };
    number::UnlocalizedNumberFormatter result =
        settings.roundingMode(convex::find(spec.get("roundingMode"), MODES).value_or(UNUM_ROUND_HALFUP));
    int32_t min_integer = spec.number("minimumIntegerDigits");
    if (min_integer > 1) {
        result = result.integerWidth(number::IntegerWidth::zeroFillTo(min_integer));
    }
    int32_t min_fraction = spec.number("minimumFractionDigits");
    int32_t max_fraction = spec.number("maximumFractionDigits");
    int32_t min_significant = spec.number("minimumSignificantDigits");
    int32_t max_significant = spec.number("maximumSignificantDigits");
    std::string_view rounding = spec.get("rounding");
    number::Precision precision = number::Precision::unlimited();
    if (rounding == "significant") {
        precision = number::Precision::minMaxSignificantDigits(min_significant, max_significant);
    } else if (rounding == "more" || rounding == "less") {
        precision = number::Precision::minMaxFraction(min_fraction, max_fraction)
                        .withSignificantDigits(min_significant, max_significant,
                                               rounding == "more" ? UNUM_ROUNDING_PRIORITY_RELAXED
                                                                  : UNUM_ROUNDING_PRIORITY_STRICT);
    } else {
        precision = number::Precision::minMaxFraction(min_fraction, max_fraction);
    }
    int32_t increment = std::max(spec.number("roundingIncrement"), 1);
    if (increment != 1) {
        precision = number::Precision::incrementExact(increment, -max_fraction)
                        .withMinFraction(min_fraction);
    }
    if (spec.get("trailingZeroDisplay") == "stripIfInteger") {
        precision = precision.trailingZeroDisplay(UNUM_TRAILING_ZERO_HIDE_IF_WHOLE);
    }
    return result.precision(precision);
}

UNumberSignDisplay sign(std::string_view sign, bool accounting) {
    if (sign == "never") return UNUM_SIGN_NEVER;
    if (sign == "always") return accounting ? UNUM_SIGN_ACCOUNTING_ALWAYS : UNUM_SIGN_ALWAYS;
    if (sign == "exceptZero") {
        return accounting ? UNUM_SIGN_ACCOUNTING_EXCEPT_ZERO : UNUM_SIGN_EXCEPT_ZERO;
    }
    if (sign == "negative") return accounting ? UNUM_SIGN_ACCOUNTING_NEGATIVE : UNUM_SIGN_NEGATIVE;
    return accounting ? UNUM_SIGN_ACCOUNTING : UNUM_SIGN_AUTO;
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
    if (total <= 0) return icu::MeasureUnit();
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

/** `ConstructParts`: each part's type and text, and its source when `sources`. */
UErrorCode parts(const icu::FormattedValue &formatted, bool unit, bool nan, bool sources,
                 convex::Out &out) {
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString text = formatted.toString(status);
    if (U_FAILURE(status)) return status;
    if (text.length() == 0) return U_ZERO_ERROR;
    std::vector<convex::Span> regions;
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
    auto contains = [&](int field, const convex::Span &part) {
        return start[field] <= part.start && part.start <= limit[field] &&
               start[field] <= part.limit && part.limit <= limit[field];
    };
    for (const convex::Span &part : convex::flatten(regions)) {
        const char *kind = "literal";
        if (part.field != -1) {
            kind = unit && part.field == UNUM_PERCENT_FIELD ? "unit" : convex::numberPart(part, text, nan);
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

namespace convex {

const char *numberPart(const Span &part, const icu::UnicodeString &text, bool nan) {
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

}  // namespace convex

U_CDECL_BEGIN

/** A number formatter for the resolved `locale` and the options of `spec` (its numbering system
 * `numberingSystem`, or ""); answers its numbering system. */
UErrorCode icu_number_open(const char *locale, size_t locale_length, const char *text,
                           size_t length, void **handle, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    convex::Spec spec(text, length);
    std::string tag(locale, locale_length);
    icu::Locale resolved = icu::Locale::forLanguageTag(tag, status);
    if (U_FAILURE(status)) return status;
    std::string_view system = spec.get("numberingSystem");
    if (!system.empty()) {
        resolved.setUnicodeKeywordValue("nu", icu::StringPiece(system.data(), system.size()), status);
        if (U_FAILURE(status)) return status;
    }
    std::string nu = numbering(resolved);
    number::UnlocalizedNumberFormatter settings =
        number::UnlocalizedNumberFormatter().roundingMode(UNUM_ROUND_HALFUP);
    if (!nu.empty() && nu != "latn") {
        settings = settings.adoptSymbols(icu::NumberingSystem::createInstanceByName(nu.c_str(), status));
        if (U_FAILURE(status)) return status;
    }
    bool accounting = spec.get("currencySign") == "accounting";
    std::string_view style = spec.get("style");
    if (style == "currency") {
        std::string_view currency = spec.get("currency");
        icu::UnicodeString code(currency.data(), static_cast<int32_t>(currency.size()), US_INV);
        settings = settings.unit(icu::CurrencyUnit(code.getTerminatedBuffer(), status));
        if (U_FAILURE(status)) return status;
        static const std::pair<const char *, UNumberUnitWidth> WIDTHS[] = {
            {"code", UNUM_UNIT_WIDTH_ISO_CODE},
            {"name", UNUM_UNIT_WIDTH_FULL_NAME},
            {"narrowSymbol", UNUM_UNIT_WIDTH_NARROW},
        };
        if (auto width = convex::find(spec.get("currencyDisplay"), WIDTHS)) settings = settings.unitWidth(*width);
    }
    if (style == "unit") {
        std::string unit(spec.get("unit"));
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
        static const std::pair<const char *, UNumberUnitWidth> WIDTHS[] = {
            {"narrow", UNUM_UNIT_WIDTH_NARROW},
            {"long", UNUM_UNIT_WIDTH_FULL_NAME},
        };
        if (auto width = convex::find(spec.get("unitDisplay"), WIDTHS)) settings = settings.unitWidth(*width);
    }
    if (style == "percent") {
        settings = settings.unit(icu::MeasureUnit::getPercent()).scale(number::Scale::powerOfTen(2));
    }
    settings = digits(settings, spec);
    if (notable(spec)) settings = settings.notation(notation(spec));
    static const std::pair<const char *, UNumberGroupingStrategy> GROUPINGS[] = {
        {"false", UNUM_GROUPING_OFF},
        {"min2", UNUM_GROUPING_MIN2},
        {"always", UNUM_GROUPING_ON_ALIGNED},
    };
    if (auto grouping = convex::find(spec.get("useGrouping"), GROUPINGS)) {
        settings = settings.grouping(*grouping);
    }
    std::string_view sign_name = spec.get("signDisplay");
    if ((!sign_name.empty() && sign_name != "auto") || accounting) {
        settings = settings.sign(sign(sign_name, accounting));
    }
    convex::Out out;
    out.text(nu);
    status = out.release(answer);
    if (U_FAILURE(status)) return status;
    *handle = std::make_unique<Number>(Number{settings.locale(resolved), tag, style == "unit", nullptr})
                  .release();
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
    return out.release(answer);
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
    return out.release(answer);
}

void icu_number_close(void *handle) { delete static_cast<Number *>(handle); }

/** ISO 4217's fraction digits for an upper-case currency code, or 2 (`CurrencyDigits`). */
int32_t icu_currency_digits(const char *code) {
    UErrorCode status = U_ZERO_ERROR;
    icu::UnicodeString currency(code, -1, US_INV);
    int32_t digits = ucurr_getDefaultFractionDigits(currency.getTerminatedBuffer(), &status);
    return U_SUCCESS(status) ? digits : 2;
}

/** Plural rules for `locale`, cardinal or `ordinal`, rounding as `spec` says (its notation and
 * digits); answers its categories in V8's order. */
UErrorCode icu_plural_open(const char *locale, size_t locale_length, uint8_t ordinal,
                           const char *text, size_t length, void **handle, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    convex::Spec spec(text, length);
    std::string tag(locale, locale_length);
    icu::Locale resolved = icu::Locale::forLanguageTag(tag, status);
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
    if (notable(spec)) settings = settings.notation(notation(spec));
    settings = digits(settings, spec);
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
    status = out.release(answer);
    if (U_FAILURE(status)) return status;
    *handle = std::make_unique<Plural>(
                  Plural{settings.locale(resolved), std::move(rules), tag, nullptr})
                  .release();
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
    return out.release(answer);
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
    return out.release(answer);
}

void icu_plural_close(void *handle) { delete static_cast<Plural *>(handle); }

U_CDECL_END
