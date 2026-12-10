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

struct Blob {
  bool present = false;
  std::string id;
  double size = 0;
  /// The refusal's text, where the platform's heap cannot hold the file's bytes.
  std::string refused;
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
 * What the platform does for the module. The effects a store's core asks of the device (its
 * socket, transfers, fetches, secret slots and DNS-SD) the platform hands whole to its native
 * library's performer (`ConvexMobile`'s and the Kotlin library's `Platform`), as the library's own
 * stores do, which reaches the store by its handle and answers through the library. What only React
 * Native has stays here: the key read before the open, files in the store's cache directory and
 * React Native's blob module. Every `Done` and `Answer` is called exactly once, from whichever
 * thread finished.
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
  /// The 32-byte key of the store at `store`, read from its slot, or drawn and filled there, before
  /// the library reads any byte of the store (docs/spec/storage/cipher.md, Key), in the Keychain
  /// access group `group` on iOS where one is given; a refusal's text is the typed failure record
  /// the open rejects with. The caller wipes the key it is answered.
  virtual void key(const std::string &store, const std::optional<std::string> &group,
                   Answer<std::vector<uint8_t>> done) = 0;
  /// The store `handle` was opened at `store`: its files directory is made, and the native
  /// library's performer starts, following the device's network.
  virtual void opened(uint64_t handle, const std::string &store,
                      const std::optional<std::string> &group) = 0;
  /// The effects of a turn of the store `handle` the platform performs (`CemPerformer::perform`),
  /// lent for the call, which the native library's performer starts; throws where they do not read
  /// as a turn's.
  virtual void perform(uint64_t handle, const uint8_t *effects, size_t length) = 0;
  /// The store `handle` closes: its downloads, sockets and files go, before the library closes it.
  /// The close keeps what this answers until the library closed the store: iOS's background time.
  virtual std::shared_ptr<void> closing(uint64_t handle) = 0;

  virtual void exportFile(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                          std::optional<std::string> contentType,
                          Answer<std::optional<std::string>> done) = 0;
  virtual void releaseFile(uint64_t handle, const std::string &url) = 0;
  virtual void importBlob(uint64_t handle, const std::string &blobId, uint64_t offset,
                          uint64_t size, uint32_t op, uint32_t chunk, Done done) = 0;
  virtual void exportBlob(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                          Answer<Blob> done) = 0;

  /// Removes the slots a reset of the store at `store` clears, before `done`: every slot a host
  /// files beside the store, its key's and each principal's, and where slots live apart from it
  /// (the Keychain, in `group`) its key's, `name`; an absent slot is cleared.
  virtual void slotClear(const std::string &store, const std::string &name,
                         const std::optional<std::string> &group, Done done) = 0;

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  virtual Memory memory() = 0;
#endif
};

}  // namespace convex_embedded

#endif
