#include "NativeConvexEmbedded.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <filesystem>
#include <functional>
#include <memory>
#include <mutex>
#include <optional>
#include <random>
#include <map>
#include <set>
#include <stdexcept>
#include <utility>
#include <vector>

#include "ConvexEmbeddedBuffer.hpp"
#include "ConvexEmbeddedPerformed.hpp"
#include "ConvexEmbeddedRows.h"
#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_host.h"

namespace facebook::react {

/// One promise's two ends, kept until it settles. They are touched, and freed, only inside the
/// call invoker's task on the JavaScript thread.
struct Unsettled;

struct Settler {
  std::shared_ptr<CallInvoker> invoker;
  std::shared_ptr<Unsettled> pending;
  std::optional<jsi::Function> resolve;
  std::optional<jsi::Function> reject;
};

/// The promises still waiting on native work. Only the JavaScript thread touches it.
struct Unsettled {
  std::set<std::shared_ptr<Settler>> states;
};

/// The stores this module opened and JavaScript has not closed, by the number JavaScript names
/// each by: a library handle is a 64-bit number, which a JavaScript number cannot hold whole. Opens
/// settle from the library's thread, so it is locked; `ended` is set once the module is gone.
struct Stores {
  std::mutex mutex;
  std::map<uint32_t, uint64_t> open;
  uint32_t named = 0;
  bool ended = false;

  /// The library handle of the store JavaScript names `id`, or 0 for none.
  uint64_t find(double id) {
    std::lock_guard<std::mutex> guard(mutex);
    auto found = open.find(static_cast<uint32_t>(id));
    return found == open.end() ? 0 : found->second;
  }
};

/// What JavaScript performs for one store: each turn's application effects. Made, called and
/// destroyed on the JavaScript thread alone.
struct Listener {
  jsi::Function effects;
};

/// The listeners of the stores whose performers the library still holds. Only the JavaScript
/// thread touches it.
struct Listeners {
  std::set<std::shared_ptr<Listener>> held;
};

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

/// One promise's two ends, settled from whichever thread finished the work.
class Settle {
 public:
  using Fill = std::function<jsi::Value(jsi::Runtime &)>;

  /// A new promise, handed its `Settle` through `start` before it is returned.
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
      state->pending->states.erase(state);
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
      state->pending->states.erase(state);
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
  explicit Settle(std::shared_ptr<Settler> state) : state_(std::move(state)) {}

  std::shared_ptr<Settler> state_;
};

/// The library's failure text, freed.
std::string consume(CemBuffer &buffer, const char *fallback) {
  std::string text = buffer.len > 0 ? std::string(reinterpret_cast<const char *>(buffer.ptr), buffer.len)
                                    : std::string(fallback);
  cem_buffer_free(buffer);
  buffer = CemBuffer{nullptr, 0, 0};
  return text;
}

void answered(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Settle> settle(static_cast<Settle *>(context));
  auto reply = std::make_shared<Reply>(buffer);
  settle->resolve([reply](jsi::Runtime &rt) -> jsi::Value { return jsi::ArrayBuffer(rt, reply); });
}

namespace performed = convex_embedded::performed;

class Failed final : public jsi::MutableBuffer {
 public:
  explicit Failed(std::vector<uint8_t> bytes) : bytes_(std::move(bytes)) {}
  size_t size() const override { return bytes_.size(); }
  uint8_t *data() override { return bytes_.data(); }

 private:
  std::vector<uint8_t> bytes_;
};

/// The frame of the library's `Reply::failed` for an `EMBEDDED_RUNTIME` failure.
std::vector<uint8_t> failedReply(const std::string &message) {
  convex_embedded::Writer out;
  out.u64(1);
  out.boolean(true);
  out.str("EMBEDDED_RUNTIME");
  out.boolean(false);
  out.str(message);
  out.boolean(false);
  out.boolean(false);
  out.boolean(false);
  return out.finish();
}

/// docs/spec/storage/end.md, Turn. A listener that cannot take even this has no other way to be told.
/// The message is composed here, inside the guard, so a failed allocation cannot leave the caller.
void refuse(jsi::Runtime &rt, Listener &listener, const char *prefix, const char *cause) noexcept {
  try {
    listener.effects.call(rt, jsi::ArrayBuffer(rt, std::make_shared<Failed>(
                                                       failedReply(std::string(prefix) + cause))));
  } catch (const std::exception &) {
  }
}

performed::HostFailure failure(const std::string &error) {
  return {performed::HostFailureKind::Network, error};
}

performed::HostFailure refused(const std::string &error) {
  return {performed::HostFailureKind::Refused, error};
}

/// The bytes of a store's key.
constexpr size_t kKey = 32;

/// `message` as the typed failure record (`{"code", "message"}`) a store's open rejects with, which
/// JavaScript decodes as an `EMBEDDED_STORAGE` error (docs/spec/storage/cipher.md, Key).
std::string storageFailure(const std::string &message) {
  std::string record = R"({"code":"EMBEDDED_STORAGE","message":")";
  for (unsigned char at : message) {
    if (at == '"' || at == '\\') {
      record += '\\';
      record += static_cast<char>(at);
    } else if (at < 0x20) {
      static constexpr char kHex[] = "0123456789abcdef";
      record += "\\u00";
      record += kHex[at >> 4];
      record += kHex[at & 0xf];
    } else {
      record += static_cast<char>(at);
    }
  }
  record += "\"}";
  return record;
}

/// Zeroes a seed's bytes where they lie, through a volatile write the compiler cannot drop as a
/// store nothing reads (docs/spec/sync/keys.yaml, Slot).
void wipe(std::vector<uint8_t> &bytes) noexcept {
  volatile uint8_t *at = bytes.data();
  for (size_t index = 0; index < bytes.size(); ++index) at[index] = 0;
}

/// One store's performer, the context of its `CemPerformer`, whose functions the library calls on
/// the store's thread: the platform performs the store's IO, each completion handed back through
/// `cem_give` from whichever thread finished, and JavaScript its application's effects. A
/// completion that outlives the store finds its handle closed.
class StorePerformer final : public performed::Performer,
                             public std::enable_shared_from_this<StorePerformer> {
 public:
  std::shared_ptr<CallInvoker> invoker;
  std::shared_ptr<Platform> platform;
  std::shared_ptr<Listeners> listeners;
  /// Reset by `release`, the library's last call, on the store's thread like every other.
  std::shared_ptr<Listener> listener;
  std::atomic<uint64_t> handle{0};
  /// The store's resolved path, beside which its secret slots lie.
  std::string store;
  /// The Keychain access group its slots are read and filled in, on iOS; none for the default.
  std::optional<std::string> group;

  void connect(uint32_t socket, std::string url, std::string convexClientHeader) override {
    {
      std::lock_guard<std::mutex> guard(mutex_);
      sockets_.insert(socket);
    }
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->socketOpen(handle, socket, url, {{"Convex-Client", std::move(convexClientHeader)}},
                           [self, socket](std::string error) { self->opened(socket, error); });
    } catch (const std::exception &error) {
      forget(socket);
      give(performed::connected(socket, failure(error.what())));
    }
  }

  void send(uint32_t socket, std::string message) override {
    try {
      platform->socketSend(handle, socket, message);
    } catch (const std::exception &error) {
      if (forget(socket))
        give(performed::closed(socket, std::string("FailedToSendMessage: ") + error.what(),
                               std::nullopt));
    }
  }

  void close(uint32_t socket) override {
    forget(socket);
    try {
      platform->socketClose(handle, socket, 1000, std::string());
    } catch (const std::exception &) {
    }
  }

  void upload(uint32_t op, performed::Upload upload) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->upload(handle, upload.uploadUrl, std::move(upload.contentType), op,
                       static_cast<uint64_t>(upload.size),
                       [self, op](std::string error, convex_embedded::Upload answer) {
                         if (!error.empty()) {
                           self->give(performed::uploaded(op, std::nullopt, failure(error)));
                           return;
                         }
                         performed::UploadReply reply{static_cast<uint32_t>(answer.status),
                                                      std::move(answer.body)};
                         self->give(performed::uploaded(op, reply, std::nullopt));
                       });
    } catch (const std::exception &error) {
      give(performed::uploaded(op, std::nullopt, failure(error.what())));
    }
  }

  void download(uint32_t op, std::string url, uint32_t chunk) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->download(handle, url, op, chunk, [self, op](std::string error, int status) {
        if (!error.empty()) {
          self->give(performed::downloaded(op, std::nullopt, failure(error)));
          return;
        }
        self->give(performed::downloaded(op, static_cast<uint32_t>(status), std::nullopt));
      });
    } catch (const std::exception &error) {
      give(performed::downloaded(op, std::nullopt, failure(error.what())));
    }
  }

  /// The core abandoned a download: the platform stops it, and still answers it.
  void cancel(uint32_t op) override {
    try {
      platform->cancelDownload(handle, op);
    } catch (const std::exception &) {
    }
  }

  /// Reads the secret slot `name` on the platform's keystore, answered `slotted`; the seed is wiped
  /// once given (docs/spec/sync/keys.yaml, Slot); a `synced` slot where the platform syncs it.
  void slot(uint32_t op, std::string name, bool synced, std::optional<uint32_t> count) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->slotRead(store, name, synced, group, count,
                         [self, op](std::string error, std::optional<std::vector<uint8_t>> secret) {
                           std::vector<uint8_t> input =
                               error.empty() ? performed::slotted(op, secret, std::nullopt)
                                             : performed::slotted(op, std::nullopt, refused(error));
                           if (secret) wipe(*secret);
                           self->give(input);
                           wipe(input);
                         });
    } catch (const std::exception &error) {
      give(performed::slotted(op, std::nullopt, refused(error.what())));
    }
  }

  /// Writes the seed `secret` to the empty slot `name`, answered `filled`; the platform copies it
  /// for the write and it is wiped here once handed over.
  void fill(uint32_t op, std::string name, std::vector<uint8_t> secret, bool synced,
            std::optional<uint32_t> count) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->slotFill(store, name, synced, group, secret, count, [self, op](std::string error) {
        self->give(performed::filled(
            op, error.empty() ? std::nullopt : std::optional<performed::HostFailure>(refused(error))));
      });
    } catch (const std::exception &error) {
      give(performed::filled(op, refused(error.what())));
    }
    wipe(secret);
  }

  /// docs/spec/storage/durability.md, Marker
  void mark(uint32_t op, std::string name, uint32_t count) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->slotMark(store, name, count, [self, op](std::string error) {
        self->give(performed::marked(
            op, error.empty() ? std::nullopt : std::optional<performed::HostFailure>(refused(error))));
      });
    } catch (const std::exception &error) {
      give(performed::marked(op, refused(error.what())));
    }
  }

  /// Removes the slot `name`, answered `emptied`.
  void empty(uint32_t op, std::string name, bool synced) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->slotEmpty(store, name, synced, group, [self, op](std::string error) {
        self->give(performed::emptied(
            op, error.empty() ? std::nullopt : std::optional<performed::HostFailure>(refused(error))));
      });
    } catch (const std::exception &error) {
      give(performed::emptied(op, refused(error.what())));
    }
  }

  /// Tells the listener `prefix` and `cause`; when `cause` cannot be copied, `prefix` alone.
  void fail(const char *prefix, const char *cause) noexcept {
    std::shared_ptr<Listener> held = listener;
    if (!held) return;
    try {
      invoker->invokeAsync([held, prefix, cause = std::string(cause)](jsi::Runtime &rt) {
        refuse(rt, *held, prefix, cause.c_str());
      });
    } catch (const std::exception &) {
      try {
        invoker->invokeAsync([held, prefix](jsi::Runtime &rt) { refuse(rt, *held, prefix, ""); });
      } catch (const std::exception &) {
      }
    }
  }

  void fetch(uint32_t op, performed::FetchRequest request) override {
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      convex_embedded::Headers headers;
      headers.reserve(request.headers.size());
      for (auto &header : request.headers)
        headers.emplace_back(std::move(header.name), std::move(header.value));
      std::optional<std::string> body;
      if (request.body) body.emplace(request.body->begin(), request.body->end());
      platform->fetch(request.method, request.url, headers, std::move(body),
                      [self, op](std::string error, convex_embedded::Fetched fetched) {
                        if (!error.empty()) {
                          self->give(performed::fetched(op, std::nullopt, failure(error)));
                          return;
                        }
                        performed::FetchReply reply{static_cast<uint32_t>(fetched.status),
                                                    std::move(fetched.statusText),
                                                    {},
                                                    {fetched.body.begin(), fetched.body.end()},
                                                    std::move(fetched.url)};
                        reply.headers.reserve(fetched.headers.size());
                        for (auto &[name, value] : fetched.headers)
                          reply.headers.push_back({std::move(name), std::move(value)});
                        self->give(performed::fetched(op, reply, std::nullopt));
                      });
    } catch (const std::exception &error) {
      give(performed::fetched(op, std::nullopt, failure(error.what())));
    }
  }

 private:
  void give(const std::vector<uint8_t> &input) {
    cem_give(handle, input.data(), input.size(), nullptr);
  }

  /// Whether `socket` was still the core's, which it no longer is.
  bool forget(uint32_t socket) {
    std::lock_guard<std::mutex> guard(mutex_);
    return sockets_.erase(socket) > 0;
  }

  void opened(uint32_t socket, const std::string &error) {
    if (!error.empty()) {
      forget(socket);
      give(performed::connected(socket, failure(error)));
      return;
    }
    give(performed::connected(socket, std::nullopt));
    std::shared_ptr<StorePerformer> self = shared_from_this();
    try {
      platform->socketGone(handle, socket,
                           [self, socket](std::optional<uint32_t> code, std::string reason) {
                             if (self->forget(socket))
                               self->give(performed::closed(socket, reason, code));
                           });
    } catch (const std::exception &error) {
      if (forget(socket)) give(performed::closed(socket, error.what(), std::nullopt));
    }
  }

  std::mutex mutex_;
  /// The sockets the core has not closed: the end of one it closed is not reported.
  std::set<uint32_t> sockets_;
};

/// The performer a `CemPerformer`'s context holds, kept alive by every completion in flight.
std::shared_ptr<StorePerformer> performing(void *context) {
  return *static_cast<std::shared_ptr<StorePerformer> *>(context);
}

/// Starts each effect of the turn the platform performs, in order. A reply that does not read as
/// one starts nothing past where it stopped reading, and ends the store.
void perform(void *context, CemSlice effects) noexcept {
  std::shared_ptr<StorePerformer> self = performing(context);
  try {
    performed::perform(effects.ptr, effects.len, *self);
  } catch (const std::exception &error) {
    self->fail("a turn's effects could not be performed: ", error.what());
  }
}

/// Hands JavaScript the turn's reply, every effect the platform does not perform, in order.
void deliver(void *context, CemBuffer buffer) noexcept {
  auto reply = std::make_shared<Reply>(buffer);
  std::shared_ptr<StorePerformer> self = performing(context);
  std::shared_ptr<Listener> listener = self->listener;
  if (!listener) return;
  self->invoker->invokeAsync([listener, reply](jsi::Runtime &rt) {
    try {
      listener->effects.call(rt, jsi::ArrayBuffer(rt, reply));
    } catch (const std::exception &error) {
      refuse(rt, *listener, "a turn's effects could not be handed to the application: ",
             error.what());
    }
  });
}

/// The store closed: its listener is let go of on the JavaScript thread, where it was made.
void release(void *context) noexcept {
  std::unique_ptr<std::shared_ptr<StorePerformer>> owned(
      static_cast<std::shared_ptr<StorePerformer> *>(context));
  StorePerformer &self = **owned;
  std::shared_ptr<Listener> listener = std::move(self.listener);
  if (!listener) return;
  self.invoker->invokeAsync([listeners = self.listeners, listener](jsi::Runtime &) {
    listeners->held.erase(listener);
  });
}

/// A store the library opened, answered from its own thread.
struct Opener {
  Settle settle;
  std::shared_ptr<Platform> platform;
  std::shared_ptr<Stores> stores;
  std::shared_ptr<StorePerformer> performing;
};

void discarded(void *, CemBuffer buffer) noexcept { cem_buffer_free(buffer); }

/// What a close keeps until the library closed its store: what the platform answered as it let the
/// store go, or the platform's refusal.
struct Withdrawn {
  std::shared_ptr<void> held;
  std::string failed;
};

Withdrawn withdraw(Platform &platform, uint64_t handle) {
  try {
    return Withdrawn{platform.closing(handle), std::string()};
  } catch (const std::exception &error) {
    return Withdrawn{nullptr, error.what()};
  }
}

void opened(void *context, uint64_t handle, CemBuffer error) noexcept {
  std::unique_ptr<Opener> opening(static_cast<Opener *>(context));
  if (handle == 0) {
    opening->settle.reject(consume(error, "Rust storage rejected the database path or could not open it."));
    return;
  }
  cem_buffer_free(error);
  opening->performing->handle = handle;
  bool kept = false;
  uint32_t id = 0;
  {
    std::lock_guard<std::mutex> guard(opening->stores->mutex);
    if (!opening->stores->ended) {
      id = ++opening->stores->named;
      opening->stores->open.emplace(id, handle);
      kept = true;
    }
  }
  std::string failure = kept ? std::string() : "The module ended before the database opened.";
  if (kept) {
    try {
      opening->platform->opened(handle);
    } catch (const std::exception &error) {
      failure = error.what();
      std::lock_guard<std::mutex> guard(opening->stores->mutex);
      opening->stores->open.erase(id);
    }
  }
  if (!failure.empty()) {
    cem_close(handle, nullptr, discarded);
    opening->settle.reject(failure);
    return;
  }
  opening->settle.resolve([id](jsi::Runtime &) { return jsi::Value(static_cast<double>(id)); });
}

/// A store the library deleted, whose key's slot is cleared after it.
struct Remover {
  Settle settle;
  std::shared_ptr<Platform> platform;
  std::string store;
  std::string name;
  std::optional<std::string> group;
};

/// The slot goes only once the store it keyed is gone, so a refused delete leaves both
/// (docs/spec/storage/cipher.md, Key).
void removed(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Remover> removing(static_cast<Remover *>(context));
  std::string error = consume(buffer, "");
  if (!error.empty()) return removing->settle.reject(error);
  try {
    removing->platform->slotClear(
        removing->store, removing->name, removing->group,
        [settle = removing->settle](std::string error) {
          settle.end(error.empty() ? error
                                   : storageFailure("the store's slot could not be cleared: " + error));
        });
  } catch (const std::exception &failure) {
    removing->settle.reject(
        storageFailure(std::string("the store's slot could not be cleared: ") + failure.what()));
  }
}

/// Where the package ships Convex's ICU data in the application's assets or bundle
/// (`android/build.gradle`, `ConvexEmbeddedNative.podspec`).
constexpr const char *kIcuData = "icu.dat";

/// A placing of a device pack, which answers the root of the pack it placed.
struct Placer {
  Settle settle;
  std::string root;
};

void placed(void *context, const CemPlacement *, CemBuffer buffer) noexcept {
  std::unique_ptr<Placer> placing(static_cast<Placer *>(context));
  placing->settle.end(consume(buffer, ""), [root = placing->root](jsi::Runtime &rt) -> jsi::Value {
    return jsi::String::createFromUtf8(rt, root);
  });
}

/// A close the library ended, after the platform's own part of it.
struct Closer {
  Settle settle;
  Withdrawn withdrawn;
};

void closed(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Closer> closing(static_cast<Closer *>(context));
  std::string error = consume(buffer, "");
  closing->settle.end(error.empty() ? closing->withdrawn.failed : error);
}

/// The context a library callback is handed back and frees, as the `void *` the C ABI carries.
template <typename T>
void *handOver(T context) {
  return std::make_unique<T>(std::move(context)).release();
}

uint64_t whole(double value) { return static_cast<uint64_t>(value); }
uint32_t small(double value) { return static_cast<uint32_t>(value); }

}  // namespace

NativeConvexEmbedded::NativeConvexEmbedded(std::shared_ptr<CallInvoker> jsInvoker,
                                           std::shared_ptr<Platform> platform)
    : NativeConvexEmbeddedCxxSpec(std::move(jsInvoker)),
      platform_(std::move(platform)),
      pending_(std::make_shared<Unsettled>()),
      stores_(std::make_shared<Stores>()),
      listeners_(std::make_shared<Listeners>()) {}

// The runtime is going, and may be gone: a `jsi::Function` destroyed after it, or on another thread,
// is undefined behaviour, and React Native gives a C++ module no earlier hook (`invalidate` is
// Objective-C and Java only). The pending promises' functions and the stores' listeners are
// therefore leaked, never destroyed, so a native completion arriving later finds nothing to settle.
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

  std::map<uint32_t, uint64_t> open;
  {
    std::lock_guard<std::mutex> guard(stores_->mutex);
    stores_->ended = true;
    open.swap(stores_->open);
  }
  for (const auto &[id, handle] : open) {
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
  CemBuffer error{nullptr, 0, 0};
  if (!cem_admit(bridge.c_str(), wire.c_str(), storage.c_str(), &error))
    throw jsi::JSError(rt, consume(error, ""));
}

jsi::Value NativeConvexEmbedded::open(jsi::Runtime &rt, std::string path, std::string selectorKey,
                                      std::string defaultIdentityKey, jsi::Object performer,
                                      std::optional<std::string> keychainAccessGroup) {
  auto listener = std::make_shared<Listener>(Listener{performer.getPropertyAsFunction(rt, "effects")});
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    std::string resolved;
    try {
      resolved = platform_->resolve(path);
    } catch (const std::exception &error) {
      settle.reject(error.what());
      return;
    }
    listeners_->held.insert(listener);
    auto performing = std::make_shared<StorePerformer>();
    performing->invoker = jsInvoker_;
    performing->platform = platform_;
    performing->listeners = listeners_;
    performing->listener = listener;
    performing->store = resolved;
    performing->group = keychainAccessGroup;
    CemPerformer table{
        .context = std::make_unique<std::shared_ptr<StorePerformer>>(performing).release(),
        .perform = perform,
        .app = deliver,
        .release = release,
    };
    // The store's key is read from its slot, or drawn and filled there, before the library reads
    // any byte of the store (docs/spec/storage/cipher.md, Key).
    auto opening = std::make_shared<Opener>(Opener{settle, platform_, stores_, performing});
    auto start = [resolved, selectorKey, defaultIdentityKey, table,
                  opening](std::vector<uint8_t> key) {
      cem_open_path(resolved.c_str(), selectorKey.c_str(), defaultIdentityKey.c_str(), key.data(),
                    &table, handOver(*opening), opened);
      wipe(key);
    };
    // `record` is a typed failure record: the platform's refused read is one already.
    auto refuse = [settle, context = table.context](const std::string &record) {
      release(context);
      settle.reject(record);
    };
    CemBuffer slot = cem_store_slot(resolved.c_str());
    std::string name = consume(slot, "");
    if (name.empty()) return refuse(storageFailure("the store's path names no slot"));
    try {
      platform_->slotRead(
          resolved, name, false, keychainAccessGroup, std::nullopt,
          [start, refuse, resolved, name, group = keychainAccessGroup, platform = platform_](
              std::string error, std::optional<std::vector<uint8_t>> held) {
            if (!error.empty()) return refuse(error);
            // A Keychain item no fill wrote whole cannot be filled again: its add is a duplicate.
            if (held && held->size() != kKey) {
              wipe(*held);
              return refuse(storageFailure("the store's slot holds no whole key"));
            }
            if (held) return start(std::move(*held));
            std::vector<uint8_t> drawn(kKey);
            arc4random_buf(drawn.data(), drawn.size());
            try {
              platform->slotFill(resolved, name, false, group, drawn, std::nullopt,
                                 [start, refuse, drawn](std::string error) mutable {
                                   if (error.empty()) return start(std::move(drawn));
                                   wipe(drawn);
                                   refuse(storageFailure(
                                       "the store's slot could not be filled: " + error));
                                 });
            } catch (const std::exception &failure) {
              refuse(storageFailure(std::string("the store's slot could not be filled: ") +
                                    failure.what()));
            }
            wipe(drawn);
          });
    } catch (const std::exception &error) {
      refuse(storageFailure(std::string("the store's slot could not be read: ") + error.what()));
    }
  });
}

jsi::Value NativeConvexEmbedded::remove(jsi::Runtime &rt, std::string path,
                                        std::optional<std::string> keychainAccessGroup) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    try {
      std::string resolved = platform_->resolve(path);
      CemBuffer slot = cem_store_slot(resolved.c_str());
      std::string name = consume(slot, "");
      if (name.empty()) return settle.reject(storageFailure("the store's path names no slot"));
      cem_delete_path(resolved.c_str(),
                      handOver(Remover{settle, platform_, resolved, std::move(name),
                                        std::move(keychainAccessGroup)}),
                      removed);
    } catch (const std::exception &error) {
      settle.reject(error.what());
    }
  });
}

jsi::Value NativeConvexEmbedded::call(jsi::Runtime &rt, double handle, jsi::Object request) {
  auto [bytes, length] = convex_embedded::viewed(rt, request);
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    cem_call(stores_->find(handle), bytes, length, handOver(Settle(settle)), answered);
  });
}

void NativeConvexEmbedded::give(jsi::Runtime &rt, double handle, jsi::Object inputs) {
  auto [bytes, length] = convex_embedded::viewed(rt, inputs);
  CemBuffer error{nullptr, 0, 0};
  cem_give(stores_->find(handle), bytes, length, &error);
  if (error.len > 0) throw jsi::JSError(rt, consume(error, ""));
}

jsi::Object NativeConvexEmbedded::docs(jsi::Runtime &rt, std::string names, jsi::Object rows,
                                       jsi::Object commitTs) {
  return convex_embedded::docs(rt, names, rows, commitTs);
}

jsi::Object NativeConvexEmbedded::value(jsi::Runtime &rt, jsi::Object encoded,
                                        jsi::Object commitTs, std::string marker) {
  return convex_embedded::value(rt, encoded, commitTs, marker);
}

jsi::Value NativeConvexEmbedded::place(jsi::Runtime &rt, std::string dir, std::string manifest,
                                       std::string icu) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    try {
      std::string resolved = platform_->resolve(dir);
      convex_embedded::Origin origin = platform_->origin();
      std::array<CemFile, 2> renamed{CemFile{"manifest", manifest.c_str()},
                                     CemFile{icu.c_str(), kIcuData}};
      std::string root = (std::filesystem::path(resolved) / "manifest").string();
      cem_place(resolved.c_str(), renamed.data(), renamed.size(), origin.dir.c_str(), origin.assets,
                handOver(Placer{settle, std::move(root)}), placed);
    } catch (const std::exception &error) {
      settle.reject(error.what());
    }
  });
}

jsi::String NativeConvexEmbedded::resolve(jsi::Runtime &rt, std::string path) {
  try {
    return jsi::String::createFromUtf8(rt, platform_->resolve(path));
  } catch (const std::exception &error) {
    throw jsi::JSError(rt, error.what());
  }
}

void NativeConvexEmbedded::random(jsi::Runtime &rt, jsi::Object view) {
  auto [bytes, length] = convex_embedded::viewed(rt, view);
  std::random_device source;
  for (size_t offset = 0; offset < length; offset += sizeof(uint32_t)) {
    uint32_t word = source();
    std::memcpy(bytes + offset, &word, std::min(sizeof word, length - offset));
  }
}

jsi::Value NativeConvexEmbedded::exportFile(jsi::Runtime &rt, double handle, std::string key,
                                            double op, double size,
                                            std::optional<std::string> contentType) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    platform_->exportFile(
        stores_->find(handle), key, small(op), whole(size), std::move(contentType),
        [settle](std::string error, std::optional<std::string> url) {
          settle.end(error, [url](jsi::Runtime &rt) -> jsi::Value {
            return url ? jsi::Value(jsi::String::createFromUtf8(rt, *url)) : jsi::Value::null();
          });
        });
  });
}

void NativeConvexEmbedded::releaseFile(jsi::Runtime &, double handle, std::string url) {
  platform_->releaseFile(stores_->find(handle), url);
}

namespace {
std::vector<uint8_t> copied(jsi::Runtime &rt, jsi::Object &object) {
  auto [bytes, length] = convex_embedded::viewed(rt, object);
  return std::vector<uint8_t>(bytes, bytes + length);
}
}  // namespace

void NativeConvexEmbedded::advertise(jsi::Runtime &rt, double handle, jsi::Object key,
                                     double port) {
  platform_->advertise(stores_->find(handle), copied(rt, key), small(port));
}

void NativeConvexEmbedded::browse(jsi::Runtime &rt, double handle, jsi::Object add,
                                  jsi::Object drop) {
  platform_->browse(stores_->find(handle), copied(rt, add), copied(rt, drop));
}

void NativeConvexEmbedded::unadvertise(jsi::Runtime &, double handle) {
  platform_->unadvertise(stores_->find(handle));
}

jsi::Value NativeConvexEmbedded::importBlob(jsi::Runtime &rt, double handle, std::string blobId,
                                            double offset, double size, double op, double chunk) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    platform_->importBlob(stores_->find(handle), blobId, whole(offset), whole(size), small(op),
                          small(chunk), [settle](std::string error) { settle.end(error); });
  });
}

jsi::Value NativeConvexEmbedded::exportBlob(jsi::Runtime &rt, double handle, std::string key,
                                            double op, double size) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    platform_->exportBlob(
        stores_->find(handle), key, small(op), whole(size),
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

jsi::Value NativeConvexEmbedded::close(jsi::Runtime &rt, double handle) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    uint64_t store = 0;
    {
      std::lock_guard<std::mutex> guard(stores_->mutex);
      auto found = stores_->open.find(small(handle));
      if (found != stores_->open.end()) {
        store = found->second;
        stores_->open.erase(found);
      }
    }
    Withdrawn withdrawn = withdraw(*platform_, store);
    cem_close(store, handOver(Closer{settle, std::move(withdrawn)}), closed);
  });
}

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
extern "C" void cem_tally(uint64_t *out);

jsi::Object NativeConvexEmbedded::memory(jsi::Runtime &rt) {
  convex_embedded::Memory memory = platform_->memory();
  jsi::Object answer(rt);
  answer.setProperty(rt, "measure", jsi::String::createFromUtf8(rt, memory.measure));
  answer.setProperty(rt, "current", memory.current);
  answer.setProperty(rt, "peak", memory.peak);
  uint64_t counts[8] = {0, 0, 0, 0, 0, 0, 0, 0};
  cem_tally(counts);
  jsi::Array tally(rt, 8);
  for (size_t at = 0; at < 8; at++) tally.setValueAtIndex(rt, at, static_cast<double>(counts[at]));
  answer.setProperty(rt, "tally", tally);
  return answer;
}

void NativeConvexEmbedded::hold(jsi::Runtime &) { platform_->hold(true); }

void NativeConvexEmbedded::resume(jsi::Runtime &) { platform_->hold(false); }
#else
// The spec declares the diagnostics' three calls, which codegen binds in every build.
jsi::Object NativeConvexEmbedded::memory(jsi::Runtime &rt) {
  throw jsi::JSError(rt, "The diagnostics are not compiled into this build.");
}

void NativeConvexEmbedded::hold(jsi::Runtime &rt) {
  throw jsi::JSError(rt, "The diagnostics are not compiled into this build.");
}

void NativeConvexEmbedded::resume(jsi::Runtime &rt) {
  throw jsi::JSError(rt, "The diagnostics are not compiled into this build.");
}
#endif

}  // namespace facebook::react
