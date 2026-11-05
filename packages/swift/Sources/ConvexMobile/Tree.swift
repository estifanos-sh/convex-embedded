import Foundation

/// docs/spec/queries/watches.yaml, Shared
final class Node {
  enum Kind {
    case null
    case bool(Bool)
    case number(Double)
    /// Spelled with neither fraction nor exponent within 64 bits: exact, as `JSONDecoder` reads it.
    case integer(UInt64, negative: Bool)
    case string(String)
    case array([Node])
    /// Sorted by key: a dictionary's buckets would hold each object half empty.
    case object([Field])
  }

  typealias Field = (key: String, node: Node)

  struct Unlanded: Error {}

  let kind: Kind
  /// What the last decode made of it, a `Decoded`, which a later decode reaches again while it
  /// stays held; or, on an array until a decode reads it, the `Replaced` decoded node an edit made it for.
  fileprivate var decoded: AnyObject?

  init(_ kind: Kind) {
    self.kind = kind
  }

  private init(_ kind: Kind, replacing old: Node) {
    self.kind = kind
    guard case .array = kind else { return }
    decoded = old.decoded is Replaced || old.decoded == nil ? old.decoded : Replaced(old)
  }

  static func read(_ encoded: [UInt8]) throws -> Node {
    try read(json: Core.json(encoded))
  }

  static func read(json: String) throws -> Node {
    var json = json
    return try json.withUTF8 { bytes in
      var reader = Reader(bytes)
      return try reader.document()
    }
  }

  /// Its Convex JSON as `storage::json::write` spells it.
  func json(capacity: Int) -> String {
    var out: [UInt8] = []
    out.reserveCapacity(capacity)
    write(&out)
    return String(decoding: out, as: UTF8.self)
  }

  private func write(_ out: inout [UInt8]) {
    switch kind {
    case .null: out.append(contentsOf: "null".utf8)
    case .bool(let value): out.append(contentsOf: (value ? "true" : "false").utf8)
    case .number(let value): Node.number(value, &out)
    case .integer(let magnitude, let negative): Node.number(Node.double(magnitude, negative), &out)
    case .string(let value): Node.quoted(value, &out)
    case .array(let items):
      out.append(UInt8(ascii: "["))
      for (at, item) in items.enumerated() {
        if at > 0 { out.append(UInt8(ascii: ",")) }
        item.write(&out)
      }
      out.append(UInt8(ascii: "]"))
    case .object(let fields):
      out.append(UInt8(ascii: "{"))
      for (at, field) in fields.enumerated() {
        if at > 0 { out.append(UInt8(ascii: ",")) }
        Node.quoted(field.key, &out)
        out.append(UInt8(ascii: ":"))
        field.node.write(&out)
      }
      out.append(UInt8(ascii: "}"))
    }
  }

  private static func quoted(_ text: String, _ out: inout [UInt8]) {
    out.append(UInt8(ascii: "\""))
    text.utf8.withContiguousStorageIfAvailable { quoted($0, &out) } ?? quoted(text.utf8, &out)
    out.append(UInt8(ascii: "\""))
  }

  /// A bridged string's bytes read once through its contiguous storage, not per byte.
  private static func quoted(_ text: some Sequence<UInt8>, _ out: inout [UInt8]) {
    for byte in text {
      let escaped: UInt8? =
        switch byte {
        case UInt8(ascii: "\""), UInt8(ascii: "\\"): byte
        case 0x0a: UInt8(ascii: "n")
        case 0x0d: UInt8(ascii: "r")
        case 0x09: UInt8(ascii: "t")
        case 0x08: UInt8(ascii: "b")
        case 0x0c: UInt8(ascii: "f")
        case 0..<0x20: UInt8(ascii: "u")
        default: nil
        }
      guard let escaped else {
        out.append(byte)
        continue
      }
      out.append(UInt8(ascii: "\\"))
      out.append(escaped)
      if escaped == UInt8(ascii: "u") {
        out.append(contentsOf: "00".utf8)
        out.append(hex[Int(byte >> 4)])
        out.append(hex[Int(byte & 0x0f)])
      }
    }
  }

  private static let hex = Array("0123456789abcdef".utf8)

  fileprivate static func double(_ magnitude: UInt64, _ negative: Bool) -> Double {
    negative ? -Double(magnitude) : Double(magnitude)
  }

  fileprivate static func number(_ value: Double, _ out: inout [UInt8]) {
    if value == 0 { return out.append(UInt8(ascii: "0")) }
    if value < 0 { out.append(UInt8(ascii: "-")) }
    let magnitude = value.magnitude
    if magnitude < 0x1p53 && magnitude.rounded(.towardZero) == magnitude {
      return out.append(contentsOf: String(Int64(magnitude)).utf8)
    }
    let written = magnitude.description.utf8
    withUnsafeTemporaryAllocation(of: UInt8.self, capacity: written.count) { digits in
      var (k, whole, leading, exponent, sign) = (0, 0, 0, 0, 1)
      var (fraction, scaled) = (false, false)
      for byte in written {
        switch byte {
        case UInt8(ascii: "."): fraction = true
        case UInt8(ascii: "e"): scaled = true
        case UInt8(ascii: "-"): sign = -1
        case UInt8(ascii: "+"): break
        case _ where scaled: exponent = exponent * 10 + Int(byte - UInt8(ascii: "0"))
        default:
          if !fraction { whole += 1 }
          if k == 0 && byte == UInt8(ascii: "0") {
            leading += 1
          } else {
            digits[k] = byte
            k += 1
          }
        }
      }
      while k > 0 && digits[k - 1] == UInt8(ascii: "0") { k -= 1 }
      let n = whole + sign * exponent - leading
      let zero = UInt8(ascii: "0")
      let all = UnsafeBufferPointer(rebasing: digits[..<k])
      if k <= n && n <= 21 {
        out.append(contentsOf: all)
        out.append(contentsOf: repeatElement(zero, count: n - k))
      } else if 0 < n && n <= 21 {
        out.append(contentsOf: all[..<n])
        out.append(UInt8(ascii: "."))
        out.append(contentsOf: all[n...])
      } else if -6 < n && n <= 0 {
        out.append(contentsOf: [zero, UInt8(ascii: ".")])
        out.append(contentsOf: repeatElement(zero, count: -n))
        out.append(contentsOf: all)
      } else {
        out.append(all[0])
        if k > 1 {
          out.append(UInt8(ascii: "."))
          out.append(contentsOf: all[1...])
        }
        out.append(contentsOf: (n > 0 ? "e+" : "e-").utf8)
        out.append(contentsOf: String((n - 1).magnitude).utf8)
      }
    }
  }

  func landing(_ edits: [Wire.WatchEdit], _ encoded: [UInt8]) throws -> Node {
    guard case .array(let puts) = try Node.read(encoded).kind else { throw Unlanded() }
    var next = 0
    func take(_ count: Int) throws -> ArraySlice<Node> {
      guard next + count <= puts.count else { throw Unlanded() }
      next += count
      return puts[(next - count)..<next]
    }
    var root = self
    for edit in edits {
      switch edit {
      case .set(let path):
        guard let put = try take(1).first else { throw Unlanded() }
        root = try root.edited(path[...]) { _ in put }
      case .remove(let path):
        root = try root.edited(path[...]) { _ in nil }
      case .splice(let path, let at, let cut, let count):
        let put = try take(Int(count))
        root = try root.edited(path[...], whole: true) { node in
          guard let node, case .array(let held) = node.kind, Int(at) + Int(cut) <= held.count else { throw Unlanded() }
          return Node(.array(held.spliced(Int(at), Int(at) + Int(cut), put)), replacing: node)
        }
      case .text(let path, let at, let cut, let put):
        root = try root.edited(path[...], whole: true) { node in
          guard case .string(let held) = node?.kind else { throw Unlanded() }
          let units = Array(held.utf16)
          guard Int(at) + Int(cut) <= units.count else { throw Unlanded() }
          let spliced = units[..<Int(at)] + Array(put.utf16) + units[(Int(at) + Int(cut))...]
          return Node(.string(String(decoding: spliced, as: UTF16.self)))
        }
      }
    }
    return root
  }

  private func edited(
    _ path: ArraySlice<String>, whole: Bool = false, _ change: (Node?) throws -> Node?
  ) throws -> Node {
    guard let key = path.first else {
      guard whole, let changed = try change(self) else { throw Unlanded() }
      return changed
    }
    let rest = path.dropFirst()
    let last = rest.isEmpty && !whole
    switch kind {
    case .object(let fields):
      let at = Node.index(fields, key)
      let found = at < fields.count && fields[at].key == key
      let changed: Node?
      if last {
        changed = try change(found ? fields[at].node : nil)
      } else {
        guard found else { throw Unlanded() }
        changed = try fields[at].node.edited(rest, whole: whole, change)
      }
      let put = changed.map { [(key: key, node: $0)] } ?? []
      return Node(.object(fields.spliced(at, found ? at + 1 : at, put)), replacing: self)
    case .array(let items):
      guard let index = Int(key), items.indices.contains(index) else { throw Unlanded() }
      let changed: Node
      if last {
        guard let node = try change(items[index]) else { throw Unlanded() }
        changed = node
      } else {
        changed = try items[index].edited(rest, whole: whole, change)
      }
      return Node(.array(items.spliced(index, index + 1, CollectionOfOne(changed))), replacing: self)
    default:
      throw Unlanded()
    }
  }

  fileprivate static func index(_ fields: [Field], _ key: String) -> Int {
    var (low, high) = (0, fields.count)
    while low < high {
      let middle = (low + high) / 2
      if fields[middle].key < key { low = middle + 1 } else { high = middle }
    }
    return low
  }

  fileprivate static func field(_ fields: [Field], _ key: String) -> Node? {
    let at = index(fields, key)
    return at < fields.count && fields[at].key == key ? fields[at].node : nil
  }

  func decode<T: Decodable>(_ type: T.Type) throws -> T {
    try TreeDecoder(node: self, codingPath: []).decode(type)
  }
}

/// docs/spec/queries/watches.yaml, Shared
private protocol Spliced {
  static func spliced(_ made: Any, _ prior: [Node], _ items: [Node], _ decoder: TreeDecoder) throws -> Any?
}

extension Array: Spliced where Element: Decodable {
  fileprivate static func spliced(_ made: Any, _ prior: [Node], _ items: [Node], _ decoder: TreeDecoder) throws
    -> Any?
  {
    guard let list = made as? [Element], list.count == prior.count else { return nil }
    let shorter = Swift.min(prior.count, items.count)
    var head = 0
    while head < shorter && prior[head] === items[head] { head += 1 }
    var tail = 0
    while tail < shorter - head && prior[prior.count - 1 - tail] === items[items.count - 1 - tail] { tail += 1 }
    let middle = try (head..<items.count - tail).map { try decoder.item(items, $0, Element.self) }
    return list.spliced(head, prior.count - tail, middle)
  }
}

extension Array {
  /// Writing into a shared buffer copies it to one of twice its capacity.
  fileprivate func spliced(_ at: Int, _ end: Int, _ put: some Collection<Element>) -> [Element] {
    var made: [Element] = []
    made.reserveCapacity(count - (end - at) + put.count)
    made.append(contentsOf: self[..<at])
    made.append(contentsOf: put)
    made.append(contentsOf: self[end...])
    return made
  }
}

/// Convex JSON as `storage::json::write` writes it, read straight into nodes: RFC 8259 text, each
/// object's keys strictly ascending (docs/spec/runtime/limits/documents.yaml, Document).
private struct Reader {
  /// A tagged value (`$integer`, `$bytes`) is an object one level below the deepest container.
  private static let nesting = Wire.Limits.valueNesting + 1

  private let bytes: UnsafeBufferPointer<UInt8>
  private var at = 0
  private var depth = 0
  private var items: [Node] = []
  private var fields: [Node.Field] = []
  private var text: [UInt8] = []

  init(_ bytes: UnsafeBufferPointer<UInt8>) {
    self.bytes = bytes
  }

  /// What `JSONSerialization` throws for text it cannot read, so the client reports it alike.
  private static var corrupt: CocoaError { CocoaError(.propertyListReadCorrupt) }

  private var byte: UInt8 { at < bytes.count ? bytes[at] : 0 }

  mutating func document() throws -> Node {
    let node = try value()
    space()
    guard at == bytes.count else { throw Reader.corrupt }
    return node
  }

  private mutating func value() throws -> Node {
    space()
    switch byte {
    case UInt8(ascii: "{"): return try object()
    case UInt8(ascii: "["): return try array()
    case UInt8(ascii: "\""): return Node(.string(try string()))
    case UInt8(ascii: "t"):
      try word("true")
      return Node(.bool(true))
    case UInt8(ascii: "f"):
      try word("false")
      return Node(.bool(false))
    case UInt8(ascii: "n"):
      try word("null")
      return Node(.null)
    default: return try number()
    }
  }

  private mutating func space() {
    while true {
      switch byte {
      case 0x20, 0x09, 0x0a, 0x0d: at += 1
      default: return
      }
    }
  }

  private mutating func skip(_ expected: UInt8) throws {
    guard byte == expected else { throw Reader.corrupt }
    at += 1
  }

  private mutating func word(_ spelled: String) throws {
    for expected in spelled.utf8 { try skip(expected) }
  }

  private mutating func more() -> Bool {
    space()
    guard byte == UInt8(ascii: ",") else { return false }
    at += 1
    return true
  }

  private mutating func enter() throws {
    at += 1
    depth += 1
    guard depth <= Reader.nesting else { throw Reader.corrupt }
    space()
  }

  private mutating func object() throws -> Node {
    try enter()
    let start = fields.count
    if byte != UInt8(ascii: "}") {
      repeat {
        space()
        guard byte == UInt8(ascii: "\"") else { throw Reader.corrupt }
        let key = try string()
        if fields.count > start, !(fields[fields.count - 1].key < key) { throw Reader.corrupt }
        space()
        try skip(UInt8(ascii: ":"))
        fields.append((key: key, node: try value()))
      } while more()
    }
    try skip(UInt8(ascii: "}"))
    depth -= 1
    let node = Node(.object([].spliced(0, 0, fields[start...])))
    fields.removeSubrange(start...)
    return node
  }

  private mutating func array() throws -> Node {
    try enter()
    let start = items.count
    if byte != UInt8(ascii: "]") {
      repeat { items.append(try value()) } while more()
    }
    try skip(UInt8(ascii: "]"))
    depth -= 1
    let node = Node(.array([].spliced(0, 0, items[start...])))
    items.removeSubrange(start...)
    return node
  }

  private mutating func string() throws -> String {
    at += 1
    text.removeAll(keepingCapacity: true)
    var run = at
    while byte != UInt8(ascii: "\"") {
      switch byte {
      case 0..<0x20: throw Reader.corrupt
      case UInt8(ascii: "\\"):
        text.append(contentsOf: UnsafeBufferPointer(rebasing: bytes[run..<at]))
        at += 1
        try escape()
        run = at
      default: at += 1
      }
    }
    text.append(contentsOf: UnsafeBufferPointer(rebasing: bytes[run..<at]))
    at += 1
    return String(decoding: text, as: UTF8.self)
  }

  private mutating func escape() throws {
    let escaped = byte
    at += 1
    switch escaped {
    case UInt8(ascii: "\""), UInt8(ascii: "\\"), UInt8(ascii: "/"): text.append(escaped)
    case UInt8(ascii: "b"): text.append(0x08)
    case UInt8(ascii: "f"): text.append(0x0c)
    case UInt8(ascii: "n"): text.append(0x0a)
    case UInt8(ascii: "r"): text.append(0x0d)
    case UInt8(ascii: "t"): text.append(0x09)
    case UInt8(ascii: "u"):
      var unit = try self.unit()
      if 0xd800..<0xdc00 ~= unit {
        try skip(UInt8(ascii: "\\"))
        try skip(UInt8(ascii: "u"))
        let low = try self.unit()
        guard 0xdc00..<0xe000 ~= low else { throw Reader.corrupt }
        unit = 0x10000 + (unit - 0xd800) << 10 + (low - 0xdc00)
      }
      guard let scalar = Unicode.Scalar(unit) else { throw Reader.corrupt }
      text.append(contentsOf: scalar.utf8)
    default: throw Reader.corrupt
    }
  }

  private mutating func unit() throws -> UInt32 {
    var unit: UInt32 = 0
    for _ in 0..<4 {
      let digit: UInt8
      switch byte {
      case UInt8(ascii: "0")...UInt8(ascii: "9"): digit = byte - UInt8(ascii: "0")
      case UInt8(ascii: "a")...UInt8(ascii: "f"): digit = byte - UInt8(ascii: "a") + 10
      case UInt8(ascii: "A")...UInt8(ascii: "F"): digit = byte - UInt8(ascii: "A") + 10
      default: throw Reader.corrupt
      }
      unit = unit << 4 | UInt32(digit)
      at += 1
    }
    return unit
  }

  private mutating func number() throws -> Node {
    let start = at
    let negative = byte == UInt8(ascii: "-")
    if negative { at += 1 }
    var magnitude: UInt64 = 0
    var exact = true
    var nonzero = false
    switch byte {
    case UInt8(ascii: "0"): at += 1
    case UInt8(ascii: "1")...UInt8(ascii: "9"):
      nonzero = true
      while case UInt8(ascii: "0")...UInt8(ascii: "9") = byte {
        let (tens, over) = magnitude.multipliedReportingOverflow(by: 10)
        let (sum, past) = tens.addingReportingOverflow(UInt64(byte - UInt8(ascii: "0")))
        exact = exact && !over && !past
        magnitude = sum
        at += 1
      }
    default: throw Reader.corrupt
    }
    if byte == UInt8(ascii: ".") {
      at += 1
      exact = false
      nonzero = try nonzeroDigits() || nonzero
    }
    if byte == UInt8(ascii: "e") || byte == UInt8(ascii: "E") {
      at += 1
      exact = false
      if byte == UInt8(ascii: "+") || byte == UInt8(ascii: "-") { at += 1 }
      _ = try nonzeroDigits()
    }
    if exact { return Node(.integer(magnitude, negative: negative)) }
    guard let value = Double(String(decoding: UnsafeBufferPointer(rebasing: bytes[start..<at]), as: UTF8.self)),
      value.isFinite, value != 0 || !nonzero
    else { throw Reader.corrupt }
    return Node(.number(value))
  }

  private mutating func nonzeroDigits() throws -> Bool {
    guard case UInt8(ascii: "0")...UInt8(ascii: "9") = byte else { throw Reader.corrupt }
    var nonzero = false
    while case UInt8(ascii: "0")...UInt8(ascii: "9") = byte {
      nonzero = nonzero || byte != UInt8(ascii: "0")
      at += 1
    }
    return nonzero
  }
}

private final class Replaced {
  let node: Node

  init(_ node: Node) {
    self.node = node
  }
}

private final class Decoded<T> {
  let value: T

  init(_ value: T) {
    self.value = value
  }
}

/// Reads as `JSONDecoder` with its default strategies.
private struct TreeDecoder: Decoder {
  let node: Node
  let codingPath: [CodingKey]
  var userInfo: [CodingUserInfoKey: Any] { [:] }

  func container<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
    guard case .object(let fields) = node.kind else { throw mismatch([String: Any].self) }
    return KeyedDecodingContainer(Keyed<Key>(fields: fields, decoder: self))
  }

  func unkeyedContainer() throws -> UnkeyedDecodingContainer {
    guard case .array(let items) = node.kind else { throw mismatch([Any].self) }
    return Unkeyed(items: items, decoder: self)
  }

  func singleValueContainer() throws -> SingleValueDecodingContainer { Single(decoder: self) }

  func child(_ node: Node, _ key: CodingKey) -> TreeDecoder {
    TreeDecoder(node: node, codingPath: codingPath + [key])
  }

  func item<T: Decodable>(_ items: [Node], _ at: Int, _ type: T.Type) throws -> T {
    try child(items[at], Index(at)).decode(type)
  }

  func mismatch(_ type: Any.Type) -> DecodingError {
    .typeMismatch(type, .init(codingPath: codingPath, debugDescription: "Expected \(type), found \(node.kind)."))
  }

  var isNull: Bool {
    if case .null = node.kind { return true }
    return false
  }

  func decode<T: Decodable>(_ type: T.Type) throws -> T {
    if T.self == Data.self {
      guard case .string(let text) = node.kind, let data = Data(base64Encoded: text), let value = data as? T else {
        throw mismatch(Data.self)
      }
      return value
    }
    if T.self == URL.self {
      guard case .string(let text) = node.kind, let url = URL(string: text), let value = url as? T else {
        throw mismatch(URL.self)
      }
      return value
    }
    if T.self == Decimal.self {
      let decimal: Decimal? =
        switch node.kind {
        case .integer(let magnitude, let negative): negative ? -Decimal(magnitude) : Decimal(magnitude)
        case .number: Decimal(string: node.json(capacity: 24))
        default: nil
        }
      guard let decimal, let value = decimal as? T else { throw mismatch(Decimal.self) }
      return value
    }
    switch node.kind {
    case .array, .object:
      if let held = node.decoded as? Decoded<T> { return held.value }
      let prior = (node.decoded as? Replaced)?.node
      node.decoded = nil
      let made = try spliced(prior, type) ?? T(from: self)
      node.decoded = Decoded(made)
      return made
    default: return try T(from: self)
    }
  }

  private func spliced<T: Decodable>(_ prior: Node?, _ type: T.Type) throws -> T? {
    guard let prior, case .array(let before) = prior.kind, case .array(let items) = node.kind,
      let held = prior.decoded as? Decoded<T>, let list = T.self as? Spliced.Type
    else { return nil }
    return try list.spliced(held.value, before, items, self) as? T
  }

  func string() throws -> String {
    guard case .string(let text) = node.kind else { throw absent(String.self) }
    return text
  }

  func bool() throws -> Bool {
    guard case .bool(let value) = node.kind else { throw absent(Bool.self) }
    return value
  }

  func double() throws -> Double {
    switch node.kind {
    case .number(let value): return value
    case .integer(let magnitude, let negative): return Node.double(magnitude, negative)
    default: throw absent(Double.self)
    }
  }

  func float() throws -> Float {
    let wide = try double()
    let value = Float(wide)
    guard value.isFinite || !wide.isFinite, value != 0 || wide == 0 else {
      throw DecodingError.dataCorruptedError(
        in: Single(decoder: self), debugDescription: "Parsed JSON number <\(wide)> does not fit in Float.")
    }
    return value
  }

  func integer<T: FixedWidthInteger>(_ type: T.Type) throws -> T {
    let value: T? =
      switch node.kind {
      case .number(let number): T(exactly: number)
      case .integer(let magnitude, false): T(exactly: magnitude)
      case .integer(let magnitude, true):
        magnitude <= Int64.min.magnitude ? T(exactly: Int64(truncatingIfNeeded: 0 &- magnitude)) : nil
      default: throw absent(T.self)
      }
    guard let value else {
      let spelled =
        if case .integer(let magnitude, let negative) = node.kind {
          (negative ? "-" : "") + String(magnitude)
        } else {
          node.json(capacity: 24)
        }
      throw DecodingError.dataCorruptedError(
        in: Single(decoder: self), debugDescription: "Parsed JSON number <\(spelled)> does not fit in \(T.self).")
    }
    return value
  }

  private func absent(_ type: Any.Type) -> DecodingError {
    isNull
      ? .valueNotFound(type, .init(codingPath: codingPath, debugDescription: "Expected \(type) value but found null instead."))
      : mismatch(type)
  }
}

private struct Index: CodingKey {
  let intValue: Int?
  var stringValue: String { "Index \(intValue ?? 0)" }
  init(_ index: Int) { intValue = index }
  init?(stringValue: String) { nil }
  init?(intValue: Int) { self.intValue = intValue }
}

private struct Named: CodingKey {
  let stringValue: String
  var intValue: Int? { nil }
  init(stringValue: String) { self.stringValue = stringValue }
  init?(intValue: Int) { nil }
}

private struct Keyed<Key: CodingKey>: KeyedDecodingContainerProtocol {
  let fields: [Node.Field]
  let decoder: TreeDecoder
  var codingPath: [CodingKey] { decoder.codingPath }
  var allKeys: [Key] { fields.compactMap { Key(stringValue: $0.key) } }

  func contains(_ key: Key) -> Bool { Node.field(fields, key.stringValue) != nil }

  private func at(_ key: Key) throws -> TreeDecoder {
    guard let node = Node.field(fields, key.stringValue) else {
      throw DecodingError.keyNotFound(
        key,
        .init(codingPath: codingPath, debugDescription: "No value associated with key \(key) (\"\(key.stringValue)\")."))
    }
    return decoder.child(node, key)
  }

  func decodeNil(forKey key: Key) throws -> Bool { try at(key).isNull }
  func decode(_ type: Bool.Type, forKey key: Key) throws -> Bool { try at(key).bool() }
  func decode(_ type: String.Type, forKey key: Key) throws -> String { try at(key).string() }
  func decode(_ type: Double.Type, forKey key: Key) throws -> Double { try at(key).double() }
  func decode(_ type: Float.Type, forKey key: Key) throws -> Float { try at(key).float() }
  func decode(_ type: Int.Type, forKey key: Key) throws -> Int { try at(key).integer(type) }
  func decode(_ type: Int8.Type, forKey key: Key) throws -> Int8 { try at(key).integer(type) }
  func decode(_ type: Int16.Type, forKey key: Key) throws -> Int16 { try at(key).integer(type) }
  func decode(_ type: Int32.Type, forKey key: Key) throws -> Int32 { try at(key).integer(type) }
  func decode(_ type: Int64.Type, forKey key: Key) throws -> Int64 { try at(key).integer(type) }
  func decode(_ type: UInt.Type, forKey key: Key) throws -> UInt { try at(key).integer(type) }
  func decode(_ type: UInt8.Type, forKey key: Key) throws -> UInt8 { try at(key).integer(type) }
  func decode(_ type: UInt16.Type, forKey key: Key) throws -> UInt16 { try at(key).integer(type) }
  func decode(_ type: UInt32.Type, forKey key: Key) throws -> UInt32 { try at(key).integer(type) }
  func decode(_ type: UInt64.Type, forKey key: Key) throws -> UInt64 { try at(key).integer(type) }
  func decode<T: Decodable>(_ type: T.Type, forKey key: Key) throws -> T { try at(key).decode(type) }

  func nestedContainer<NestedKey: CodingKey>(keyedBy type: NestedKey.Type, forKey key: Key) throws
    -> KeyedDecodingContainer<NestedKey>
  {
    try at(key).container(keyedBy: type)
  }

  func nestedUnkeyedContainer(forKey key: Key) throws -> UnkeyedDecodingContainer {
    try at(key).unkeyedContainer()
  }

  func superDecoder() throws -> Decoder {
    decoder.child(Node.field(fields, "super") ?? Node(.null), Named(stringValue: "super"))
  }

  func superDecoder(forKey key: Key) throws -> Decoder {
    decoder.child(Node.field(fields, key.stringValue) ?? Node(.null), key)
  }
}

private struct Unkeyed: UnkeyedDecodingContainer {
  let items: [Node]
  let decoder: TreeDecoder
  var codingPath: [CodingKey] { decoder.codingPath }
  var count: Int? { items.count }
  var isAtEnd: Bool { currentIndex >= items.count }
  private(set) var currentIndex = 0

  init(items: [Node], decoder: TreeDecoder) {
    self.items = items
    self.decoder = decoder
  }

  private mutating func next(_ type: Any.Type) throws -> TreeDecoder {
    guard !isAtEnd else {
      throw DecodingError.valueNotFound(
        type, .init(codingPath: codingPath + [Index(currentIndex)], debugDescription: "Unkeyed container is at end."))
    }
    defer { currentIndex += 1 }
    return decoder.child(items[currentIndex], Index(currentIndex))
  }

  mutating func decodeNil() throws -> Bool {
    guard !isAtEnd, case .null = items[currentIndex].kind else { return false }
    currentIndex += 1
    return true
  }

  mutating func decode(_ type: Bool.Type) throws -> Bool { try next(type).bool() }
  mutating func decode(_ type: String.Type) throws -> String { try next(type).string() }
  mutating func decode(_ type: Double.Type) throws -> Double { try next(type).double() }
  mutating func decode(_ type: Float.Type) throws -> Float { try next(type).float() }
  mutating func decode(_ type: Int.Type) throws -> Int { try next(type).integer(type) }
  mutating func decode(_ type: Int8.Type) throws -> Int8 { try next(type).integer(type) }
  mutating func decode(_ type: Int16.Type) throws -> Int16 { try next(type).integer(type) }
  mutating func decode(_ type: Int32.Type) throws -> Int32 { try next(type).integer(type) }
  mutating func decode(_ type: Int64.Type) throws -> Int64 { try next(type).integer(type) }
  mutating func decode(_ type: UInt.Type) throws -> UInt { try next(type).integer(type) }
  mutating func decode(_ type: UInt8.Type) throws -> UInt8 { try next(type).integer(type) }
  mutating func decode(_ type: UInt16.Type) throws -> UInt16 { try next(type).integer(type) }
  mutating func decode(_ type: UInt32.Type) throws -> UInt32 { try next(type).integer(type) }
  mutating func decode(_ type: UInt64.Type) throws -> UInt64 { try next(type).integer(type) }
  mutating func decode<T: Decodable>(_ type: T.Type) throws -> T { try next(type).decode(type) }

  mutating func nestedContainer<NestedKey: CodingKey>(keyedBy type: NestedKey.Type) throws
    -> KeyedDecodingContainer<NestedKey>
  {
    try next(type).container(keyedBy: type)
  }

  mutating func nestedUnkeyedContainer() throws -> UnkeyedDecodingContainer {
    try next([Any].self).unkeyedContainer()
  }

  mutating func superDecoder() throws -> Decoder { try next(Any.self) }
}

private struct Single: SingleValueDecodingContainer {
  let decoder: TreeDecoder
  var codingPath: [CodingKey] { decoder.codingPath }

  func decodeNil() -> Bool { decoder.isNull }
  func decode(_ type: Bool.Type) throws -> Bool { try decoder.bool() }
  func decode(_ type: String.Type) throws -> String { try decoder.string() }
  func decode(_ type: Double.Type) throws -> Double { try decoder.double() }
  func decode(_ type: Float.Type) throws -> Float { try decoder.float() }
  func decode(_ type: Int.Type) throws -> Int { try decoder.integer(type) }
  func decode(_ type: Int8.Type) throws -> Int8 { try decoder.integer(type) }
  func decode(_ type: Int16.Type) throws -> Int16 { try decoder.integer(type) }
  func decode(_ type: Int32.Type) throws -> Int32 { try decoder.integer(type) }
  func decode(_ type: Int64.Type) throws -> Int64 { try decoder.integer(type) }
  func decode(_ type: UInt.Type) throws -> UInt { try decoder.integer(type) }
  func decode(_ type: UInt8.Type) throws -> UInt8 { try decoder.integer(type) }
  func decode(_ type: UInt16.Type) throws -> UInt16 { try decoder.integer(type) }
  func decode(_ type: UInt32.Type) throws -> UInt32 { try decoder.integer(type) }
  func decode(_ type: UInt64.Type) throws -> UInt64 { try decoder.integer(type) }
  func decode<T: Decodable>(_ type: T.Type) throws -> T { try decoder.decode(type) }
}
