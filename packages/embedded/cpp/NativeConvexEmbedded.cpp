#include "NativeConvexEmbedded.h"

#include <algorithm>
#include <atomic>
#include <cstring>
#include <exception>
#include <filesystem>
#include <fstream>
#include <functional>
#include <memory>
#include <mutex>
#include <optional>
#include <random>
#include <map>
#include <set>
#include <sstream>
#include <stdexcept>
#include <utility>
#include <vector>

#include "ConvexEmbeddedRows.h"
#include "ConvexEmbeddedViewed.hpp"
#include "convex_embedded_mobile.h"

namespace facebook::react {

/// One promise's two ends, kept until it settles. They are touched, and freed, only inside the
/// call invoker's task on the JavaScript thread.
struct Pending;

struct Settling {
  std::shared_ptr<CallInvoker> invoker;
  std::shared_ptr<Pending> pending;
  std::optional<jsi::Function> resolve;
  std::optional<jsi::Function> reject;
};

/// The promises still waiting on native work. Only the JavaScript thread touches it.
struct Pending {
  std::set<std::shared_ptr<Settling>> states;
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

/// What JavaScript performs for one store: each turn's application effects, and each read of a
/// token provider's token. Made, called and destroyed on the JavaScript thread alone.
struct Listener {
  jsi::Function effects;
  jsi::Function token;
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
                            const std::shared_ptr<Pending> &pending,
                            const std::function<void(Settle)> &start) {
    auto state = std::make_shared<Settling>();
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
  explicit Settle(std::shared_ptr<Settling> state) : state_(std::move(state)) {}

  std::shared_ptr<Settling> state_;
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

std::string text(CemSlice slice) {
  return slice.ptr == nullptr ? std::string()
                              : std::string(reinterpret_cast<const char *>(slice.ptr), slice.len);
}

CemSlice slice(const std::string &text) {
  return CemSlice{reinterpret_cast<const uint8_t *>(text.data()), text.size()};
}

/// One store's performer, the context of its `CemPerformer`, whose functions the library calls on
/// the store's thread: the platform performs the store's IO, each completion handed back by its
/// `cem_<input>` from whichever thread finished, and JavaScript its application's effects. A
/// completion that outlives the store finds its handle closed.
struct Performing {
  std::shared_ptr<CallInvoker> invoker;
  std::shared_ptr<Platform> platform;
  std::shared_ptr<Listeners> listeners;
  /// Reset by `release`, the library's last call, on the store's thread like every other.
  std::shared_ptr<Listener> listener;
  std::atomic<uint64_t> handle{0};
  std::mutex mutex;
  /// The sockets the core has not closed: the end of one it closed is not reported.
  std::set<uint32_t> sockets;

  /// Whether `socket` was still the core's, which it no longer is.
  bool forget(uint32_t socket) {
    std::lock_guard<std::mutex> guard(mutex);
    return sockets.erase(socket) > 0;
  }

  void connected(uint32_t socket, const std::string &error) {
    CemHostFailure failure{CEM_HOST_FAILURE_KIND_NETWORK, slice(error)};
    CemConnectedInput input{socket, error.empty() ? nullptr : &failure};
    cem_connected(handle, &input, nullptr);
  }

  void closed(uint32_t socket, const std::string &reason) {
    CemClosedInput input{socket, slice(reason)};
    cem_closed(handle, &input, nullptr);
  }

  void uploaded(uint32_t op, const std::string &error, const convex_embedded::Upload &upload) {
    CemHostFailure failure{CEM_HOST_FAILURE_KIND_NETWORK, slice(error)};
    CemUploadReply reply{static_cast<uint32_t>(upload.status), slice(upload.body)};
    CemUploadedInput input{op, error.empty() ? &reply : nullptr, error.empty() ? nullptr : &failure};
    cem_uploaded(handle, &input, nullptr);
  }

  void downloaded(uint32_t op, const std::string &error, int status) {
    CemHostFailure failure{CEM_HOST_FAILURE_KIND_NETWORK, slice(error)};
    CemDownloadedInput input{op, error.empty(), static_cast<uint32_t>(status),
                             error.empty() ? nullptr : &failure};
    cem_downloaded(handle, &input, nullptr);
  }

  void fetched(uint32_t op, const std::string &error, const convex_embedded::Fetched &fetched) {
    CemHostFailure failure{CEM_HOST_FAILURE_KIND_NETWORK, slice(error)};
    std::vector<CemHeader> headers;
    headers.reserve(fetched.headers.size());
    for (const auto &[name, value] : fetched.headers) headers.push_back({slice(name), slice(value)});
    CemFetchReply reply{static_cast<uint32_t>(fetched.status), slice(fetched.statusText),
                        headers.data(), headers.size(), slice(fetched.body), slice(fetched.url)};
    CemFetchedInput input{op, error.empty() ? &reply : nullptr, error.empty() ? nullptr : &failure};
    cem_fetched(handle, &input, nullptr);
  }
};

/// The performer a `CemPerformer`'s context holds, kept alive by every completion in flight.
std::shared_ptr<Performing> performing(void *context) {
  return *static_cast<std::shared_ptr<Performing> *>(context);
}

void connectSocket(void *context, const CemConnectEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  uint32_t socket = effect->socket;
  {
    std::lock_guard<std::mutex> guard(self->mutex);
    self->sockets.insert(socket);
  }
  try {
    self->platform->socketOpen(
        self->handle, socket, text(effect->url), {{"Convex-Client", text(effect->convex_client_header)}},
        [self, socket](std::string error) {
          if (!error.empty()) {
            self->forget(socket);
            self->connected(socket, error);
            return;
          }
          self->connected(socket, std::string());
          try {
            self->platform->socketGone(self->handle, socket, [self, socket](std::string reason) {
              if (self->forget(socket)) self->closed(socket, reason);
            });
          } catch (const std::exception &failure) {
            if (self->forget(socket)) self->closed(socket, failure.what());
          }
        });
  } catch (const std::exception &error) {
    self->forget(socket);
    self->connected(socket, error.what());
  }
}

void sendSocket(void *context, const CemSendEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  try {
    self->platform->socketSend(self->handle, effect->socket, text(effect->message));
  } catch (const std::exception &error) {
    if (self->forget(effect->socket))
      self->closed(effect->socket, std::string("FailedToSendMessage: ") + error.what());
  }
}

void closeSocket(void *context, const CemCloseEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  self->forget(effect->socket);
  try {
    self->platform->socketClose(self->handle, effect->socket, 1000, std::string());
  } catch (const std::exception &) {
  }
}

void readToken(void *context, const CemAuthEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  std::shared_ptr<Listener> listener = self->listener;
  if (!listener) return;
  self->invoker->invokeAsync([listener, op = effect->op, provider = effect->provider,
                              force = effect->force_refresh_token](jsi::Runtime &rt) {
    try {
      listener->token.call(rt, static_cast<double>(op), static_cast<double>(provider), force);
    } catch (const std::exception &) {
    }
  });
}

void startUpload(void *context, const CemUploadEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  uint32_t op = effect->op;
  std::optional<std::string> type;
  if (effect->upload.content_type.ptr != nullptr) type = text(effect->upload.content_type);
  try {
    self->platform->upload(self->handle, text(effect->upload.upload_url), std::move(type), op,
                           static_cast<uint64_t>(effect->upload.size),
                           [self, op](std::string error, convex_embedded::Upload upload) {
                             self->uploaded(op, error, upload);
                           });
  } catch (const std::exception &error) {
    self->uploaded(op, error.what(), {});
  }
}

void startDownload(void *context, const CemDownloadEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  uint32_t op = effect->op;
  try {
    self->platform->download(self->handle, text(effect->url), op, effect->chunk,
                             [self, op](std::string error, int status) {
                               self->downloaded(op, error, status);
                             });
  } catch (const std::exception &error) {
    self->downloaded(op, error.what(), 0);
  }
}

/// The core abandoned a download: the platform stops it, and still answers it.
void cancelDownload(void *context, const CemCancelEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  try {
    self->platform->cancelDownload(self->handle, effect->op);
  } catch (const std::exception &) {
  }
}

void startFetch(void *context, const CemFetchEffect *effect) noexcept {
  std::shared_ptr<Performing> self = performing(context);
  uint32_t op = effect->op;
  const CemFetchRequest &request = effect->request;
  try {
    convex_embedded::Headers headers;
    for (size_t at = 0; at < request.headers_len; at++) {
      headers.emplace_back(text(request.headers[at].name), text(request.headers[at].value));
    }
    std::optional<std::string> body;
    if (request.body.ptr != nullptr) body = text(request.body);
    self->platform->fetch(text(request.method), text(request.url), headers, std::move(body),
                          [self, op](std::string error, convex_embedded::Fetched fetched) {
                            self->fetched(op, error, fetched);
                          });
  } catch (const std::exception &error) {
    self->fetched(op, error.what(), {});
  }
}

/// Hands JavaScript the turn's reply, every effect the platform does not perform, in order.
void deliver(void *context, CemBuffer buffer) noexcept {
  auto reply = std::make_shared<Reply>(buffer);
  std::shared_ptr<Performing> self = performing(context);
  std::shared_ptr<Listener> listener = self->listener;
  if (!listener) return;
  self->invoker->invokeAsync([listener, reply](jsi::Runtime &rt) {
    try {
      listener->effects.call(rt, jsi::ArrayBuffer(rt, reply));
    } catch (const std::exception &) {
    }
  });
}

/// The store closed: its listener is let go of on the JavaScript thread, where it was made.
void release(void *context) noexcept {
  std::unique_ptr<std::shared_ptr<Performing>> owned(
      static_cast<std::shared_ptr<Performing> *>(context));
  Performing &self = **owned;
  std::shared_ptr<Listener> listener = std::move(self.listener);
  if (!listener) return;
  self.invoker->invokeAsync([listeners = self.listeners, listener](jsi::Runtime &) {
    listeners->held.erase(listener);
  });
}

/// A store the library opened, answered from its own thread.
struct Opening {
  Settle settle;
  std::shared_ptr<Platform> platform;
  std::shared_ptr<Stores> stores;
  std::shared_ptr<Performing> performing;
};

void discarded(void *, CemBuffer buffer) noexcept { cem_buffer_free(buffer); }

/// Ends the platform's hold on `handle`; the platform's refusal, when it gives one, is returned.
std::string withdraw(Platform &platform, uint64_t handle) {
  try {
    platform.closing(handle);
  } catch (const std::exception &error) {
    return error.what();
  }
  return std::string();
}

void opened(void *context, uint64_t handle, CemBuffer error) noexcept {
  std::unique_ptr<Opening> opening(static_cast<Opening *>(context));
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

/// An operation the library ended: an empty buffer is success, else its text is the failure.
void ended(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Settle> settle(static_cast<Settle *>(context));
  settle->end(consume(buffer, ""));
}

/// A close the library ended, after the platform's own part of it.
struct Closing {
  Settle settle;
  std::string failed;
};

void closed(void *context, CemBuffer buffer) noexcept {
  std::unique_ptr<Closing> closing(static_cast<Closing *>(context));
  std::string error = consume(buffer, "");
  closing->settle.end(error.empty() ? closing->failed : error);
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
      pending_(std::make_shared<Pending>()),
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

std::string NativeConvexEmbedded::bridgeContractId(jsi::Runtime &) {
  return cem_bridge_contract_id();
}

std::string NativeConvexEmbedded::wireContractId(jsi::Runtime &) { return cem_wire_contract_id(); }

std::string NativeConvexEmbedded::storageBindingContractId(jsi::Runtime &) {
  return cem_storage_binding_contract_id();
}

jsi::Value NativeConvexEmbedded::open(jsi::Runtime &rt, std::string path, std::string selectorKey,
                                      std::string defaultIdentityKey, jsi::Object performer) {
  auto listener = std::make_shared<Listener>(Listener{performer.getPropertyAsFunction(rt, "effects"),
                                                      performer.getPropertyAsFunction(rt, "token")});
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    std::string resolved;
    try {
      resolved = platform_->resolve(path);
    } catch (const std::exception &error) {
      settle.reject(error.what());
      return;
    }
    listeners_->held.insert(listener);
    auto performing = std::make_shared<Performing>();
    performing->invoker = jsInvoker_;
    performing->platform = platform_;
    performing->listeners = listeners_;
    performing->listener = listener;
    CemPerformer table{
        .context = std::make_unique<std::shared_ptr<Performing>>(performing).release(),
        .connect = connectSocket,
        .send = sendSocket,
        .close = closeSocket,
        .auth = readToken,
        .upload = startUpload,
        .download = startDownload,
        .cancel = cancelDownload,
        .fetch = startFetch,
        .app = deliver,
        .release = release,
    };
    cem_open_path(resolved.c_str(), selectorKey.c_str(), defaultIdentityKey.c_str(), &table,
                  handOver(Opening{settle, platform_, stores_, performing}), opened);
  });
}

jsi::Value NativeConvexEmbedded::remove(jsi::Runtime &rt, std::string path) {
  return Settle::promise(rt, jsInvoker_, pending_, [&](Settle settle) {
    try {
      std::string resolved = platform_->resolve(path);
      cem_delete_path(resolved.c_str(), handOver(Settle(settle)), ended);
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

namespace {

/// The file `path` of `size` bytes, whose name is its digest, written by `write` through a sibling
/// renamed over it unless it is there at its size already.
template <typename Write>
void placed(const std::filesystem::path &path, uintmax_t size, Write write) {
  std::error_code held;
  if (std::filesystem::file_size(path, held) == size && !held) return;
  std::filesystem::path part = path;
  part += ".part";
  {
    std::ofstream out(part, std::ios::binary | std::ios::trunc);
    write(out);
    if (!out) throw std::runtime_error("The device pack's file " + path.string() + " could not be written.");
  }
  std::filesystem::rename(part, path);
}

}  // namespace

std::string NativeConvexEmbedded::place(jsi::Runtime &rt, std::string dir, jsi::Object files,
                                        std::string icu) {
  std::filesystem::path root(platform_->resolve(dir));
  std::filesystem::create_directories(root);
  jsi::Array names = files.getPropertyNames(rt);
  std::set<std::string> kept{icu};
  for (size_t at = 0, count = names.size(rt); at < count; at += 1) {
    std::string name = names.getValueAtIndex(rt, at).getString(rt).utf8(rt);
    kept.insert(name);
    auto [bytes, length] = convex_embedded::viewed(rt, files.getPropertyAsObject(rt, name.c_str()));
    placed(root / name, length, [&](std::ofstream &out) {
      out.write(reinterpret_cast<const char *>(bytes), static_cast<std::streamsize>(length));
    });
  }
  std::istringstream lines(platform_->icu());
  std::string file, offset, length;
  std::getline(lines, file);
  std::getline(lines, offset);
  std::getline(lines, length);
  uintmax_t size = std::stoull(length);
  placed(root / icu, size, [&](std::ofstream &out) {
    std::ifstream in(file, std::ios::binary);
    in.seekg(static_cast<std::streamoff>(std::stoull(offset)));
    std::vector<char> chunk(1 << 16);
    for (uintmax_t left = size; left > 0 && in;) {
      std::streamsize step = static_cast<std::streamsize>(std::min<uintmax_t>(left, chunk.size()));
      in.read(chunk.data(), step);
      out.write(chunk.data(), in.gcount());
      left -= static_cast<uintmax_t>(in.gcount());
      if (in.gcount() == 0) break;
    }
    if (static_cast<uintmax_t>(out.tellp()) != size)
      throw std::runtime_error("The application's ICU data could not be read.");
  });
  for (const auto &entry : std::filesystem::directory_iterator(root)) {
    if (!kept.count(entry.path().filename().string())) std::filesystem::remove_all(entry.path());
  }
  return root.string();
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
    std::string failed = withdraw(*platform_, store);
    cem_close(store, handOver(Closing{settle, std::move(failed)}), closed);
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

void NativeConvexEmbedded::resume(jsi::Runtime &) { platform_->hold(false); }

}  // namespace facebook::react
