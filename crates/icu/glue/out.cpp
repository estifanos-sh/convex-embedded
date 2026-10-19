#include <stdlib.h>
#include <string.h>

#include <algorithm>
#include <charconv>

#include "unicode/bytestream.h"

#include "glue.h"

namespace convex {

void Out::append(const char *bytes, size_t length) {
    if (failed_) return;
    if (len_ + length > cap_) {
        size_t cap = std::max(cap_ * 2, len_ + length);
        char *grown = static_cast<char *>(realloc(ptr_, cap));
        if (grown == nullptr) {
            failed_ = true;
            return;
        }
        ptr_ = grown;
        cap_ = cap;
    }
    memcpy(ptr_ + len_, bytes, length);
    len_ += length;
}

static void prefix(char *at, size_t length) {
    uint32_t size = static_cast<uint32_t>(length);
    for (int byte = 0; byte < 4; byte++) at[byte] = static_cast<char>((size >> (8 * byte)) & 0xff);
}

void Out::text(const char *text, size_t length) {
    char head[4];
    prefix(head, length);
    append(head, 4);
    append(text, length);
}

void Out::text(const char *text) { this->text(text, strlen(text)); }

namespace {

/** ICU's UTF-8 conversion writing straight into an answer. */
class Sink : public icu::ByteSink {
  public:
    explicit Sink(Out &out) : out_(out) {}
    void Append(const char *bytes, int32_t n) override { out_.append(bytes, static_cast<size_t>(n)); }

  private:
    Out &out_;
};

}  // namespace

void Out::text(const icu::UnicodeString &text) {
    char head[4] = {0, 0, 0, 0};
    append(head, 4);
    size_t start = len_;
    Sink sink(*this);
    text.toUTF8(sink);
    if (!failed_) prefix(ptr_ + start - 4, len_ - start);
}

void Out::number(int64_t value) { text(std::to_string(value)); }

void Out::release(IcuBytes *out) {
    if (failed_) {
        free(ptr_);
        ptr_ = nullptr;
        len_ = 0;
    }
    out->ptr = ptr_;
    out->len = len_;
    ptr_ = nullptr;
    len_ = cap_ = 0;
}

std::string_view Spec::get(std::string_view key) const {
    std::string_view rest = text_;
    while (!rest.empty()) {
        size_t end = rest.find(';');
        std::string_view pair = rest.substr(0, end);
        if (pair.size() > key.size() && pair.compare(0, key.size(), key) == 0 &&
            pair[key.size()] == '=') {
            return pair.substr(key.size() + 1);
        }
        if (end == std::string_view::npos) break;
        rest.remove_prefix(end + 1);
    }
    return std::string_view();
}

int32_t Spec::number(std::string_view key) const {
    std::string_view text = get(key);
    int32_t out = 0;
    auto [end, error] = std::from_chars(text.data(), text.data() + text.size(), out);
    return error == std::errc() && end == text.data() + text.size() ? out : 0;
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
