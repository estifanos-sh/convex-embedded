#include "ConvexEmbeddedRows.h"

#include <jsi/jsi.h>

#include <cstdint>
#include <cstring>
#include <exception>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "ConvexEmbeddedBuffer.hpp"
#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_mobile.h"

using namespace facebook;

namespace {

constexpr size_t OWNED = SIZE_MAX;
constexpr char PROTO[] = "__proto__";

class Bytes final : public jsi::MutableBuffer {
 public:
  Bytes(const uint8_t *data, size_t size) : bytes_(data, data + size) {}
  size_t size() const override { return bytes_.size(); }
  uint8_t *data() override { return bytes_.data(); }

 private:
  std::vector<uint8_t> bytes_;
};

/// Numbers handed over as the bytes of one `Float64Array`: one buffer, where an array of numbers
/// costs the runtime a call for each.
class Doubles final : public jsi::MutableBuffer {
 public:
  explicit Doubles(std::vector<double> values) : values_(std::move(values)) {}
  size_t size() const override { return values_.size() * sizeof(double); }
  uint8_t *data() override { return reinterpret_cast<uint8_t *>(values_.data()); }

 private:
  std::vector<double> values_;
};

/// The documents a walk of rows (`crates/mobile/src/rows.rs`) builds, a value at a time,
/// straight into the runtime: each row's names made once a page, every string made once from
/// the row's own UTF-8.
class Builder {
 public:
  Builder(jsi::Runtime &runtime, const std::string &names, const jsi::Value &commitTs)
      : runtime_(runtime), commitTs_(commitTs) {
    size_t start = 0;
    while (!names.empty()) {
      size_t end = names.find('\0', start);
      size_t stop = end == std::string::npos ? names.size() : end;
      name(names.data() + start, stop - start);
      if (end == std::string::npos) break;
      start = end + 1;
    }
    name("_creationTime", std::strlen("_creationTime"));
    name("_id", std::strlen("_id"));
  }

  CemRowSink sink() {
    return CemRowSink{
        .context = this,
        .row = [](void *self) noexcept { guard(self, [](Builder &builder) { builder.object(); }); },
        .field =
            [](void *self, uintptr_t index) noexcept {
              guard(self, [index](Builder &builder) {
                Frame &top = builder.frames_.back();
                top.key = index;
                top.proto = builder.protos_.at(index);
              });
            },
        .key =
            [](void *self, const uint8_t *name, uintptr_t len) noexcept {
              guard(self, [name, len](Builder &builder) {
                Frame &top = builder.frames_.back();
                top.owned.emplace(jsi::PropNameID::forUtf8(builder.runtime_, name, len));
                top.key = OWNED;
                top.proto = len == std::strlen(PROTO) && std::memcmp(name, PROTO, len) == 0;
              });
            },
        .null =
            [](void *self) noexcept {
              guard(self, [](Builder &builder) { builder.place(jsi::Value::null()); });
            },
        .boolean =
            [](void *self, bool value) noexcept {
              guard(self, [value](Builder &builder) { builder.place(jsi::Value(value)); });
            },
        .number =
            [](void *self, double value) noexcept {
              guard(self, [value](Builder &builder) { builder.place(jsi::Value(value)); });
            },
        .bigint =
            [](void *self, int64_t value) noexcept {
              guard(self, [value](Builder &builder) {
                builder.place(
                    jsi::Value(builder.runtime_, jsi::BigInt::fromInt64(builder.runtime_, value)));
              });
            },
        .string =
            [](void *self, const uint8_t *text, uintptr_t len) noexcept {
              guard(self, [text, len](Builder &builder) {
                builder.place(jsi::String::createFromUtf8(builder.runtime_, text, len));
              });
            },
        .bytes =
            [](void *self, const uint8_t *data, uintptr_t len) noexcept {
              guard(self, [data, len](Builder &builder) {
                builder.place(
                    jsi::ArrayBuffer(builder.runtime_, std::make_shared<Bytes>(data, len)));
              });
            },
        .commit_ts =
            [](void *self) noexcept {
              guard(self, [](Builder &builder) {
                builder.place(jsi::Value(builder.runtime_, builder.commitTs_));
              });
            },
        .array =
            [](void *self, uintptr_t items) noexcept {
              guard(self, [items](Builder &builder) { builder.array(items); });
            },
        .object =
            [](void *self, uintptr_t) noexcept {
              guard(self, [](Builder &builder) { builder.object(); });
            },
        .close =
            [](void *self, uint32_t depth, double bytes, bool binary, double size,
               const double *records) noexcept {
              guard(self, [=](Builder &builder) {
                builder.close(depth, bytes, binary, size, records);
              });
            },
        .end =
            [](void *self, uint32_t depth, double bytes, bool binary, double size) noexcept {
              guard(self, [=](Builder &builder) {
                Frame frame = std::move(builder.frames_.back());
                builder.frames_.pop_back();
                builder.docs_.push_back(jsi::Value(builder.runtime_, std::move(*frame.object)));
                builder.marks_.push_back(depth);
                builder.marks_.push_back(bytes);
                builder.marks_.push_back(binary ? 1 : 0);
                builder.marks_.push_back(size);
              });
            },
    };
  }

  /// Rethrows what a callback raised, which cannot unwind through the library that called it.
  void rethrow() const {
    if (failure_) std::rethrow_exception(failure_);
  }

  /// `[docs, marks, nested, nestedMarks]`: the documents and each one's mark as four numbers,
  /// then every array and object inside them, children first, and each one's as eight, where the
  /// page holds it among them (`Rows.built`); the marks as the bytes of a `Float64Array`.
  jsi::Value finish() {
    jsi::Array docs(runtime_, docs_.size());
    for (size_t index = 0; index < docs_.size(); index++) {
      docs.setValueAtIndex(runtime_, index, std::move(docs_[index]));
    }
    jsi::ArrayBuffer marks(runtime_, std::make_shared<Doubles>(std::move(marks_)));
    jsi::Array nested(runtime_, nested_.size());
    for (size_t index = 0; index < nested_.size(); index++) {
      nested.setValueAtIndex(runtime_, index, std::move(nested_[index]));
    }
    jsi::ArrayBuffer nestedMarks(runtime_, std::make_shared<Doubles>(std::move(nestedMarks_)));
    jsi::Array out(runtime_, 4);
    out.setValueAtIndex(runtime_, 0, std::move(docs));
    out.setValueAtIndex(runtime_, 1, std::move(marks));
    out.setValueAtIndex(runtime_, 2, std::move(nested));
    out.setValueAtIndex(runtime_, 3, std::move(nestedMarks));
    return jsi::Value(runtime_, std::move(out));
  }

 private:
  /// An open array or object; an object's next value takes one of the page's names by index,
  /// or `owned`. Frames move as the stack grows, so a frame never points into another.
  struct Frame {
    std::optional<jsi::Object> object;
    std::optional<jsi::Array> array;
    size_t index = 0;
    size_t key = OWNED;
    bool proto = false;
    std::optional<jsi::PropNameID> owned;
  };

  template <typename Step>
  static void guard(void *self, Step step) noexcept {
    Builder &builder = *static_cast<Builder *>(self);
    if (builder.failure_) return;
    try {
      step(builder);
    } catch (...) {
      builder.failure_ = std::current_exception();
    }
  }

  void name(const char *text, size_t len) {
    names_.push_back(
        jsi::PropNameID::forUtf8(runtime_, reinterpret_cast<const uint8_t *>(text), len));
    protos_.push_back(len == std::strlen(PROTO) && std::memcmp(text, PROTO, len) == 0);
  }

  void object() {
    Frame frame;
    frame.object.emplace(runtime_);
    frames_.push_back(std::move(frame));
  }

  void array(size_t items) {
    Frame frame;
    frame.array.emplace(runtime_, items);
    frames_.push_back(std::move(frame));
  }

  /// `records`: where the page's bytes hold the value's records and its strings' text, four numbers.
  void close(uint32_t depth, double bytes, bool binary, double size, const double *records) {
    Frame frame = std::move(frames_.back());
    frames_.pop_back();
    jsi::Value value = frame.array ? jsi::Value(runtime_, std::move(*frame.array))
                                   : jsi::Value(runtime_, std::move(*frame.object));
    nested_.push_back(jsi::Value(runtime_, value));
    nestedMarks_.push_back(depth);
    nestedMarks_.push_back(bytes);
    nestedMarks_.push_back(binary ? 1 : 0);
    nestedMarks_.push_back(size);
    nestedMarks_.insert(nestedMarks_.end(), records, records + 4);
    place(std::move(value));
  }

  void place(jsi::Value value) {
    Frame &top = frames_.back();
    if (top.array) {
      top.array->setValueAtIndex(runtime_, top.index++, std::move(value));
    } else if (top.proto) {
      define(*top.object, std::move(value));
    } else {
      top.object->setProperty(runtime_, top.key == OWNED ? *top.owned : names_[top.key],
                              std::move(value));
    }
  }

  /// An own `__proto__` field, as `Value.put` writes one: an assignment would set the prototype.
  void define(const jsi::Object &object, jsi::Value value) {
    jsi::Object descriptor(runtime_);
    descriptor.setProperty(runtime_, "value", std::move(value));
    descriptor.setProperty(runtime_, "writable", true);
    descriptor.setProperty(runtime_, "enumerable", true);
    descriptor.setProperty(runtime_, "configurable", true);
    runtime_.global()
        .getPropertyAsObject(runtime_, "Object")
        .getPropertyAsFunction(runtime_, "defineProperty")
        .call(runtime_, jsi::Value(runtime_, object), jsi::String::createFromAscii(runtime_, PROTO),
              std::move(descriptor));
  }

  jsi::Runtime &runtime_;
  const jsi::Value &commitTs_;
  std::vector<jsi::PropNameID> names_;
  std::vector<bool> protos_;
  std::vector<Frame> frames_;
  std::vector<jsi::Value> docs_;
  std::vector<double> marks_;
  std::vector<jsi::Value> nested_;
  std::vector<double> nestedMarks_;
  std::exception_ptr failure_;
};

}  // namespace

namespace convex_embedded {

jsi::Object docs(jsi::Runtime &runtime, const std::string &names, const jsi::Object &rows,
                 const jsi::Object &commitTs) {
  auto [bytes, length] = viewed(runtime, rows);
  jsi::Value placeholder(runtime, commitTs);
  Builder builder(runtime, names, placeholder);
  CemRowSink sink = builder.sink();
  Buffer error;
  bool walked = cem_rows_walk(reinterpret_cast<const uint8_t *>(names.data()), names.size(), bytes,
                              length, &sink, error.out());
  builder.rethrow();
  if (!walked) throw jsi::JSError(runtime, error.text());
  return builder.finish().asObject(runtime);
}

}  // namespace convex_embedded
