#include <stdlib.h>
#include <string.h>

#include <algorithm>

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

static bool before(const Span &a, const Span &b) {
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

}  // namespace convex

U_CDECL_BEGIN

void icu_free(char *ptr) { free(ptr); }

U_CDECL_END
