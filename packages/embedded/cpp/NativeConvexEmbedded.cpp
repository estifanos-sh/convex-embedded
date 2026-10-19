#include "NativeConvexEmbedded.h"

#include <algorithm>
#include <cstring>
#include <exception>
#include <random>
#include <stdexcept>
#include <thread>
#include <vector>

#include "ConvexEmbeddedRows.h"
#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_mobile.h"

namespace facebook::react {

namespace {

using convex_embedded::Platform;

/// A reply the library answered, the bytes of the `ArrayBuffer` JavaScript reads it from, freed by
/// the library once the runtime collects that buffer.
class Reply final : public jsi::MutableBuffer {
 public:
  explicit Reply(CemBuffer buffer) : buffer_(buffer) {}
  ~Reply() override { cem_buffer_free(buffer_); }
  Reply(const Reply &) = delete;
  Reply &operator=(const Reply &) = delete;
  size_t size() const override { return buffer_.len; }
  uint8_t *data() override { return buffer_.ptr; }

 private:
  CemBuffer buffer_;
};

/// One promise's two ends, settled from whichever thread finished the work. The runtime's
/// functions are touched, and freed, only inside the call invoker's task on the JavaScript thread.
class Settle {
 public:
  using Fill = std::function<jsi::Value(jsi::Runtime &)>;

  /// A new promise, handed its `Settle` through `start` before it is returned.
  static jsi::Value promise(jsi::Runtime &rt, const std::shared_ptr<CallInvoker> &invoker,
                            const std::function<void(Settle)> &start) {
    auto state = std::make_shared<State>();
    state->invoker = invoker;
    jsi::Function executor = jsi::Function::createFromHostFunction(
        rt, jsi::PropNameID::forAscii(rt, "settle"), 2,
        [state](jsi::Runtime &rt, const jsi::Value &, const jsi::Value *args,
                size_t) -> jsi::Value {
          state->resolve.emplace(args[0].asObject(rt).asFunction(rt));
          state->reject.emplace(args[1].asObject(rt).asFunction(rt));
          return jsi::Value::undefined();
        });
    jsi::Value value = rt.global()
                           .getPropertyAsFunction(rt, "Promise")
                           .callAsConstructor(rt, executor);
    start(Settle(state));
    return value;
  }

  void resolve(Fill fill) const {
    state_->invoker->invokeAsync([state = state_, fill = std::move(fill)](jsi::Runtime &rt) {
      if (!state->resolve) return;
      jsi::Function resolve = std::move(*state->resolve);
      jsi::Function reject = std::move(*state->reject);
      state->resolve.reset();
      state->reject.reset();
      try {
        resolve.call(rt, fill(rt));
      } catch (const jsi::JSError &error) {
        reject.call(rt, error.value());
      }
    });
  }

  void reject(std::string message) const {
    state_->invoker->invokeAsync([state = state_, message = std::move(message)](jsi::Runtime &rt) {
      if (!state->reject) return;
      jsi::Function reject = std::move(*state->reject);
      state->resolve.reset();
      state->reject.reset();
      jsi::Value error = rt.global()
                             .getPropertyAsFunction(rt, "Error")
                             .callAsConstructor(rt, jsi::String::createFromUtf8(rt, message));
      reject.call(rt, error);
    });
  }

  /// Ends the promise with `error` when it is not empty, else with `fill`'s value.
  void end(const std::string &error, Fill fill) const {
    if (error.empty()) {
      resolve(std::move(fill));
    } else {
      reject(error);
    }
  }

  void end(const std::string &error) const {
    end(error, [](jsi::Runtime &) { return jsi::Value::undefined(); });
  }

 private:
  struct State {
    std::shared_ptr<CallInvoker> invoker;
    std::optional<jsi::Function> resolve;
    std::optional<jsi::Function> reject;
  };

  explicit Settle(std::shared_ptr<State> state) : state_(std::move(state)) {}

  std::shared_ptr<State> state_;
};

/// The library's failure text, freed.
std::string consume(CemBuffer &buffer, const char *fallback) {
  std::string text = buffer.len > 0 ? std::string(reinterpret_cast<const char *>(buffer.ptr), buffer.len)
                                    : std::string(fallback);
  cem_buffer_free(buffer);
  buffer = CemBuffer{nullptr, 0, 0};
  return text;
}

void answered(void *context, CemBuffer buffer) {
  std::unique_ptr<Settle> settle(static_cast<Settle *>(context));
  auto reply = std::make_shared<Reply>(buffer);
  settle->resolve([reply](jsi::Runtime &rt) -> jsi::Value { return jsi::ArrayBuffer(rt, reply); });
}

uint64_t whole(double value) { return static_cast<uint64_t>(value); }
uint32_t small(double value) { return static_cast<uint32_t>(value); }

convex_embedded::Headers headersOf(jsi::Runtime &rt, const jsi::Object &object) {
  convex_embedded::Headers headers;
  jsi::Array names = object.getPropertyNames(rt);
  for (size_t index = 0; index < names.size(rt); index++) {
    jsi::String name = names.getValueAtIndex(rt, index).asString(rt);
    headers.emplace_back(name.utf8(rt), object.getProperty(rt, name).asString(rt).utf8(rt));
  }
  return headers;
}

}  // namespace

NativeConvexEmbedded::NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker,
                                           std::shared_ptr<Platform> platform)
    : NativeConvexEmbeddedCxxSpec(std::move(jsInvoker)), platform_(std::move(platform)) {}

#ifdef __ANDROID__
NativeConvexEmbedded::NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker)
    : NativeConvexEmbedded(std::move(jsInvoker), Platform::open()) {}
#endif

std::string NativeConvexEmbedded::bridgeContractId(jsi::Runtime &) {
  return cem_bridge_contract_id();
}

std::string NativeConvexEmbedded::wireContractId(jsi::Runtime &) { return cem_wire_contract_id(); }

std::string NativeConvexEmbedded::storageBindingContractId(jsi::Runtime &) {
  return cem_storage_binding_contract_id();
}

jsi::Value NativeConvexEmbedded::open(jsi::Runtime &rt, std::string path, std::string selectorKey,
                                      std::string defaultIdentityKey) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    std::thread([platform = platform_, settle, path = std::move(path),
                 selectorKey = std::move(selectorKey),
                 defaultIdentityKey = std::move(defaultIdentityKey)] {
      try {
        std::string resolved = platform->resolve(path);
        CemBuffer error{nullptr, 0, 0};
        uint64_t handle =
            cem_open_path(resolved.c_str(), selectorKey.c_str(), defaultIdentityKey.c_str(), &error);
        if (handle == 0) {
          settle.reject(consume(error, "Rust storage rejected the database path or could not open it."));
          return;
        }
        cem_buffer_free(error);
        platform->opened(handle);
        settle.resolve([handle](jsi::Runtime &) { return jsi::Value(static_cast<double>(handle)); });
      } catch (const std::exception &error) {
        settle.reject(error.what());
      }
    }).detach();
  });
}

jsi::Value NativeConvexEmbedded::remove(jsi::Runtime &rt, std::string path) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    std::thread([platform = platform_, settle, path = std::move(path)] {
      try {
        std::string resolved = platform->resolve(path);
        CemBuffer failure = cem_delete_path(resolved.c_str());
        if (failure.len == 0) {
          cem_buffer_free(failure);
          settle.end(std::string());
        } else {
          settle.reject(consume(failure, "Rust storage could not delete the database."));
        }
      } catch (const std::exception &error) {
        settle.reject(error.what());
      }
    }).detach();
  });
}

jsi::Value NativeConvexEmbedded::call(jsi::Runtime &rt, double handle, jsi::Object request) {
  auto [bytes, length] = convex_embedded::viewed(rt, request);
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    cem_call(whole(handle), bytes, length, new Settle(settle), answered);
  });
}

jsi::Object NativeConvexEmbedded::docs(jsi::Runtime &rt, std::string names, jsi::Object rows,
                                       jsi::Object commitTs) {
  return convex_embedded::docs(rt, names, rows, commitTs);
}

void NativeConvexEmbedded::random(jsi::Runtime &rt, jsi::Object view) {
  auto [bytes, length] = convex_embedded::viewed(rt, view);
  std::random_device source;
  for (size_t offset = 0; offset < length; offset += sizeof(uint32_t)) {
    uint32_t word = source();
    std::memcpy(bytes + offset, &word, std::min(sizeof word, length - offset));
  }
}

jsi::Value NativeConvexEmbedded::socketOpen(jsi::Runtime &rt, double handle, double id,
                                            std::string url, jsi::Object headers) {
  convex_embedded::Headers fields = headersOf(rt, headers);
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->socketOpen(whole(handle), small(id), url, fields,
                          [settle](std::string error) { settle.end(error); });
  });
}

jsi::Value NativeConvexEmbedded::socketGone(jsi::Runtime &rt, double handle, double id) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->socketGone(whole(handle), small(id), [settle](std::string reason) {
      settle.resolve([reason](jsi::Runtime &rt) -> jsi::Value {
        return jsi::String::createFromUtf8(rt, reason);
      });
    });
  });
}

void NativeConvexEmbedded::socketSend(jsi::Runtime &, double handle, double id,
                                      std::string message) {
  platform_->socketSend(whole(handle), small(id), message);
}

void NativeConvexEmbedded::socketClose(jsi::Runtime &, double handle, double id, double code,
                                       std::string reason) {
  platform_->socketClose(whole(handle), small(id), static_cast<int>(code), reason);
}

jsi::Value NativeConvexEmbedded::exportFile(jsi::Runtime &rt, double handle, std::string key,
                                            double op, double size,
                                            std::optional<std::string> contentType) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->exportFile(
        whole(handle), key, small(op), whole(size), std::move(contentType),
        [settle](std::string error, std::optional<std::string> url) {
          settle.end(error, [url](jsi::Runtime &rt) -> jsi::Value {
            return url ? jsi::Value(jsi::String::createFromUtf8(rt, *url)) : jsi::Value::null();
          });
        });
  });
}

void NativeConvexEmbedded::releaseFile(jsi::Runtime &, double handle, std::string url) {
  platform_->releaseFile(whole(handle), url);
}

jsi::Value NativeConvexEmbedded::importBlob(jsi::Runtime &rt, double handle, std::string blobId,
                                            double offset, double size, double op, double chunk) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->importBlob(whole(handle), blobId, whole(offset), whole(size), small(op),
                          small(chunk), [settle](std::string error) { settle.end(error); });
  });
}

jsi::Value NativeConvexEmbedded::exportBlob(jsi::Runtime &rt, double handle, std::string key,
                                            double op, double size) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->exportBlob(
        whole(handle), key, small(op), whole(size),
        [settle](std::string error, convex_embedded::Blob blob) {
          settle.end(error, [blob](jsi::Runtime &rt) -> jsi::Value {
            if (!blob.refused.empty()) {
              jsi::Object refusal(rt);
              refusal.setProperty(rt, "refused", jsi::String::createFromUtf8(rt, blob.refused));
              return refusal;
            }
            if (!blob.present) return jsi::Value::null();
            jsi::Object answer(rt);
            answer.setProperty(rt, "blobId", jsi::String::createFromUtf8(rt, blob.id));
            answer.setProperty(rt, "size", blob.size);
            return answer;
          });
        });
  });
}

jsi::Value NativeConvexEmbedded::upload(jsi::Runtime &rt, double handle, std::string uploadUrl,
                                        std::optional<std::string> contentType, double op,
                                        double size) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->upload(whole(handle), uploadUrl, std::move(contentType), small(op), whole(size),
                      [settle](std::string error, convex_embedded::Upload upload) {
                        settle.end(error, [upload](jsi::Runtime &rt) -> jsi::Value {
                          jsi::Object answer(rt);
                          answer.setProperty(rt, "status", upload.status);
                          answer.setProperty(rt, "body",
                                             jsi::String::createFromUtf8(rt, upload.body));
                          return answer;
                        });
                      });
  });
}

jsi::Value NativeConvexEmbedded::download(jsi::Runtime &rt, double handle, std::string url,
                                          double op, double chunk) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    platform_->download(whole(handle), url, small(op), small(chunk),
                        [settle](std::string error, int status) {
                          settle.end(error, [status](jsi::Runtime &) { return jsi::Value(status); });
                        });
  });
}

void NativeConvexEmbedded::abortDownloads(jsi::Runtime &, double handle) {
  platform_->abortDownloads(whole(handle));
}

jsi::Value NativeConvexEmbedded::close(jsi::Runtime &rt, double handle) {
  return Settle::promise(rt, jsInvoker_, [&](Settle settle) {
    std::thread([platform = platform_, settle, handle = whole(handle)] {
      platform->closing(handle);
      CemBuffer failure = cem_close(handle);
      if (failure.len == 0) {
        cem_buffer_free(failure);
        settle.end(std::string());
      } else {
        settle.reject(consume(failure, "Rust storage could not close the database."));
      }
    }).detach();
  });
}

jsi::Object NativeConvexEmbedded::memory(jsi::Runtime &rt) {
  convex_embedded::Memory memory = platform_->memory();
  jsi::Object answer(rt);
  answer.setProperty(rt, "measure", jsi::String::createFromUtf8(rt, memory.measure));
  answer.setProperty(rt, "current", memory.current);
  answer.setProperty(rt, "peak", memory.peak);
  return answer;
}

void NativeConvexEmbedded::hold(jsi::Runtime &) { platform_->hold(true); }

void NativeConvexEmbedded::release(jsi::Runtime &) { platform_->hold(false); }

}  // namespace facebook::react
