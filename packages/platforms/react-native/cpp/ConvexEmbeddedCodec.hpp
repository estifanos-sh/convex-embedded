#ifndef CONVEX_EMBEDDED_CODEC_HPP
#define CONVEX_EMBEDDED_CODEC_HPP

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string>
#include <utility>
#include <vector>

namespace convex_embedded {

/// Writes the core's binding encoding (`crates/value/src/reader.rs` reads it): minimal LEB128
/// varints, zigzag signed numbers, little-endian floats, one byte per flag, and counted bytes.
class Writer {
 public:
  /// Room for an input a platform gives on its own, so the one that carries a seed is written
  /// without the buffer moving and leaving a copy of it behind.
  Writer() { out_.reserve(64); }

  void u64(uint64_t value) {
    while (value >= 0x80) {
      out_.push_back(static_cast<uint8_t>(value | 0x80));
      value >>= 7;
    }
    out_.push_back(static_cast<uint8_t>(value));
  }

  void u32(uint32_t value) { u64(value); }

  void i64(int64_t value) {
    u64((static_cast<uint64_t>(value) << 1) ^ static_cast<uint64_t>(value >> 63));
  }

  void boolean(bool value) { out_.push_back(value ? 1 : 0); }

  void f64(double value) {
    uint8_t raw[sizeof value];
    std::memcpy(raw, &value, sizeof value);
    out_.insert(out_.end(), raw, raw + sizeof value);
  }

  void str(const std::string &value) {
    u64(value.size());
    out_.insert(out_.end(), value.begin(), value.end());
  }

  void bytes(const std::vector<uint8_t> &value) {
    u64(value.size());
    out_.insert(out_.end(), value.begin(), value.end());
  }

  std::vector<uint8_t> finish() { return std::move(out_); }

 private:
  std::vector<uint8_t> out_;
};

}  // namespace convex_embedded

#endif
