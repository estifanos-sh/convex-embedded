#ifndef CONVEX_EMBEDDED_PLATFORM_H
#define CONVEX_EMBEDDED_PLATFORM_H

#include <cstdint>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace convex_embedded {

/// Ends an operation: empty on success, else the failure's text.
using Done = std::function<void(std::string error)>;

/// Ends an operation that answers a `T`; `error` is empty on success.
template <typename T>
using Answer = std::function<void(std::string error, T value)>;

using Headers = std::vector<std::pair<std::string, std::string>>;

/// Ends a socket: with a `code`, by the deployment's close frame; with none, by a device failure.
using Gone = std::function<void(std::optional<uint32_t> code, std::string reason)>;

struct Blob {
  bool present = false;
  std::string id;
  double size = 0;
  /// The refusal's text, where the platform's heap cannot hold the file's bytes.
  std::string refused;
};

struct Upload {
  int status = 0;
  std::string body;
};

struct Fetched {
  int status = 0;
  std::string statusText;
  Headers headers;
  std::string body;
  std::string url;
};

/// Where the application's build put the pack files JavaScript does not carry (Convex's ICU data):
/// a directory, or on Android with `assets` an `AAssetManager *`, a directory of the package's
/// assets, valid while the platform lives.
struct Origin {
  std::string dir;
  void *assets = nullptr;
};

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
struct Memory {
  std::string measure;
  double current = 0;
  double peak = 0;
};
#endif

/**
 * What the platform performs for the module: the replication client's socket (URLSession's
 * WebSocket task, OkHttp's WebSocket), file transfers and an action's fetch, which the store's
 * performer starts on the store's thread, and files in the store's cache directory and React
 * Native's blob module. It reaches the library's store by its handle (`cem_frame`,
 * `cem_transfer_chunk`, ...) and answers from whichever thread finished, so no byte of a frame or
 * a file passes through JavaScript. Every `Done` and `Answer` is called exactly once.
 */
class Platform {
 public:
  virtual ~Platform() = default;

  /// The platform's own, the one the application links.
  static std::shared_ptr<Platform> open();

  /// The path `path` names for the database, its directory made; throws `std::runtime_error`.
  virtual std::string resolve(const std::string &path) = 0;
  /// Where the build put the pack files JavaScript does not carry; throws `std::runtime_error`.
  virtual Origin origin() = 0;
  /// The store `handle` was opened: its files directory is made.
  virtual void opened(uint64_t handle) = 0;
  /// The store `handle` closes: its downloads, sockets and files go, before the library closes it.
  /// The close keeps what this answers until the library closed the store: iOS's background time.
  virtual std::shared_ptr<void> closing(uint64_t handle) = 0;

  virtual void socketOpen(uint64_t handle, uint32_t id, const std::string &url,
                          const Headers &headers, Done opened) = 0;
  virtual void socketGone(uint64_t handle, uint32_t id, Gone gone) = 0;
  virtual void socketSend(uint64_t handle, uint32_t id, const std::string &message) = 0;
  virtual void socketClose(uint64_t handle, uint32_t id, int code, const std::string &reason) = 0;

  virtual void exportFile(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                          std::optional<std::string> contentType,
                          Answer<std::optional<std::string>> done) = 0;
  virtual void releaseFile(uint64_t handle, const std::string &url) = 0;
  virtual void importBlob(uint64_t handle, const std::string &blobId, uint64_t offset,
                          uint64_t size, uint32_t op, uint32_t chunk, Done done) = 0;
  virtual void exportBlob(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                          Answer<Blob> done) = 0;
  virtual void upload(uint64_t handle, const std::string &url,
                      std::optional<std::string> contentType, uint32_t op, uint64_t size,
                      Answer<Upload> done) = 0;
  virtual void download(uint64_t handle, const std::string &url, uint32_t op, uint32_t chunk,
                        Answer<int> done) = 0;
  /// Cancels the download `op`, which still answers.
  virtual void cancelDownload(uint64_t handle, uint32_t op) = 0;
  /// The core's `advertise` (docs/spec/sync/peers.yaml, Advertised): the platform's DNS-SD
  /// announces the store's endpoint, its 32-byte `key` at `port`, and browses for the keys it
  /// wants. Apple's discovery runs in the library, so iOS performs nothing.
  virtual void advertise(uint64_t handle, const std::vector<uint8_t> &key, uint32_t port) = 0;
  /// The core's `browse`: the keys of `add` are wanted and those of `drop` no more, 32 bytes each.
  virtual void browse(uint64_t handle, const std::vector<uint8_t> &add,
                      const std::vector<uint8_t> &drop) = 0;
  /// The core's `unlisten`: the advertisement and the browse end.
  virtual void unadvertise(uint64_t handle) = 0;
  /// An action's fetch, redirects not followed: the action's `fetch` follows them itself, as
  /// Convex's runtime does.
  virtual void fetch(const std::string &method, const std::string &url, const Headers &headers,
                     std::optional<std::string> body, Answer<Fetched> done) = 0;

  /// What the secret slot `name` beside the store at `store` holds, none when it is empty
  /// (docs/spec/sync/keys.yaml, Slot), in the Keychain access group `group` on iOS where one is
  /// given; a refusal's text is the typed failure record JavaScript decodes. The caller wipes the
  /// seed it is answered. A `synced` slot, a `recovery` slot, lives in the platform's end-to-end
  /// encrypted credential sync as the platform's native library keeps it, every other on this
  /// device alone; `count`, docs/spec/storage/durability.md, Marker.
  virtual void slotRead(const std::string &store, const std::string &name, bool synced,
                        const std::optional<std::string> &group, std::optional<uint32_t> count,
                        Answer<std::optional<std::vector<uint8_t>>> done) = 0;
  /// Writes `secret` to the empty slot `name` beside the store at `store`, durably, before `done`,
  /// in `group` as `slotRead`; `secret` is lent for the call, which copies what it keeps.
  virtual void slotFill(const std::string &store, const std::string &name, bool synced,
                        const std::optional<std::string> &group,
                        const std::vector<uint8_t> &secret, std::optional<uint32_t> count,
                        Done done) = 0;
  /// docs/spec/storage/durability.md, Marker
  virtual void slotMark(const std::string &store, const std::string &name, uint32_t count,
                        Done done) = 0;
  /// Removes the slot `name` beside the store at `store`, durably, before `done`, in `group` as
  /// `slotRead`; an absent slot is empty already.
  virtual void slotEmpty(const std::string &store, const std::string &name, bool synced,
                         const std::optional<std::string> &group, Done done) = 0;
  /// Removes the slots a reset of the store at `store` clears, before `done`: every slot a host
  /// files beside the store, its key's and each principal's, and where slots live apart from it
  /// (the Keychain, in `group` as `slotRead`) its key's, `name`; an absent slot is cleared.
  virtual void slotClear(const std::string &store, const std::string &name,
                         const std::optional<std::string> &group, Done done) = 0;

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  virtual Memory memory() = 0;
  virtual void hold(bool closed) = 0;
#endif
};

}  // namespace convex_embedded

#endif
