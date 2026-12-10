#ifndef CONVEX_EMBEDDED_VIEWED_HPP
#define CONVEX_EMBEDDED_VIEWED_HPP

#include <jsi/jsi.h>

#include <cstddef>
#include <cstdint>
#include <utility>

namespace convex_embedded {

/// The bytes a `Uint8Array` views, where its buffer holds them; throws where its offset and length
/// do not lie inside that buffer.
inline std::pair<uint8_t *, size_t> viewed(facebook::jsi::Runtime &runtime,
                                           const facebook::jsi::Object &view) {
  facebook::jsi::ArrayBuffer buffer =
      view.getProperty(runtime, "buffer").asObject(runtime).getArrayBuffer(runtime);
  double offset = view.getProperty(runtime, "byteOffset").asNumber();
  double length = view.getProperty(runtime, "byteLength").asNumber();
  if (!(offset >= 0 && length >= 0 &&
        offset + length <= static_cast<double>(buffer.size(runtime)))) {
    throw facebook::jsi::JSError(runtime, "the view's bytes lie outside its buffer");
  }
  return {buffer.data(runtime) + static_cast<size_t>(offset), static_cast<size_t>(length)};
}

}  // namespace convex_embedded

#endif
