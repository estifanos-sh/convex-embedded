#ifndef CONVEX_EMBEDDED_VIEWED_HPP
#define CONVEX_EMBEDDED_VIEWED_HPP

#include <jsi/jsi.h>

#include <cstddef>
#include <cstdint>
#include <utility>

namespace convex_embedded {

/// The bytes a `Uint8Array` views, where its buffer holds them.
inline std::pair<const uint8_t *, size_t> viewed(facebook::jsi::Runtime &runtime,
                                                 const facebook::jsi::Value &value) {
  facebook::jsi::Object view = value.asObject(runtime);
  facebook::jsi::ArrayBuffer buffer =
      view.getProperty(runtime, "buffer").asObject(runtime).getArrayBuffer(runtime);
  size_t offset = static_cast<size_t>(view.getProperty(runtime, "byteOffset").asNumber());
  size_t length = static_cast<size_t>(view.getProperty(runtime, "byteLength").asNumber());
  return {buffer.data(runtime) + offset, length};
}

}  // namespace convex_embedded

#endif
