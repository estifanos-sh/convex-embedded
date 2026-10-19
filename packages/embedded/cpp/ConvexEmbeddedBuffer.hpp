#ifndef CONVEX_EMBEDDED_BUFFER_HPP
#define CONVEX_EMBEDDED_BUFFER_HPP

#include <cstddef>
#include <cstdint>
#include <string>

#include "convex_embedded_mobile.h"

namespace convex_embedded {

/// A `CemBuffer` the library handed over, freed once when this goes. `out()` is where a call that
/// reports a failure or answers in a buffer writes it.
class Buffer {
 public:
  Buffer() = default;
  explicit Buffer(CemBuffer buffer) noexcept : buffer_(buffer) {}
  Buffer(const Buffer &) = delete;
  Buffer &operator=(const Buffer &) = delete;
  ~Buffer() { cem_buffer_free(buffer_); }

  CemBuffer *out() noexcept { return &buffer_; }
  const uint8_t *data() const noexcept { return buffer_.ptr; }
  size_t size() const noexcept { return buffer_.len; }
  bool empty() const noexcept { return buffer_.len == 0; }
  std::string text() const {
    return buffer_.len == 0 ? std::string()
                            : std::string(reinterpret_cast<const char *>(buffer_.ptr), buffer_.len);
  }

 private:
  CemBuffer buffer_{nullptr, 0, 0};
};

}  // namespace convex_embedded

#endif
