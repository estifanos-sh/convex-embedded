#ifndef CONVEX_EMBEDDED_CODEC_HPP
#define CONVEX_EMBEDDED_CODEC_HPP

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

namespace convex_embedded {

/// Reads the core's binding encoding (`crates/value/src/reader.rs`): minimal LEB128 varints,
/// zigzag signed numbers, little-endian floats, one byte per flag, and counted bytes. Bytes that
/// are not one throw `std::runtime_error`.
class Reader {
 public:
  Reader(const uint8_t *bytes, size_t size) noexcept : bytes_(bytes), size_(size) {}

  bool done() const noexcept { return at_ == size_; }

  uint64_t u64() {
    uint64_t value = 0;
    for (unsigned shift = 0; shift < 64; shift += 7) {
      uint8_t group = byte();
      value |= static_cast<uint64_t>(group & 0x7f) << shift;
      if ((group & 0x80) == 0) return value;
    }
    throw std::runtime_error("the core's bytes hold a varint past 64 bits");
  }

  uint32_t u32() {
    uint64_t value = u64();
    if (value > UINT32_MAX) throw std::runtime_error("the core's bytes hold a u32 past its range");
    return static_cast<uint32_t>(value);
  }

  int64_t i64() {
    uint64_t folded = u64();
    return static_cast<int64_t>(folded >> 1) ^ -static_cast<int64_t>(folded & 1);
  }

  bool boolean() {
    uint8_t value = byte();
    if (value > 1) throw std::runtime_error("the core's bytes hold a flag that is not one");
    return value == 1;
  }

  double f64() {
    need(8);
    double value = 0;
    std::memcpy(&value, bytes_ + at_, sizeof value);
    at_ += 8;
    return value;
  }

  uint64_t tag(uint64_t variants) {
    uint64_t value = u64();
    if (value >= variants) throw std::runtime_error("the core's bytes hold an undeclared variant");
    return value;
  }

  size_t count() {
    uint64_t value = u64();
    if (value > size_ - at_) throw std::runtime_error("the core's bytes hold a count past their end");
    return static_cast<size_t>(value);
  }

  std::string str() {
    size_t length = count();
    std::string value(reinterpret_cast<const char *>(bytes_ + at_), length);
    at_ += length;
    return value;
  }

  std::vector<uint8_t> bytes() {
    size_t length = count();
    std::vector<uint8_t> value(bytes_ + at_, bytes_ + at_ + length);
    at_ += length;
    return value;
  }

 private:
  void need(size_t length) const {
    if (length > size_ - at_) throw std::runtime_error("the core's bytes end early");
  }

  uint8_t byte() {
    need(1);
    return bytes_[at_++];
  }

  const uint8_t *bytes_;
  size_t size_;
  size_t at_ = 0;
};

/// Writes the encoding `Reader` reads.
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
