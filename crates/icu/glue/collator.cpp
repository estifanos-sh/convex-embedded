// `Intl.Collator` as V8 14.9 builds it on ICU4C (`src/objects/js-collator.cc`, `JSCollator::New`):
// the collator of the resolved locale, its attributes set from the options, and read back as
// `resolvedOptions` reads them.

#include <memory>

#include "glue.h"
#include "unicode/coll.h"
#include "unicode/locid.h"
#include "unicode/tblcoll.h"

namespace {

struct Collation {
    std::unique_ptr<icu::Collator> collator;
};

}  // namespace

U_CDECL_BEGIN

/** A collator for `tag` (its `co`, `kn` and `kf` keywords resolved) at a sensitivity
 * ("base", "accent", "case", "variant" or ""), ignoring punctuation (1), not (0), or as the
 * locale does (-1). Answers what it resolved to: whether it ignores punctuation, whether it is
 * numeric, its case first, and its sensitivity. */
UErrorCode icu_collator_open(const char *tag, const char *sensitivity, int32_t punctuation,
                             void **handle, IcuBytes *answer) {
    UErrorCode status = U_ZERO_ERROR;
    icu::Locale locale = icu::Locale::forLanguageTag(tag, status);
    if (U_FAILURE(status)) return status;
    std::unique_ptr<icu::Collator> collator(icu::Collator::createInstance(locale, status));
    if (U_FAILURE(status) || collator == nullptr) {
        status = U_ZERO_ERROR;
        collator.reset(icu::Collator::createInstance(icu::Locale::getRoot(), status));
        if (U_FAILURE(status) || collator == nullptr) {
            return U_FAILURE(status) ? status : U_INTERNAL_PROGRAM_ERROR;
        }
    }
    if (strcmp(sensitivity, "base") == 0) {
        collator->setStrength(icu::Collator::PRIMARY);
        collator->setAttribute(UCOL_CASE_LEVEL, UCOL_OFF, status);
    } else if (strcmp(sensitivity, "accent") == 0) {
        collator->setStrength(icu::Collator::SECONDARY);
        collator->setAttribute(UCOL_CASE_LEVEL, UCOL_OFF, status);
    } else if (strcmp(sensitivity, "case") == 0) {
        collator->setStrength(icu::Collator::PRIMARY);
        collator->setAttribute(UCOL_CASE_LEVEL, UCOL_ON, status);
    } else if (strcmp(sensitivity, "variant") == 0) {
        collator->setStrength(icu::Collator::TERTIARY);
        collator->setAttribute(UCOL_CASE_LEVEL, UCOL_OFF, status);
    }
    if (punctuation >= 0) {
        collator->setAttribute(UCOL_ALTERNATE_HANDLING, punctuation != 0 ? UCOL_SHIFTED : UCOL_DEFAULT,
                               status);
    }
    if (U_FAILURE(status)) return status;
    bool ignores = collator->getAttribute(UCOL_ALTERNATE_HANDLING, status) == UCOL_SHIFTED;
    bool numeric = collator->getAttribute(UCOL_NUMERIC_COLLATION, status) == UCOL_ON;
    UColAttributeValue first = collator->getAttribute(UCOL_CASE_FIRST, status);
    bool case_level = collator->getAttribute(UCOL_CASE_LEVEL, status) == UCOL_ON;
    icu::Collator::ECollationStrength level = collator->getStrength();
    const char *resolved = "variant";
    if (level == icu::Collator::PRIMARY) {
        resolved = case_level ? "case" : "base";
    } else if (level == icu::Collator::SECONDARY) {
        resolved = "accent";
    }
    if (U_FAILURE(status)) return status;
    convex::Out out;
    out.text(ignores ? "1" : "0");
    out.text(numeric ? "1" : "0");
    out.text(first == UCOL_UPPER_FIRST ? "upper" : first == UCOL_LOWER_FIRST ? "lower" : "false");
    out.text(resolved);
    out.release(answer);
    *handle = new Collation{std::move(collator)};
    return U_ZERO_ERROR;
}

/** `Intl::CompareStrings`: -1, 0 or 1, of strings in UTF-8. */
int32_t icu_collator_compare(const void *handle, const char *left, size_t left_length,
                             const char *right, size_t right_length) {
    const Collation *held = static_cast<const Collation *>(handle);
    UErrorCode status = U_ZERO_ERROR;
    UCollationResult order = held->collator->compareUTF8(
        icu::StringPiece(left, static_cast<int32_t>(left_length)),
        icu::StringPiece(right, static_cast<int32_t>(right_length)), status);
    return U_FAILURE(status) ? 0 : static_cast<int32_t>(order);
}

void icu_collator_close(void *handle) { delete static_cast<Collation *>(handle); }

U_CDECL_END
