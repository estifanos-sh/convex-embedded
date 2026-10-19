// The C ABI between ICU4C and `crates/icu`: what Rust calls (each service's module declares its
// own functions), the bytes every answer travels in, and the one function ICU calls back, the
// host's pack.

#ifndef CONVEX_ICU_GLUE_H
#define CONVEX_ICU_GLUE_H

#include <stddef.h>
#include <stdint.h>

#include "unicode/uclean.h"
#include "unicode/utypes.h"

U_CDECL_BEGIN

/** The bytes of the item ICU opens as `name` (`icudt77l/coll/de.res`), which stay put until
 * `icu_close` returns, and in `length` how many of them are the item's. nullptr when the pack
 * answered none: `length` is 0 for an item the dataset lacks and -1 for a pack that failed. */
const void *convex_icu_read(const char *name, int32_t *length);

/** An answer: strings, each a little-endian `uint32_t` length and its UTF-8, allocated by the glue
 * and released by `icu_free`. */
typedef struct {
    char *ptr;
    size_t len;
} IcuBytes;

void icu_free(char *ptr);
void icu_close(void);

U_CDECL_END

#ifdef __cplusplus

#include <string>
#include <vector>

#include "unicode/unistr.h"

namespace convex {

/** The strings of an answer, written in order and handed over once. */
class Out {
  public:
    void text(const char *text, size_t length);
    void text(const char *text);
    void text(const std::string &text) { this->text(text.data(), text.size()); }
    void text(const icu::UnicodeString &text);
    void number(int64_t value);
    void release(IcuBytes *out);

  private:
    std::string bytes_;
};

/** A UTF-8 argument as ICU's string. */
icu::UnicodeString unicode(const char *text, size_t length);

/** A field of a formatted string: its id and the code units it covers. */
struct Span {
    int32_t field;
    int32_t start;
    int32_t limit;
};

/** `FlattenRegionsToParts`: nested field spans (the first covering the whole string) as the
 * run of innermost fields they cover. */
std::vector<Span> flatten(std::vector<Span> &regions);

/** The `formatToParts` type of a number field. */
const char *numberPart(const Span &part, const icu::UnicodeString &text, bool nan);

}  // namespace convex

#endif

#endif
