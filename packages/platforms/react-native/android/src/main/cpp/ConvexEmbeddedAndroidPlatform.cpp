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

using Slotted = Answer<std::optional<std::vector<uint8_t>>>;

/// Ends a slot read: its seed, none for an empty slot, or its failure's text. The library wipes the
/// seed it lent once this returns (docs/spec/sync/keys.yaml, Slot).
void slotted(void *context, bool ok, CemSlice answer, double) noexcept {
  std::unique_ptr<Slotted> done(static_cast<Slotted *>(context));
  if (!ok) {
    (*done)(text(answer).value_or("the slot failed"), std::nullopt);
  } else if (answer.ptr == nullptr) {
    (*done)(std::string(), std::nullopt);
  } else {
    (*done)(std::string(), std::vector<uint8_t>(answer.ptr, answer.ptr + answer.len));
  }
}

void fetched(void *context, CemSlice error, const CemFetchReply *reply) noexcept {
  std::unique_ptr<Answer<Fetched>> done(static_cast<Answer<Fetched> *>(context));
  if (reply == nullptr) {
    (*done)(text(error).value_or("the fetch failed"), Fetched{});
    return;
  }
  Fetched answer;
  answer.status = static_cast<int>(reply->status);
  answer.statusText = text(reply->status_text).value_or("");
  for (size_t at = 0; at < reply->headers_len; at++) {
    answer.headers.emplace_back(text(reply->headers[at].name).value_or(""),
                                text(reply->headers[at].value).value_or(""));
  }
  answer.body = text(reply->body).value_or("");
  answer.url = text(reply->url).value_or("");
  (*done)(std::string(), std::move(answer));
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

std::vector<CemHeader> headers(const Headers &values) {
  std::vector<CemHeader> out;
  out.reserve(values.size());
  for (const auto &[name, value] : values) out.push_back({slice(name), slice(value)});
  return out;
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

  void opened(uint64_t handle) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_opened(handle, &error), error);
  }

  std::shared_ptr<void> closing(uint64_t handle) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_closing(handle, &error), error);
    return nullptr;
  }

  void socketOpen(uint64_t handle, uint32_t id, const std::string &url, const Headers &values,
                  Done opened) override {
    std::vector<CemHeader> named = headers(values);
    start([opened](bool ok, std::optional<std::string> error,
                   double) { opened(ok ? std::string() : error.value_or("")); },
          [&](void *context, CemBuffer *error) {
            return cem_android_socket_open(handle, id, slice(url), named.data(), named.size(),
                                           context, settled, error);
          });
  }

  /// The platform settles `ok` for the deployment's close frame, `number` its code.
  void socketGone(uint64_t handle, uint32_t id, Gone gone) override {
    start([gone](bool framed, std::optional<std::string> reason, double code) {
            bool coded = framed && code >= 0 && code <= 0xFFFF;
            gone(coded ? std::optional<uint32_t>(static_cast<uint32_t>(code)) : std::nullopt,
                 reason.value_or(""));
          },
          [&](void *context, CemBuffer *error) {
            return cem_android_socket_gone(handle, id, context, settled, error);
          });
  }

  void socketSend(uint64_t handle, uint32_t id, const std::string &message) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_socket_send(handle, id, slice(message), &error), error);
  }

  void socketClose(uint64_t handle, uint32_t id, int code, const std::string &reason) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_socket_close(handle, id, code, slice(reason), &error), error);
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

  void upload(uint64_t handle, const std::string &url, std::optional<std::string> contentType,
              uint32_t op, uint64_t size, Answer<Upload> done) override {
    start(
        [done](bool ok, std::optional<std::string> body, double status) {
          if (!ok) return done(body.value_or(""), Upload{});
          done(std::string(), Upload{static_cast<int>(status), body.value_or("")});
        },
        [&](void *context, CemBuffer *error) {
          return cem_android_upload(handle, slice(url), slice(contentType), op, size, context,
                                    settled, error);
        });
  }

  void download(uint64_t handle, const std::string &url, uint32_t op, uint32_t chunk,
                Answer<int> done) override {
    start(
        [done](bool ok, std::optional<std::string> error, double status) {
          if (!ok) return done(error.value_or(""), 0);
          done(std::string(), static_cast<int>(status));
        },
        [&](void *context, CemBuffer *error) {
          return cem_android_download(handle, slice(url), op, chunk, context, settled, error);
        });
  }

  void cancelDownload(uint64_t handle, uint32_t op) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_cancel_download(handle, op, &error), error);
  }

  void advertise(uint64_t handle, const std::vector<uint8_t> &key, uint32_t port) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_advertise(handle, CemSlice{key.data(), key.size()}, port, &error), error);
  }

  void browse(uint64_t handle, const std::vector<uint8_t> &add,
              const std::vector<uint8_t> &drop) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_browse(handle, CemSlice{add.data(), add.size()},
                             CemSlice{drop.data(), drop.size()}, &error),
          error);
  }

  void unadvertise(uint64_t handle) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_unadvertise(handle, &error), error);
  }

  void fetch(const std::string &method, const std::string &url, const Headers &values,
             std::optional<std::string> body, Answer<Fetched> done) override {
    std::vector<CemHeader> named = headers(values);
    CemFetchRequest request{slice(url), slice(method), named.data(), named.size(), slice(body)};
    hand<Answer<Fetched>>(std::move(done), [&](void *context, CemBuffer *error) {
      return cem_android_fetch(&request, context, fetched, error);
    });
  }

  /// Android keeps no Keychain access group: `group` is iOS's alone.
  void slotRead(const std::string &store, const std::string &name, bool synced,
                const std::optional<std::string> &, std::optional<uint32_t> count,
                Slotted done) override {
    hand<Slotted>(std::move(done), [&](void *context, CemBuffer *error) {
      return cem_android_slot_read(slice(store), slice(name), synced, count ? &*count : nullptr,
                                   context, slotted, error);
    });
  }

  void slotFill(const std::string &store, const std::string &name, bool synced,
                const std::optional<std::string> &, const std::vector<uint8_t> &secret,
                std::optional<uint32_t> count, Done done) override {
    start([done](bool ok, std::optional<std::string> error,
                 double) { done(ok ? std::string() : error.value_or("")); },
          [&](void *context, CemBuffer *error) {
            return cem_android_slot_fill(slice(store), slice(name), synced,
                                         CemSlice{secret.data(), secret.size()},
                                         count ? &*count : nullptr, context, settled, error);
          });
  }

  void slotMark(const std::string &store, const std::string &name, uint32_t count,
                Done done) override {
    start([done](bool ok, std::optional<std::string> error,
                 double) { done(ok ? std::string() : error.value_or("")); },
          [&](void *context, CemBuffer *error) {
            return cem_android_slot_mark(slice(store), slice(name), count, context, settled,
                                         error);
          });
  }

  void slotEmpty(const std::string &store, const std::string &name, bool synced,
                 const std::optional<std::string> &, Done done) override {
    start([done](bool ok, std::optional<std::string> error,
                 double) { done(ok ? std::string() : error.value_or("")); },
          [&](void *context, CemBuffer *error) {
            return cem_android_slot_empty(slice(store), slice(name), synced, context, settled,
                                          error);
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

  void hold(bool closed) override {
    CemBuffer error{nullptr, 0, 0};
    check(cem_android_hold(closed, &error), error);
  }
#endif
};

}  // namespace

std::shared_ptr<Platform> Platform::open() { return std::make_shared<AndroidPlatform>(); }

}  // namespace convex_embedded
