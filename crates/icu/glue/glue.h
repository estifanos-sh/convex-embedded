// The C ABI between ICU4C and `crates/icu`: what Rust calls (each service's module declares its
// own functions), the bytes every answer travels in, and the one function ICU calls back, the
// host's pack.

#ifndef CONVEX_ICU_GLUE_H
#define CONVEX_ICU_GLUE_H

#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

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

#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "unicode/unistr.h"

namespace convex {

/** The strings of an answer, written in order into the buffer handed over once. */
class Out {
  public:
    Out() = default;
    Out(const Out &) = delete;
    Out &operator=(const Out &) = delete;
    ~Out() { free(ptr_); }

    void text(const char *text, size_t length);
    void text(const char *text);
    void text(std::string_view text) { this->text(text.data(), text.size()); }
    void text(const icu::UnicodeString &text);
    void number(int64_t value);
    /** Hands the answer over: `U_MEMORY_ALLOCATION_ERROR`, and no answer, where a write failed. */
    UErrorCode release(IcuBytes *out);
    void append(const char *bytes, size_t length);

  private:
    char *ptr_ = nullptr;
    size_t len_ = 0;
    size_t cap_ = 0;
    bool failed_ = false;
};

/** The options string the shim hands an open (`intl/number.ts`, `intl/datetime.ts`): `key=value`
 * pairs joined by `;`, a key it lacks read as "". */
class Spec {
  public:
    Spec(const char *text, size_t length) : text_(text, length) {}
    std::string_view get(std::string_view key) const;
    /** The key's integer, or 0. */
    int32_t number(std::string_view key) const;

  private:
    std::string_view text_;
};

/** The value `table` pairs with `name`. */
template <typename T, size_t N>
std::optional<T> find(std::string_view name, const std::pair<const char *, T> (&table)[N]) {
    for (const auto &[key, value] : table) {
        if (name == key) return value;
    }
    return std::nullopt;
}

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
