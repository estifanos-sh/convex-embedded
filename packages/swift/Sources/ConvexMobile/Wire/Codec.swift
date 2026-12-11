import Foundation

/// docs/spec/runtime/swift.yaml, Codec
enum Wire {}

extension Wire {
  /// docs/spec/runtime/swift.yaml, Codec
  struct Malformed: Error {
    let message: String
  }

  /// docs/spec/runtime/swift.yaml, Codec
  struct Refused: Error {
    let failure: Failure
  }

  /// docs/spec/runtime/value.yaml, Encoded; docs/spec/runtime/swift.yaml, Codec
  struct Value {
    var encoded: [UInt8]
  }

  /// docs/spec/runtime/calls.yaml, Protocol
  protocol Transport {
    func call(_ request: [UInt8]) async throws -> [UInt8]
  }

  enum Reply {
    /// docs/spec/runtime/swift.yaml, Codec
    static func read<T>(_ bytes: [UInt8], _ read: (Reader) throws -> T) throws -> T {
      let input = Reader(bytes)
      if try input.tag(2) == 1 { throw Refused(failure: try Wire.readFailure(input)) }
      let value = try read(input)
      try input.finish()
      return value
    }
  }

  /// docs/spec/runtime/value.yaml, Encoded; docs/spec/runtime/swift.yaml, Codec
  fileprivate enum Tag {
    static let null: UInt8 = 0
    static let int64: UInt8 = 1
    static let float64: UInt8 = 2
    static let `false`: UInt8 = 3
    static let `true`: UInt8 = 4
    static let string: UInt8 = 5
    static let bytes: UInt8 = 6
    static let array: UInt8 = 7
    static let object: UInt8 = 8
    static let commitTs: UInt8 = 9
    static let id: UInt8 = 10
  }

  /// docs/spec/runtime/swift.yaml, Codec
  final class Writer {
    /// docs/spec/runtime/swift.yaml, Codec
    private var buffer: [UInt8] = []

    init() { buffer.reserveCapacity(64) }

    func finish() -> [UInt8] { buffer }

    func bool(_ value: Bool) { buffer.append(value ? 1 : 0) }

    /// docs/spec/runtime/value.yaml, Integers
    private func varint(_ value: UInt64) {
      var rest = value
      while rest >= 0x80 {
        buffer.append(UInt8(truncatingIfNeeded: rest) | 0x80)
        rest >>= 7
      }
      buffer.append(UInt8(rest))
    }

    func u32(_ value: UInt32) { varint(UInt64(value)) }

    /// docs/spec/runtime/value.yaml, Integers
    func i64(_ value: Int64) { varint(UInt64(bitPattern: (value << 1) ^ (value >> 63))) }

    func f64(_ value: Double) {
      withUnsafeBytes(of: value.bitPattern.littleEndian) { buffer.append(contentsOf: $0) }
    }

    func bytes(_ value: [UInt8]) {
      varint(UInt64(value.count))
      buffer.append(contentsOf: value)
    }

    func str(_ value: String) {
      varint(UInt64(value.utf8.count))
      buffer.append(contentsOf: value.utf8)
    }

    func value(_ value: Value) throws { buffer.append(contentsOf: value.encoded) }

    func list<T>(_ items: [T], _ write: (T) throws -> Void) throws {
      varint(UInt64(items.count))
      for item in items { try write(item) }
    }

    /// docs/spec/runtime/value.yaml, Encoded
    func map<T>(_ values: [String: T], _ write: (T) throws -> Void) throws {
      varint(UInt64(values.count))
      for key in values.keys.sorted(by: { $0.utf8.lexicographicallyPrecedes($1.utf8) }) {
        str(key)
        if let value = values[key] { try write(value) }
      }
    }

    func option<T>(_ value: T?, _ write: (T) throws -> Void) throws {
      guard let value else { return buffer.append(0) }
      buffer.append(1)
      try write(value)
    }
  }

  /// docs/spec/runtime/swift.yaml, Codec
  final class Reader {
    private let message: [UInt8]
    private var at = 0

    init(_ message: [UInt8]) {
      self.message = message
    }

    var done: Bool { at == message.count }

    private func refuse(_ expected: String) -> Malformed {
      Malformed(message: "binding message: expected \(expected) at byte \(at)")
    }

    func finish() throws {
      if at != message.count { throw refuse("the end of the message") }
    }

    func byte() throws -> UInt8 {
      guard at < message.count else { throw refuse("a byte") }
      defer { at += 1 }
      return message[at]
    }

    func bool() throws -> Bool {
      let byte = try byte()
      if byte > 1 { throw refuse("a boolean") }
      return byte == 1
    }

    /// docs/spec/runtime/value.yaml, Integers
    private func varint() throws -> UInt64 {
      var value: UInt64 = 0
      for group in 0..<10 {
        let byte = try byte()
        if group == 9 && byte > 1 { throw refuse("a varint within 64 bits") }
        value |= UInt64(byte & 0x7f) << (7 * UInt64(group))
        if byte < 0x80 {
          if byte == 0 && group > 0 { throw refuse("a varint without trailing zero groups") }
          return value
        }
      }
      throw refuse("a varint within 64 bits")
    }

    func u32() throws -> UInt32 {
      guard let value = UInt32(exactly: try varint()) else {
        throw refuse("a 32-bit unsigned integer")
      }
      return value
    }

    private func count() throws -> Int {
      let count = try varint()
      guard count <= UInt64(message.count - at) else { throw refuse("a count within the message") }
      return Int(count)
    }

    func tag(_ variants: Int) throws -> Int {
      let tag = try varint()
      guard tag < UInt64(variants) else { throw refuse("a declared variant") }
      return Int(tag)
    }

    func i64() throws -> Int64 {
      let value = try varint()
      return Int64(bitPattern: (value >> 1) ^ (0 &- (value & 1)))
    }

    func f64() throws -> Double {
      guard at + 8 <= message.count else { throw refuse("an 8-byte float") }
      var bits: UInt64 = 0
      for index in 0..<8 { bits |= UInt64(message[at + index]) << (8 * UInt64(index)) }
      at += 8
      return Double(bitPattern: bits)
    }

    func bytes() throws -> [UInt8] {
      let length = try count()
      defer { at += length }
      return Array(message[at..<at + length])
    }

    func str() throws -> String {
      let length = try count()
      guard let text = String(bytes: message[at..<at + length], encoding: .utf8) else {
        throw refuse("UTF-8 text")
      }
      at += length
      return text
    }

    func list<T>(_ read: () throws -> T) throws -> [T] {
      let count = try count()
      var values: [T] = []
      values.reserveCapacity(count)
      for _ in 0..<count { values.append(try read()) }
      return values
    }

    /// docs/spec/runtime/value.yaml, Encoded
    func map<T>(_ read: () throws -> T) throws -> [String: T] {
      let count = try count()
      var values: [String: T] = [:]
      var last: String?
      for _ in 0..<count {
        let key = try str()
        if let last, !last.utf8.lexicographicallyPrecedes(key.utf8) {
          throw refuse("map keys in ascending order")
        }
        last = key
        values[key] = try read()
      }
      return values
    }

    func option<T>(_ read: () throws -> T) throws -> T? {
      try bool() ? try read() : nil
    }

    /// docs/spec/runtime/swift.yaml, Codec
    func value() throws -> Value {
      let start = at
      try skip(depth: 0)
      return Value(encoded: Array(message[start..<at]))
    }

    private func skip(depth: Int) throws {
      switch try byte() {
      case Tag.null, Tag.false, Tag.true, Tag.commitTs: return
      case Tag.int64: _ = try varint()
      case Tag.float64: _ = try f64()
      case Tag.string, Tag.bytes: at += try count()
      case Tag.id:
        at += try count()
        guard at + 16 <= message.count else { throw refuse("sixteen bytes of an id") }
        at += 16
      case Tag.array, Tag.object:
        guard depth < Limits.valueNesting else { throw refuse("a value nested within the depth limit") }
        let object = message[at - 1] == Tag.object
        for _ in 0..<(try count()) {
          if object { at += try count() }
          try skip(depth: depth + 1)
        }
      default:
        at -= 1
        throw refuse("a value tag")
      }
    }
  }
}
