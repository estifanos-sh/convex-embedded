#include "NativeConvexEmbedded.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <exception>
#include <filesystem>
#include <functional>
#include <limits>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <random>
#include <set>
#include <stdexcept>
#include <utility>
#include <vector>

#include "ConvexEmbeddedBuffer.hpp"
#include "ConvexEmbeddedCodec.hpp"
#include "ConvexEmbeddedRows.h"
#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_host.h"

namespace facebook::react {

/// docs/spec/runtime/native.yaml, Confined
struct Unsettled;

struct Settler {
  std::shared_ptr<CallInvoker> invoker;
  std::shared_ptr<Unsettled> pending;
  std::optional<jsi::Function> resolve;
  std::optional<jsi::Function> reject;
};

/// docs/spec/runtime/native.yaml, Confined
struct Unsettled {
  std::set<std::shared_ptr<Settler>> states;
};

/// docs/spec/runtime/native.yaml, Named, Confined
struct Stores {
  std::mutex mutex;
  /// docs/spec/runtime/native.yaml, Leaked
  std::optional<std::map<uint32_t, uint64_t>> open{std::in_place};
  uint32_t named = 0;

  /// docs/spec/runtime/native.yaml, Named
  uint64_t find(uint32_t id) {
    std::lock_guard<std::mutex> guard(mutex);
    if (!open) return 0;
    auto found = open->find(id);
    return found == open->end() ? 0 : found->second;
  }
};

/// docs/spec/runtime/native.yaml, Confined
struct Listener {
  jsi::Function effects;
};

/// docs/spec/runtime/native.yaml, Confined
struct Listeners {
  std::set<std::shared_ptr<Listener>> held;
};

namespace {

using convex_embedded::Platform;

/// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/calls.yaml, Coded
std::string failed(const char *code, const std::string &message);

/// docs/spec/runtime/native.yaml, Failure
std::string failed(const std::string &message);

/// docs/spec/runtime/native.yaml, Failure; docs/spec/patterns.yaml, Contained
template <typename Body>
auto guarded(jsi::Runtime &rt, Body body) -> decltype(body()) {
  try {
    return body();
  } catch (const jsi::JSError &) {
    throw;
  } catch (const std::exception &error) {
    throw jsi::JSError(rt, failed(error.what()));
  } catch (...) {
    throw jsi::JSError(rt, failed("the module failed"));
  }
}

/// docs/spec/runtime/native.yaml, Owned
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

/// docs/spec/runtime/native.yaml, Once
class Settle {
 public:
  using Fill = std::function<jsi::Value(jsi::Runtime &)>;

  /// docs/spec/runtime/native.yaml, Module
  static jsi::Value promise(jsi::Runtime &rt, const std::shared_ptr<CallInvoker> &invoker,
                            const std::shared_ptr<Unsettled> &pending,
                            const std::function<void(Settle)> &start) {
    auto state = std::make_shared<Settler>();
    state->invoker = invoker;
    state->pending = pending;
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
    pending->states.insert(state);
    Settle settle(state);
    try {
      start(settle);
    } catch (const std::exception &error) {
      settle.reject(failed(error.what()));
    } catch (...) {
      settle.reject(failed("the module failed"));
    }
    return value;
  }

  void resolve(Fill fill) const {
    state_->invoker->invokeAsync([state = state_, fill = std::move(fill)](jsi::Runtime &rt) {
      if (!state->resolve) return;
      jsi::Function resolve = std::move(*state->resolve);
      jsi::Function reject = std::move(*state->reject);
      state->resolve.reset();
      state->reject.reset();
      state->pending->states.erase(state);
      try {
        resolve.call(rt, fill(rt));
      } catch (const jsi::JSError &error) {
        reject.call(rt, error.value());
      } catch (const std::exception &error) {
        reject.call(rt, raised(rt, failed(error.what())));
      } catch (...) {
        reject.call(rt, raised(rt, failed("the module failed")));
      }
    });
  }

  void reject(std::string message) const {
    state_->invoker->invokeAsync([state = state_, message = std::move(message)](jsi::Runtime &rt) {
      if (!state->reject) return;
      jsi::Function reject = std::move(*state->reject);
      state->resolve.reset();
      state->reject.reset();
      state->pending->states.erase(state);
      reject.call(rt, raised(rt, message));
    });
  }

  /// docs/spec/runtime/native.yaml, Failure
  static jsi::Value raised(jsi::Runtime &rt, const std::string &message) {
    return rt.global()
        .getPropertyAsFunction(rt, "Error")
        .callAsConstructor(rt, jsi::String::createFromUtf8(rt, message));
  }

  /// docs/spec/runtime/native.yaml, Failure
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
  explicit Settle(std::shared_ptr<Settler> state) : state_(std::move(state)) {}

  std::shared_ptr<Settler> state_;
};

using convex_embedded::Buffer;

void answered(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Settle> settle(static_cast<Settle *>(context));
  try {
    auto reply = std::make_shared<Reply>(buffer);
    settle->resolve([reply](jsi::Runtime &rt) -> jsi::Value {
      return jsi::ArrayBuffer(rt, reply);
    });
  } catch (const std::exception &error) {
    settle->reject(failed(error.what()));
  } catch (...) {
    settle->reject(failed("the module failed"));
  }
}

/// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/calls.yaml, Coded
std::string failed(const char *code, const std::string &message) {
  return convex_embedded::Buffer(cem_failure(code, message.c_str())).text();
}

/// docs/spec/runtime/native.yaml, Failure
std::string failed(const std::string &message) { return failed("EMBEDDED_RUNTIME", message); }

/// docs/spec/storage/cipher.md, Key; docs/spec/runtime/native.yaml, Failure
std::string storageFailed(const std::string &message) {
  return failed("EMBEDDED_STORAGE", message);
}

/// docs/spec/sync/keys.yaml, Slot
void wipe(std::vector<uint8_t> &bytes) noexcept {
  volatile uint8_t *at = bytes.data();
  for (size_t index = 0; index < bytes.size(); ++index) at[index] = 0;
}

/// docs/spec/runtime/native.yaml, Platform, Turn
struct StorePerformer {
  std::shared_ptr<CallInvoker> invoker;
  std::shared_ptr<Platform> platform;
  std::shared_ptr<Listeners> listeners;
  /// docs/spec/runtime/native.yaml, Owned
  std::shared_ptr<Listener> listener;
  /// docs/spec/runtime/native.yaml, Turn
  uint64_t handle = 0;

  /// docs/spec/runtime/native.yaml, Turn, Failure
  void fail(const char *prefix, const char *cause) noexcept {
    std::shared_ptr<Listener> held = listener;
    if (!held) return;
    std::string message = failed(std::string(prefix) + cause);
    try {
      invoker->invokeAsync([held, message = std::move(message)](jsi::Runtime &rt) {
        deliver(rt, *held, message);
      });
    } catch (...) {
      std::string prefixOnly = failed(prefix);
      try {
        invoker->invokeAsync([held, prefixOnly = std::move(prefixOnly)](jsi::Runtime &rt) {
          deliver(rt, *held, prefixOnly);
        });
      } catch (...) {
      }
    }
  }

  /// docs/spec/runtime/native.yaml, Turn, Failure
  static void deliver(jsi::Runtime &rt, Listener &listener, const std::string &message) noexcept {
    try {
      listener.effects.call(rt, Settle::raised(rt, message));
    } catch (...) {
    }
  }
};

/// docs/spec/runtime/native.yaml, Owned
std::shared_ptr<StorePerformer> performing(void *context) {
  return *static_cast<std::shared_ptr<StorePerformer> *>(context);
}

/// docs/spec/runtime/native.yaml, Turn
void perform(void *context, CemSlice effects) noexcept {
  std::shared_ptr<StorePerformer> self = performing(context);
  try {
    self->platform->perform(self->handle, effects.ptr, effects.len);
  } catch (const std::exception &error) {
    self->fail("a turn's effects could not be performed: ", error.what());
  } catch (...) {
    self->fail("a turn's effects could not be performed: ", "the module failed");
  }
}

/// docs/spec/runtime/native.yaml, Turn
void deliver(void *context, CemBuffer buffer) noexcept {
  std::shared_ptr<StorePerformer> self = performing(context);
  std::shared_ptr<Reply> reply;
  try {
    reply = std::make_shared<Reply>(buffer);
  } catch (...) {
    cem_buffer_free(buffer);
    self->fail("a turn's effects could not be handed to the application: ", "the module failed");
    return;
  }
  std::shared_ptr<Listener> listener = self->listener;
  if (!listener) return;
  try {
    self->invoker->invokeAsync([self, listener, reply](jsi::Runtime &rt) {
      try {
        listener->effects.call(rt, jsi::ArrayBuffer(rt, reply));
      } catch (const std::exception &error) {
        self->fail("a turn's effects could not be handed to the application: ", error.what());
      } catch (...) {
        self->fail("a turn's effects could not be handed to the application: ",
                   "the module failed");
      }
    });
  } catch (...) {
    self->fail("a turn's effects could not be handed to the application: ",
               "the module failed");
  }
}

/// docs/spec/runtime/native.yaml, Confined, Owned
void release(void *context) noexcept {
  try {
    std::unique_ptr<std::shared_ptr<StorePerformer>> owned(
        static_cast<std::shared_ptr<StorePerformer> *>(context));
    StorePerformer &self = **owned;
    std::shared_ptr<Listener> listener = std::move(self.listener);
    if (!listener) return;
    self.invoker->invokeAsync([listeners = self.listeners, listener](jsi::Runtime &) {
      listeners->held.erase(listener);
    });
  } catch (...) {
  }
}

/// docs/spec/runtime/native.yaml, Module
struct Opener {
  Settle settle;
  std::shared_ptr<Platform> platform;
  std::shared_ptr<Stores> stores;
  std::shared_ptr<StorePerformer> performing;
  std::string store;
  std::optional<std::string> group;
};

void discarded(void *, CemBuffer buffer) noexcept { cem_buffer_free(buffer); }

/// docs/spec/runtime/native.yaml, Closed
struct Withdrawn {
  std::shared_ptr<void> held;
  std::string failed;
};

Withdrawn withdraw(Platform &platform, uint64_t handle) {
  try {
    return Withdrawn{platform.closing(handle), std::string()};
  } catch (const std::exception &error) {
    return Withdrawn{nullptr, failed(error.what())};
  } catch (...) {
    return Withdrawn{nullptr, failed("the module failed")};
  }
}

void opened(void *context, uint64_t handle, CemBuffer error) noexcept {
  std::unique_ptr<Opener> opening(static_cast<Opener *>(context));
  try {
    Buffer refused(error);
    if (handle == 0) {
      opening->settle.reject(refused.empty()
                                 ? failed("the store rejected the path or could not open")
                                 : refused.text());
      return;
    }
    opening->performing->handle = handle;
    bool kept = false;
    uint32_t id = 0;
    {
      std::lock_guard<std::mutex> guard(opening->stores->mutex);
      if (opening->stores->open) {
        id = ++opening->stores->named;
        opening->stores->open->emplace(id, handle);
        kept = true;
      }
    }
    std::string failure =
        kept ? std::string() : failed("the module ended before the store opened");
    if (kept) {
      try {
        opening->platform->opened(handle, opening->store, opening->group);
      } catch (const std::exception &error) {
        failure = failed(error.what());
        std::lock_guard<std::mutex> guard(opening->stores->mutex);
        if (opening->stores->open) opening->stores->open->erase(id);
      } catch (...) {
        failure = failed("the module failed");
        std::lock_guard<std::mutex> guard(opening->stores->mutex);
        if (opening->stores->open) opening->stores->open->erase(id);
      }
    }
    if (!failure.empty()) {
      cem_close(handle, nullptr, discarded);
      opening->settle.reject(failure);
      return;
    }
    opening->settle.resolve([id](jsi::Runtime &) { return jsi::Value(static_cast<double>(id)); });
  } catch (const std::exception &error) {
    opening->settle.reject(failed(error.what()));
  } catch (...) {
    opening->settle.reject(failed("the module failed"));
  }
}

/// docs/spec/runtime/native.yaml, Cleared
struct Remover {
  Settle settle;
  std::shared_ptr<Platform> platform;
  std::string store;
  std::string name;
  std::optional<std::string> group;
};

/// docs/spec/storage/cipher.md, Key; docs/spec/runtime/native.yaml, Cleared
void removed(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Remover> removing(static_cast<Remover *>(context));
  try {
    std::string error = Buffer(buffer).text();
    if (!error.empty()) return removing->settle.reject(error);
    removing->platform->slotClear(
        removing->store, removing->name, removing->group,
        [settle = removing->settle](std::string error) {
          settle.end(error.empty()
                         ? error
                         : storageFailed("the store's slot could not be cleared: " + error));
        });
  } catch (const std::exception &failure) {
    removing->settle.reject(
        storageFailed(std::string("the store's slot could not be cleared: ") + failure.what()));
  } catch (...) {
    removing->settle.reject(
        storageFailed("the store's slot could not be cleared: the module failed"));
  }
}

/// docs/spec/runtime/native.yaml, Origin
constexpr const char *kIcuData = "icu.dat";

/// docs/spec/runtime/native.yaml, Origin
struct Placer {
  Settle settle;
  std::string root;
};

void placed(void *context, const CemPlacement *, CemBuffer buffer) noexcept {
  std::unique_ptr<Placer> placing(static_cast<Placer *>(context));
  try {
    placing->settle.end(Buffer(buffer).text(),
                        [root = placing->root](jsi::Runtime &rt) -> jsi::Value {
                          return jsi::String::createFromUtf8(rt, root);
                        });
  } catch (const std::exception &error) {
    placing->settle.reject(failed(error.what()));
  } catch (...) {
    placing->settle.reject(failed("the module failed"));
  }
}

/// docs/spec/runtime/native.yaml, Closed
struct Closer {
  Settle settle;
  Withdrawn withdrawn;
};

void closed(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Closer> closing(static_cast<Closer *>(context));
  try {
    std::string error = Buffer(buffer).text();
    closing->settle.end(error.empty() ? closing->withdrawn.failed : error);
  } catch (const std::exception &error) {
    closing->settle.reject(failed(error.what()));
  } catch (...) {
    closing->settle.reject(failed("the module failed"));
  }
}

/// docs/spec/runtime/native.yaml, Owned
template <typename T>
void *handOver(T context) {
  return std::make_unique<T>(std::move(context)).release();
}

/// docs/spec/patterns.yaml, Contained
template <typename T>
T whole(double value) {
  if (!(value >= 0 && value < std::ldexp(1.0, std::numeric_limits<T>::digits)) ||
      value != std::trunc(value)) {
    throw std::runtime_error("a number the module was given is not a whole number in range");
  }
  return static_cast<T>(value);
}

/// docs/spec/storage/cipher.md, Key
constexpr size_t kKeyLength = 32;

}  // namespace

NativeConvexEmbedded::NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker,
                                           std::shared_ptr<Platform> platform)
    : NativeConvexEmbeddedCxxSpec(std::move(jsInvoker)),
      platform_(std::move(platform)),
      pending_(std::make_shared<Unsettled>()),
      stores_(std::make_shared<Stores>()),
      listeners_(std::make_shared<Listeners>()) {
#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  // docs/spec/runtime/native.yaml, Memory
  methodMap_["memory"] = MethodMetadata{
      0, [](jsi::Runtime &rt, TurboModule &self, const jsi::Value *, size_t) -> jsi::Value {
        return static_cast<NativeConvexEmbedded &>(self).memory(rt);
      }};
  methodMap_["hold"] = MethodMetadata{
      0, [](jsi::Runtime &rt, TurboModule &self, const jsi::Value *, size_t) -> jsi::Value {
        static_cast<NativeConvexEmbedded &>(self).hold(rt);
        return jsi::Value::undefined();
      }};
  methodMap_["resume"] = MethodMetadata{
      0, [](jsi::Runtime &rt, TurboModule &self, const jsi::Value *, size_t) -> jsi::Value {
        static_cast<NativeConvexEmbedded &>(self).resume(rt);
        return jsi::Value::undefined();
      }};
#endif
}

// docs/spec/runtime/native.yaml, Leaked
NativeConvexEmbedded::~NativeConvexEmbedded() {
  for (const auto &listener : listeners_->held) new std::shared_ptr<Listener>(listener);
  listeners_->held.clear();
  for (const auto &state : pending_->states) {
    if (state->resolve) new jsi::Function(std::move(*state->resolve));
    if (state->reject) new jsi::Function(std::move(*state->reject));
    state->resolve.reset();
    state->reject.reset();
  }
  pending_->states.clear();

  std::optional<std::map<uint32_t, uint64_t>> open;
  {
    std::lock_guard<std::mutex> guard(stores_->mutex);
    open.swap(stores_->open);
  }
  if (!open) return;
  for (const auto &[id, handle] : *open) {
    withdraw(*platform_, handle);
    cem_close(handle, nullptr, discarded);
  }
}

#ifdef __ANDROID__
NativeConvexEmbedded::NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker)
    : NativeConvexEmbedded(std::move(jsInvoker), Platform::open()) {}
#endif

void NativeConvexEmbedded::admit(jsi::Runtime &rt, std::string bridge, std::string wire,
                                 std::string storage) {
  guarded(rt, [&] {
    Buffer error;
    if (!cem_admit(bridge.c_str(), wire.c_str(), storage.c_str(), error.out()))
      throw jsi::JSError(rt, error.empty() ? failed("the module was not admitted") : error.text());
  });
}

// docs/spec/runtime/host.yaml, Selected
std::string NativeConvexEmbedded::named(const std::string &resolved) {
  std::error_code error;
  std::filesystem::path directory = std::filesystem::weakly_canonical(
      std::filesystem::path(platform_->resolve("store")).parent_path(), error);
  std::filesystem::path store =
      error ? std::filesystem::path() : std::filesystem::weakly_canonical(resolved, error);
  if (error)
    throw std::runtime_error(
        storageFailed("the store's path could not be resolved: " + error.message()));
  return store.lexically_relative(directory).generic_string();
}

jsi::Value NativeConvexEmbedded::open(jsi::Runtime &rt, std::string path, std::string,
                                      std::string defaultIdentityKey, jsi::Object performer,
                                      std::optional<std::string> keychainAccessGroup) {
  return guarded(rt, [&]() -> jsi::Value {
    auto listener = std::make_shared<Listener>(
        Listener{performer.getPropertyAsFunction(rt, "effects")});
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      std::string resolved = platform_->resolve(path);
      std::string name = named(resolved);
      listeners_->held.insert(listener);
      auto performing = std::make_shared<StorePerformer>();
      performing->invoker = jsInvoker_;
      performing->platform = platform_;
      performing->listeners = listeners_;
      performing->listener = listener;
      CemPerformer table{
          .context = std::make_unique<std::shared_ptr<StorePerformer>>(performing).release(),
          .perform = perform,
          .app = deliver,
          .release = release,
      };
      auto opening = std::make_shared<Opener>(
          Opener{settle, platform_, stores_, performing, resolved, keychainAccessGroup});
      // docs/spec/runtime/native.yaml, Failure
      auto refuse = [settle, context = table.context](const std::string &record) {
        release(context);
        settle.reject(record);
      };
      // docs/spec/storage/cipher.md, Key
      try {
        platform_->key(resolved, keychainAccessGroup,
                       [resolved, name, defaultIdentityKey, table, opening, refuse](
                           std::string error, std::vector<uint8_t> key) {
                         if (!error.empty()) return refuse(error);
                         if (key.size() != kKeyLength) {
                           wipe(key);
                           return refuse(storageFailed("the store's slot holds no 32-byte key"));
                         }
                         cem_open_path(resolved.c_str(), name.c_str(),
                                       defaultIdentityKey.c_str(), key.data(), &table,
                                       handOver(*opening), opened);
                         wipe(key);
                       });
      } catch (const std::exception &error) {
        refuse(storageFailed(std::string("the store's slot could not be read: ") + error.what()));
      } catch (...) {
        refuse(storageFailed("the store's slot could not be read: the module failed"));
      }
    });
  });
}

jsi::Value NativeConvexEmbedded::remove(jsi::Runtime &rt, std::string path,
                                        std::optional<std::string> keychainAccessGroup) {
  return guarded(rt, [&] {
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      std::string resolved = platform_->resolve(path);
      std::string name = Buffer(cem_store_slot(named(resolved).c_str())).text();
      if (name.empty()) return settle.reject(storageFailed("the store's path names no slot"));
      cem_delete_path(resolved.c_str(),
                      handOver(Remover{settle, platform_, resolved, std::move(name),
                                       std::move(keychainAccessGroup)}),
                      removed);
    });
  });
}

jsi::Value NativeConvexEmbedded::call(jsi::Runtime &rt, double handle, jsi::Object request) {
  return guarded(rt, [&] {
    auto [bytes, length] = convex_embedded::viewed(rt, request);
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      uint64_t store = stores_->find(whole<uint32_t>(handle));
      cem_call(store, bytes, length, handOver(Settle(settle)), answered);
    });
  });
}

void NativeConvexEmbedded::give(jsi::Runtime &rt, double handle, jsi::Object inputs) {
  guarded(rt, [&] {
    auto [bytes, length] = convex_embedded::viewed(rt, inputs);
    uint64_t store = stores_->find(whole<uint32_t>(handle));
    Buffer error;
    cem_give(store, bytes, length, error.out());
    if (!error.empty()) throw jsi::JSError(rt, error.text());
  });
}

jsi::Object NativeConvexEmbedded::value(jsi::Runtime &rt, jsi::Object encoded,
                                        jsi::Object commitTs, std::string marker) {
  return guarded(rt, [&] { return convex_embedded::value(rt, encoded, commitTs, marker); });
}

jsi::Value NativeConvexEmbedded::place(jsi::Runtime &rt, std::string dir, std::string manifest,
                                       std::string icu) {
  return guarded(rt, [&] {
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      std::string resolved = platform_->resolve(dir);
      convex_embedded::Origin origin = platform_->origin();
      std::array<CemFile, 2> renamed{CemFile{"manifest", manifest.c_str()},
                                     CemFile{icu.c_str(), kIcuData}};
      std::string root = (std::filesystem::path(resolved) / "manifest").string();
      cem_place(resolved.c_str(), renamed.data(), renamed.size(), origin.dir.c_str(), origin.assets,
                handOver(Placer{settle, std::move(root)}), placed);
    });
  });
}

jsi::String NativeConvexEmbedded::resolve(jsi::Runtime &rt, std::string path) {
  return guarded(rt, [&] { return jsi::String::createFromUtf8(rt, platform_->resolve(path)); });
}

void NativeConvexEmbedded::random(jsi::Runtime &rt, jsi::Object view) {
  guarded(rt, [&] {
    auto [bytes, length] = convex_embedded::viewed(rt, view);
    std::random_device source;
    for (size_t offset = 0; offset < length; offset += sizeof(uint32_t)) {
      uint32_t word = source();
      std::memcpy(bytes + offset, &word, std::min(sizeof word, length - offset));
    }
  });
}

jsi::Value NativeConvexEmbedded::exportFile(jsi::Runtime &rt, double handle, std::string key,
                                            double op, double size,
                                            std::optional<std::string> contentType) {
  return guarded(rt, [&] {
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      platform_->exportFile(
          stores_->find(whole<uint32_t>(handle)), key, whole<uint32_t>(op), whole<uint64_t>(size),
          std::move(contentType),
          [settle](std::string error, std::optional<std::string> url) {
            settle.end(error, [url](jsi::Runtime &rt) -> jsi::Value {
              return url ? jsi::Value(jsi::String::createFromUtf8(rt, *url)) : jsi::Value::null();
            });
          });
    });
  });
}

void NativeConvexEmbedded::releaseFile(jsi::Runtime &rt, double handle, std::string url) {
  guarded(rt, [&] { platform_->releaseFile(stores_->find(whole<uint32_t>(handle)), url); });
}

jsi::Value NativeConvexEmbedded::importBlob(jsi::Runtime &rt, double handle, std::string blobId,
                                            double offset, double size, double op, double chunk) {
  return guarded(rt, [&] {
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      platform_->importBlob(stores_->find(whole<uint32_t>(handle)), blobId, whole<uint64_t>(offset),
                            whole<uint64_t>(size), whole<uint32_t>(op), whole<uint32_t>(chunk),
                            [settle](std::string error) { settle.end(error); });
    });
  });
}

jsi::Value NativeConvexEmbedded::exportBlob(jsi::Runtime &rt, double handle, std::string key,
                                            double op, double size) {
  return guarded(rt, [&] {
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      platform_->exportBlob(
          stores_->find(whole<uint32_t>(handle)), key, whole<uint32_t>(op), whole<uint64_t>(size),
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
  });
}

jsi::Value NativeConvexEmbedded::close(jsi::Runtime &rt, double handle) {
  return guarded(rt, [&] {
    return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
      uint32_t id = whole<uint32_t>(handle);
      uint64_t store = 0;
      {
        std::lock_guard<std::mutex> guard(stores_->mutex);
        if (stores_->open) {
          auto found = stores_->open->find(id);
          if (found != stores_->open->end()) {
            store = found->second;
            stores_->open->erase(found);
          }
        }
      }
      Withdrawn withdrawn = withdraw(*platform_, store);
      cem_close(store, handOver(Closer{settle, std::move(withdrawn)}), closed);
    });
  });
}

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
jsi::Object NativeConvexEmbedded::memory(jsi::Runtime &rt) {
  convex_embedded::Memory memory = platform_->memory();
  jsi::Object answer(rt);
  answer.setProperty(rt, "measure", jsi::String::createFromUtf8(rt, memory.measure));
  answer.setProperty(rt, "current", memory.current);
  answer.setProperty(rt, "peak", memory.peak);
  uint64_t counts[8] = {0, 0, 0, 0, 0, 0, 0, 0};
  cem_tally(&counts);
  jsi::Array tally(rt, 8);
  for (size_t at = 0; at < 8; at++) tally.setValueAtIndex(rt, at, static_cast<double>(counts[at]));
  answer.setProperty(rt, "tally", tally);
  return answer;
}

void NativeConvexEmbedded::hold(jsi::Runtime &) { cem_gate(true); }

void NativeConvexEmbedded::resume(jsi::Runtime &) { cem_gate(false); }
#endif

}  // namespace facebook::react
