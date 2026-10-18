#include <stdlib.h>
#include <string.h>

#include "glue.h"

namespace convex {

void Out::text(const char *text, size_t length) {
    uint32_t size = static_cast<uint32_t>(length);
    char prefix[4] = {
        static_cast<char>(size & 0xff),
        static_cast<char>((size >> 8) & 0xff),
        static_cast<char>((size >> 16) & 0xff),
        static_cast<char>((size >> 24) & 0xff),
    };
    bytes_.append(prefix, 4);
    bytes_.append(text, length);
}

void Out::text(const char *text) { this->text(text, strlen(text)); }

void Out::text(const icu::UnicodeString &text) {
    std::string utf8;
    text.toUTF8String(utf8);
    this->text(utf8);
}

void Out::number(int64_t value) { text(std::to_string(value)); }

void Out::release(IcuBytes *out) {
    out->len = bytes_.size();
    out->ptr = static_cast<char *>(malloc(bytes_.size() + 1));
    if (out->ptr == nullptr) {
        out->len = 0;
        return;
    }
    memcpy(out->ptr, bytes_.data(), bytes_.size());
}

icu::UnicodeString unicode(const char *text, size_t length) {
    return icu::UnicodeString::fromUTF8(icu::StringPiece(text, static_cast<int32_t>(length)));
}

}  // namespace convex

U_CDECL_BEGIN

void icu_free(char *ptr) { free(ptr); }

U_CDECL_END
