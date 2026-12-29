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

/// docs/spec/runtime/native.yaml, Once
using Done = std::function<void(std::string error)>;

/// docs/spec/runtime/native.yaml, Once
template <typename T>
using Answer = std::function<void(std::string error, T value)>;

struct Blob {
  bool present = false;
  std::string id;
  double size = 0;
  /// docs/spec/runtime/native.yaml, Failure
  std::string refused;
};

/// docs/spec/runtime/native.yaml, Origin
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

/// docs/spec/runtime/native.yaml, Platform, Once
class Platform {
 public:
  virtual ~Platform() = default;

  static std::shared_ptr<Platform> open();

  /// docs/spec/patterns.yaml, Contained
  virtual std::string resolve(const std::string &path) = 0;
  /// docs/spec/runtime/native.yaml, Origin; docs/spec/patterns.yaml, Contained
  virtual Origin origin() = 0;
  /// docs/spec/storage/cipher.md, Key; docs/spec/runtime/native.yaml, Failure
  virtual void key(const std::string &store, const std::optional<std::string> &group,
                   Answer<std::vector<uint8_t>> done) = 0;
  /// docs/spec/runtime/native.yaml, Platform
  virtual void opened(uint64_t handle, const std::string &store,
                      const std::optional<std::string> &group) = 0;
  /// docs/spec/runtime/native.yaml, Turn
  virtual void perform(uint64_t handle, const uint8_t *effects, size_t length) = 0;
  /// docs/spec/runtime/native.yaml, Closed
  virtual std::shared_ptr<void> closing(uint64_t handle) = 0;

  virtual void exportFile(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                          std::optional<std::string> contentType,
                          Answer<std::optional<std::string>> done) = 0;
  virtual void releaseFile(uint64_t handle, const std::string &url) = 0;
  virtual void importBlob(uint64_t handle, const std::string &blobId, uint64_t offset,
                          uint64_t size, uint32_t op, uint32_t chunk, Done done) = 0;
  virtual void exportBlob(uint64_t handle, const std::string &key, uint32_t op, uint64_t size,
                          Answer<Blob> done) = 0;

  /// docs/spec/runtime/native.yaml, Cleared
  virtual void slotClear(const std::string &store, const std::string &name,
                         const std::optional<std::string> &group, Done done) = 0;

#ifdef CONVEX_EMBEDDED_DIAGNOSTICS
  virtual Memory memory() = 0;
#endif
};

}  // namespace convex_embedded

#endif
