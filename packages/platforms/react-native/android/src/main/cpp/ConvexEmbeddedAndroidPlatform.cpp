#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#include "ConvexEmbeddedPlatform.h"
#include "convex_embedded_host.h"

namespace convex_embedded {

namespace {

/// What the library's Android platform (`crates/host/src/abi/jni/android.rs`) settles an operation with.
using Settled = std::function<void(bool ok, std::optional<std::string> text, double number)>;

std::optional<std::string> text(CemSlice slice) {
  if (slice.ptr == nullptr) return std::nullopt;
  return std::string(reinterpret_cast<const char *>(slice.ptr), slice.len);
}

CemSlice slice(const std::string &value) {
  return CemSlice{reinterpret_cast<const uint8_t *>(value.data()), value.size()};
}

CemSlice slice(const std::optional<std::string> &value) {
  return value ? slice(*value) : CemSlice{nullptr, 0};
}

void settled(void *context, bool ok, CemSlice answer, double number) noexcept {
  std::unique_ptr<Settled> done(static_cast<Settled *>(context));
  (*done)(ok, text(answer), number);
}

using Keyed = Answer<std::vector<uint8_t>>;

/// Ends a key read: the key, or its failure's text, the typed failure record the open rejects with.
/// The library wipes the key it lent once this returns (docs/spec/storage/cipher.md, Key).
void keyed(void *context, bool ok, CemSlice answer, double) noexcept {
  std::unique_ptr<Keyed> done(static_cast<Keyed *>(context));
  if (!ok || answer.ptr == nullptr) return (*done)(text(answer).value_or("the slot failed"), {});
  (*done)(std::string(), std::vector<uint8_t>(answer.ptr, answer.ptr + answer.len));
}

/// Throws the failure a `cem_android_*` call wrote when it answered `false`.
void check(bool ok, CemBuffer &error) {
  if (ok) return;
  std::string reason = error.len > 0
                           ? std::string(reinterpret_cast<const char *>(error.ptr), error.len)
                           : std::string("the Android platform failed");
  cem_buffer_free(error);
  throw std::runtime_error(reason);
}

/// Hands `done` to `call` as its callback's context, which that callback frees once it ends the
/// operation. A call that answers `false` never calls it, so the context is freed here instead.
template <typename Context, typename Call>
void hand(Context done, Call call) {
  auto context = std::make_unique<Context>(std::move(done));
  CemBuffer error{nullptr, 0, 0};
  if (call(context.get(), &error)) {
    context.release();
    return;
  }
  check(false, error);
}

/// `hand` for an operation `settled` ends.
template <typename Call>
void start(Settled done, Call call) {
  hand<Settled>(std::move(done), call);
}

class AndroidPlatform final : public Platform {
 public:
  std::string resolve(const std::string &path) override {
    CemBuffer out{nullptr, 0, 0};
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_resolve(slice(path), &out, &error), error);
    std::string resolved(reinterpret_cast<const char *>(out.ptr), out.len);
    cem_buffer_free(out);
    return resolved;
  }

  Origin origin() override {
    void *assets = nullptr;
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_assets(&assets, &error), error);
    if (assets == nullptr) throw std::runtime_error("the application has no asset manager");
    return Origin{"", assets};
  }

  /// Android keeps no Keychain access group: `group` is iOS's alone.
  void key(const std::string &store, const std::optional<std::string> &, Keyed done) override {
    hand<Keyed>(std::move(done), [&](void *context, CemBuffer *error) {
      return cem_android_key(slice(store), context, keyed, error);
    });
  }

  void opened(uint64_t handle, const std::string &store,
              const std::optional<std::string> &) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_opened(handle, slice(store), &error), error);
  }

  void perform(uint64_t handle, const uint8_t *effects, size_t length) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_perform(handle, CemSlice{effects, length}, &error), error);
  }

  std::shared_ptr<void> closing(uint64_t handle) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_closing(handle, &error), error);
    return nullptr;
  }

  void exportFile(uint64_t handle, const std::string &, uint32_t op, uint64_t size,
                  std::optional<std::string> contentType,
                  Answer<std::optional<std::string>> done) override {
    start(
        [done](bool ok, std::optional<std::string> url, double) {
          if (!ok) return done(url.value_or(""), std::nullopt);
          done(std::string(), url);
        },
        [&](void *context, CemBuffer *error) {
          return cem_android_export_file(handle, op, size, slice(contentType), context, settled,
                                         error);
        });
  }

  void releaseFile(uint64_t handle, const std::string &url) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_release_file(handle, slice(url), &error), error);
  }

  void importBlob(uint64_t handle, const std::string &blobId, uint64_t offset, uint64_t size,
                  uint32_t op, uint32_t chunk, Done done) override {
    start([done](bool ok, std::optional<std::string> error,
                 double) { done(ok ? std::string() : error.value_or("")); },
          [&](void *context, CemBuffer *error) {
            return cem_android_import_blob(handle, slice(blobId), offset, size, op, chunk, context,
                                           settled, error);
          });
  }

  void exportBlob(uint64_t handle, const std::string &, uint32_t op, uint64_t size,
                  Answer<Blob> done) override {
    start(
        [done](bool ok, std::optional<std::string> answer, double length) {
          if (!ok) return done(answer.value_or(""), Blob{});
          Blob blob;
          if (length < 0) {
            blob.refused = answer.value_or("");
          } else if (answer) {
            blob.present = true;
            blob.id = *answer;
            blob.size = length;
          }
          done(std::string(), blob);
        },
        [&](void *context, CemBuffer *error) {
          return cem_android_export_blob(handle, op, size, context, settled, error);
        });
  }

  void slotClear(const std::string &store, const std::string &,
                 const std::optional<std::string> &, Done done) override {
    start([done](bool ok, std::optional<std::string> error,
                 double) { done(ok ? std::string() : error.value_or("")); },
          [&](void *context, CemBuffer *error) {
            return cem_android_slot_clear(slice(store), context, settled, error);
          });
  }

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  Memory memory() override {
    double values[2] = {0, 0};
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_memory(values, &error), error);
    return Memory{"VmRSS", values[0], values[1]};
  }
#endif
};

}  // namespace

std::shared_ptr<Platform> Platform::open() { return std::make_shared<AndroidPlatform>(); }

}  // namespace convex_embedded
