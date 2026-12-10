#include "ConvexEmbeddedRows.h"

#include <jsi/jsi.h>

#include <cstdint>
#include <exception>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <utility>
#include <vector>

#include "ConvexEmbeddedBuffer.hpp"
#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_host.h"

using namespace facebook;

namespace {

constexpr std::string_view kProto = "__proto__";

class Bytes final : public jsi::MutableBuffer {
 public:
  Bytes(const uint8_t *data, size_t size) : bytes_(data, data + size) {}
  size_t size() const override { return bytes_.size(); }
  uint8_t *data() override { return bytes_.data(); }

 private:
  std::vector<uint8_t> bytes_;
};

/// The value a walk (`crates/binding/src/values.rs`) builds, a value at a time, straight into the
/// runtime: each name made once a walk, and every string made once from the value's own UTF-8.
class Builder {
 public:
  /// A builder of one value, which stands as the only item of a root array while it is built;
  /// each string that begins `http` and holds `marker` is a spot (`Spot` in `lib/reader.ts`).
  Builder(jsi::Runtime &runtime, const jsi::Value &commitTs, std::string marker)
      : runtime_(runtime), commitTs_(commitTs), marker_(std::move(marker)) {
    array(1);
  }

  CemRowSink sink() {
    return CemRowSink{
        .context = this,
        .key =
            [](void *self, const uint8_t *name, uintptr_t len) noexcept {
              guard(self, [name, len](Builder &builder) {
                std::string_view text(reinterpret_cast<const char *>(name), len);
                builder.key(builder.named(text));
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
              guard(self, [text, len](Builder &builder) { builder.string(text, len); });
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
        .close = [](void *self) noexcept { guard(self, [](Builder &builder) { builder.close(); }); },
    };
  }

  /// Rethrows what a callback raised, which cannot unwind through the library that called it.
  void rethrow() const {
    if (failure_) std::rethrow_exception(failure_);
  }

  /// `[value, spots]`: the value walked, and each of its spots as three items, the array or
  /// object that holds it (undefined for the value itself), its index or name, and its text.
  jsi::Value value() {
    jsi::Value root = frames_.front().array->getValueAtIndex(runtime_, 0);
    jsi::Array spots(runtime_, spots_.size());
    for (size_t index = 0; index < spots_.size(); index++) {
      spots.setValueAtIndex(runtime_, index, std::move(spots_[index]));
    }
    jsi::Array out(runtime_, 2);
    out.setValueAtIndex(runtime_, 0, std::move(root));
    out.setValueAtIndex(runtime_, 1, std::move(spots));
    return jsi::Value(runtime_, std::move(out));
  }

 private:
  /// An open array or object; an object's next value takes the walk's name `key`. Frames move as
  /// the stack grows, so a frame never points into another.
  struct Frame {
    std::optional<jsi::Object> object;
    std::optional<jsi::Array> array;
    size_t index = 0;
    size_t key = 0;
    bool proto = false;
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

  size_t name(std::string_view text) {
    names_.push_back(jsi::PropNameID::forUtf8(
        runtime_, reinterpret_cast<const uint8_t *>(text.data()), text.size()));
    protos_.push_back(text == kProto);
    named_.emplace(text, names_.size() - 1);
    return names_.size() - 1;
  }

  /// The index of the name spelled `text`, made the first time the walk meets it.
  size_t named(std::string_view text) {
    auto found = named_.find(text);
    return found == named_.end() ? name(text) : found->second;
  }

  void key(size_t index) {
    Frame &top = frames_.back();
    top.key = index;
    top.proto = protos_.at(index);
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

  void close() {
    Frame frame = std::move(frames_.back());
    frames_.pop_back();
    place(frame.array ? jsi::Value(runtime_, std::move(*frame.array))
                      : jsi::Value(runtime_, std::move(*frame.object)));
  }

  void string(const uint8_t *text, size_t len) {
    jsi::String made = jsi::String::createFromUtf8(runtime_, text, len);
    std::string_view view(reinterpret_cast<const char *>(text), len);
    if (view.starts_with("http") && view.find(marker_) != std::string_view::npos) {
      spot(made);
    }
    place(std::move(made));
  }

  /// Records where the string `text` is about to be placed, as `Reader` places a spot.
  void spot(const jsi::String &text) {
    Frame &top = frames_.back();
    if (frames_.size() == 1) {
      spots_.push_back(jsi::Value::undefined());
      spots_.push_back(jsi::Value(0));
    } else if (top.array) {
      spots_.push_back(jsi::Value(runtime_, *top.array));
      spots_.push_back(jsi::Value(static_cast<double>(top.index)));
    } else {
      spots_.push_back(jsi::Value(runtime_, *top.object));
      spots_.push_back(jsi::String::createFromUtf8(runtime_, names_[top.key].utf8(runtime_)));
    }
    spots_.push_back(jsi::Value(runtime_, text));
  }

  void place(jsi::Value value) {
    Frame &top = frames_.back();
    if (top.array) {
      top.array->setValueAtIndex(runtime_, top.index++, std::move(value));
    } else if (top.proto) {
      define(*top.object, std::move(value));
    } else {
      top.object->setProperty(runtime_, names_[top.key], std::move(value));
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
        .call(runtime_, jsi::Value(runtime_, object),
              jsi::String::createFromAscii(runtime_, kProto.data(), kProto.size()),
              std::move(descriptor));
  }

  jsi::Runtime &runtime_;
  const jsi::Value &commitTs_;
  std::string marker_;
  std::vector<jsi::Value> spots_;
  std::vector<jsi::PropNameID> names_;
  std::vector<bool> protos_;
  /// Each name's index by its spelling, which borrows the walk's input: it outlives the builder.
  std::unordered_map<std::string_view, size_t> named_;
  std::vector<Frame> frames_;
  std::exception_ptr failure_;
};

}  // namespace

namespace convex_embedded {

jsi::Object value(jsi::Runtime &runtime, const jsi::Object &encoded, const jsi::Object &commitTs,
                  const std::string &marker) {
  auto [bytes, length] = viewed(runtime, encoded);
  jsi::Value placeholder(runtime, commitTs);
  Builder builder(runtime, placeholder, marker);
  CemRowSink sink = builder.sink();
  Buffer error;
  bool walked = cem_value_walk(bytes, length, &sink, error.out());
  builder.rethrow();
  if (!walked) throw jsi::JSError(runtime, error.text());
  return builder.value().asObject(runtime);
}

}  // namespace convex_embedded
