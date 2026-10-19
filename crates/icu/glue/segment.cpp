// `Intl.Segmenter` as V8 14.9 builds it on ICU4C (`src/objects/js-segmenter.cc`,
// `js-segments.cc`): the boundaries of a string, and whether each word segment is word-like.

#include <memory>

#include "glue.h"
#include "unicode/brkiter.h"
#include "unicode/locid.h"
#include "unicode/ubrk.h"

namespace {

struct Segmenter {
    std::unique_ptr<icu::BreakIterator> iterator;
    int32_t granularity;
};

}  // namespace

U_CDECL_BEGIN

/** A break iterator for the resolved `locale`: granularity 0 grapheme, 1 word, 2 sentence. */
UErrorCode icu_segmenter_open(const char *tag, size_t tag_length, int32_t granularity,
                              void **handle) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(
        icu::StringPiece(tag, static_cast<int32_t>(tag_length)), status);
    if (U_FAILURE(status)) return status;
    std::unique_ptr<icu::BreakIterator> iterator;
    switch (granularity) {
        case 1:
            iterator.reset(icu::BreakIterator::createWordInstance(locale, status));
            break;
        case 2:
            iterator.reset(icu::BreakIterator::createSentenceInstance(locale, status));
            break;
        default:
            iterator.reset(icu::BreakIterator::createCharacterInstance(locale, status));
            break;
    }
    if (U_FAILURE(status) || iterator == nullptr) {
        return U_FAILURE(status) ? status : U_INTERNAL_PROGRAM_ERROR;
    }
    *handle = std::make_unique<Segmenter>(Segmenter{std::move(iterator), granularity}).release();
    return U_ZERO_ERROR;
}

/** The segments of `units` (UTF-16), flat as each start and whether it is word-like, then the
 * length. */
UErrorCode icu_segmenter_segments(void *handle, const uint16_t *units, int32_t length,
                                  IcuBytes *answer) {
    Segmenter *held = static_cast<Segmenter *>(handle);
    icu::UnicodeString text(reinterpret_cast<const char16_t *>(units), length);
    held->iterator->setText(text);
    convex::Out out;
    int32_t start = held->iterator->first();
    for (int32_t end = held->iterator->next(); end != icu::BreakIterator::DONE;
         end = held->iterator->next()) {
        out.number(start);
        bool word = held->granularity == 1 && held->iterator->getRuleStatus() >= UBRK_WORD_NONE_LIMIT;
        out.text(word ? "1" : "0");
        start = end;
    }
    out.number(length);
    held->iterator->setText(icu::UnicodeString());
    return out.release(answer);
}

void icu_segmenter_close(void *handle) { delete static_cast<Segmenter *>(handle); }

U_CDECL_END
