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

/** The bytes of the pack's entry `name`, `length` of them, which stay put until `icu_close`
 * returns; nullptr when the pack answered none. */
const void *convex_icu_read(const char *name, uint32_t length);

/** An answer: strings, each a little-endian `uint32_t` length and its UTF-8, allocated by the glue
 * and released by `icu_free`. */
typedef struct {
    char *ptr;
    size_t len;
} IcuBytes;

void icu_free(char *ptr);
const char *icu_digest(void);
void icu_close(void);

U_CDECL_END

#ifdef __cplusplus

#include <string>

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

}  // namespace convex

#endif

#endif
