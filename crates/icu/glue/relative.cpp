// `Intl.RelativeTimeFormat` as V8 14.9 builds it on ICU4C (`src/objects/js-relative-time-format.cc`):
// the same formatter, numeric or named offsets, and the number's parts found inside the text.

#include <math.h>

#include <memory>
#include <vector>

#include "glue.h"
#include "unicode/decimfmt.h"
#include "unicode/formattedvalue.h"
#include "unicode/locid.h"
#include "unicode/numfmt.h"
#include "unicode/reldatefmt.h"

namespace {

struct Relative {
    std::unique_ptr<icu::RelativeDateTimeFormatter> formatter;
};

const URelativeDateTimeUnit UNITS[] = {
    UDAT_REL_UNIT_SECOND, UDAT_REL_UNIT_MINUTE, UDAT_REL_UNIT_HOUR,    UDAT_REL_UNIT_DAY,
    UDAT_REL_UNIT_WEEK,   UDAT_REL_UNIT_MONTH,  UDAT_REL_UNIT_QUARTER, UDAT_REL_UNIT_YEAR,
};

const char *const NAMES[] = {"second", "minute", "hour", "day", "week", "month", "quarter", "year"};

}  // namespace

U_CDECL_BEGIN

/** A relative time formatter for the resolved `locale` (its numbering system among its
 * extensions) in a style: 0 long, 1 short, 2 narrow. */
UErrorCode icu_relative_open(const char *tag, size_t length, int32_t style, void **handle) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale =
        icu::Locale::forLanguageTag(icu::StringPiece(tag, static_cast<int32_t>(length)), status);
    if (U_FAILURE(status)) return status;
    std::unique_ptr<icu::NumberFormat> number(
        icu::NumberFormat::createInstance(locale, UNUM_DECIMAL, status));
    if (status == U_MISSING_RESOURCE_ERROR) {
        status = U_ZERO_ERROR;
        locale.setUnicodeKeywordValue("nu", nullptr, status);
        number.reset(icu::NumberFormat::createInstance(locale, UNUM_DECIMAL, status));
    }
    if (U_FAILURE(status) || number == nullptr) {
        return U_FAILURE(status) ? status : U_INTERNAL_PROGRAM_ERROR;
    }
    if (number->getDynamicClassID() == icu::DecimalFormat::getStaticClassID()) {
        static_cast<icu::DecimalFormat *>(number.get())->setMinimumGroupingDigits(-2);
    }
    if (style < 0 || style > 2) return U_ILLEGAL_ARGUMENT_ERROR;
    static const UDateRelativeDateTimeFormatterStyle STYLES[] = {
        UDAT_STYLE_LONG, UDAT_STYLE_SHORT, UDAT_STYLE_NARROW};
    std::unique_ptr<icu::RelativeDateTimeFormatter> formatter(new icu::RelativeDateTimeFormatter(
        locale, number.release(), STYLES[style], UDISPCTX_CAPITALIZATION_NONE,
        status));
    if (U_FAILURE(status)) return status;
    *handle = new Relative{std::move(formatter)};
    return U_ZERO_ERROR;
}

/** `formatToParts`: type, value and unit of each part, flat; `automatic` names the offsets ICU
 * has a word for. */
UErrorCode icu_relative_format(const void *handle, double value, int32_t unit, uint8_t automatic,
                               IcuBytes *answer) {
    if (unit < 0 || unit > 7) return U_ILLEGAL_ARGUMENT_ERROR;
    const Relative *held = static_cast<const Relative *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    icu::FormattedRelativeDateTime formatted =
        automatic != 0 ? held->formatter->formatToValue(value, UNITS[unit], status)
                       : held->formatter->formatNumericToValue(value, UNITS[unit], status);
    if (U_FAILURE(status)) return status;
    icu::UnicodeString text = formatted.toString(status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    icu::ConstrainedFieldPosition position;
    position.constrainCategory(UFIELD_CATEGORY_NUMBER);
    int32_t previous = 0;
    std::vector<std::pair<int32_t, int32_t>> groups;
    auto literal = [&](int32_t begin, int32_t end) {
        out.text("literal");
        out.text(text.tempSubString(begin, end - begin));
        out.text("");
    };
    auto number = [&](int32_t field, int32_t begin, int32_t end) {
        out.text(convex::numberPart({field, begin, end}, text, false));
        out.text(text.tempSubString(begin, end - begin));
        out.text(NAMES[unit]);
    };
    while (formatted.nextPosition(position, status) && U_SUCCESS(status)) {
        int32_t field = position.getField();
        int32_t start = position.getStart();
        int32_t limit = position.getLimit();
        if (field == UNUM_GROUPING_SEPARATOR_FIELD) {
            groups.push_back({start, limit});
            continue;
        }
        if (start > previous) literal(previous, start);
        if (field == UNUM_INTEGER_FIELD) {
            for (const auto &group : groups) {
                if (group.first > start) {
                    number(field, start, group.first);
                    number(UNUM_GROUPING_SEPARATOR_FIELD, group.first, group.second);
                    start = group.second;
                }
            }
        }
        number(field, start, limit);
        previous = limit;
    }
    if (U_FAILURE(status)) return status;
    if (text.length() > previous) literal(previous, text.length());
    out.release(answer);
    return U_ZERO_ERROR;
}

void icu_relative_close(void *handle) { delete static_cast<Relative *>(handle); }

U_CDECL_END
