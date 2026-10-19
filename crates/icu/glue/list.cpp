// `Intl.ListFormat` as V8 14.9 builds it on ICU4C (`src/objects/js-list-format.cc`).

#include <memory>
#include <vector>

#include "glue.h"
#include "unicode/formattedvalue.h"
#include "unicode/listformatter.h"
#include "unicode/locid.h"

namespace {

struct List {
    std::unique_ptr<icu::ListFormatter> formatter;
};

}  // namespace

U_CDECL_BEGIN

/** A list formatter for the resolved `locale`: type 0 conjunction, 1 disjunction, 2 unit; style
 * 0 long, 1 short, 2 narrow. */
UErrorCode icu_list_open(const char *tag, size_t length, int32_t type, int32_t style,
                         void **handle) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale =
        icu::Locale::forLanguageTag(icu::StringPiece(tag, static_cast<int32_t>(length)), status);
    if (U_FAILURE(status)) return status;
    if (type < 0 || type > 2 || style < 0 || style > 2) return U_ILLEGAL_ARGUMENT_ERROR;
    static const UListFormatterType TYPES[] = {ULISTFMT_TYPE_AND, ULISTFMT_TYPE_OR,
                                               ULISTFMT_TYPE_UNITS};
    static const UListFormatterWidth WIDTHS[] = {ULISTFMT_WIDTH_WIDE, ULISTFMT_WIDTH_SHORT,
                                                 ULISTFMT_WIDTH_NARROW};
    std::unique_ptr<icu::ListFormatter> formatter(icu::ListFormatter::createInstance(
        locale, TYPES[type], WIDTHS[style], status));
    if (U_FAILURE(status) || formatter == nullptr) {
        return U_FAILURE(status) ? status : U_INTERNAL_PROGRAM_ERROR;
    }
    *handle = new List{std::move(formatter)};
    return U_ZERO_ERROR;
}

/** `formatToParts`: the parts of the strings (each its UTF-8 and length), flat as type, value. */
UErrorCode icu_list_format(const void *handle, const char *const *items, const size_t *lengths,
                           size_t count, IcuBytes *answer) {
    const List *held = static_cast<const List *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    std::vector<icu::UnicodeString> strings;
    strings.reserve(count);
    for (size_t at = 0; at < count; at++) strings.push_back(convex::unicode(items[at], lengths[at]));
    icu::FormattedList formatted =
        held->formatter->formatStringsToValue(strings.data(), static_cast<int32_t>(count), status);
    if (U_FAILURE(status)) return status;
    icu::UnicodeString text = formatted.toString(status);
    if (U_FAILURE(status)) return status;
    convex::Out out;
    if (text.length() == 0) {
        out.release(answer);
        return U_ZERO_ERROR;
    }
    std::vector<convex::Span> regions;
    regions.push_back({-1, 0, text.length()});
    icu::ConstrainedFieldPosition position;
    position.constrainCategory(UFIELD_CATEGORY_LIST);
    while (formatted.nextPosition(position, status)) {
        regions.push_back({position.getField(), position.getStart(), position.getLimit()});
    }
    if (U_FAILURE(status)) return status;
    for (const convex::Span &part : convex::flatten(regions)) {
        out.text(part.field == ULISTFMT_ELEMENT_FIELD ? "element" : "literal");
        out.text(text.tempSubString(part.start, part.limit - part.start));
    }
    out.release(answer);
    return U_ZERO_ERROR;
}

void icu_list_close(void *handle) { delete static_cast<List *>(handle); }

U_CDECL_END
