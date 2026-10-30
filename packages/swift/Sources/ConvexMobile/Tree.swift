import Foundation

/// docs/spec/queries/watches.yaml, Shared
final class Node {
  enum Kind {
    case null
    case bool(Bool)
    case number(NSNumber)
    case string(String)
    case array([Node])
    /// Sorted by key: a dictionary's buckets would hold each object half empty.
    case object([Field])
  }

  typealias Field = (key: String, node: Node)

  struct Unlanded: Error {}

  let kind: Kind
  /// What the last decode made of it, a `Decoded`, which a later decode reaches again while it
  /// stays held.
  fileprivate var decoded: AnyObject?

  init(_ kind: Kind) {
    self.kind = kind
  }

  static func read(_ encoded: [UInt8]) throws -> Node {
    try read(json: Core.json(encoded))
  }

  static func read(json: String) throws -> Node {
    try Node(foundation: JSONSerialization.jsonObject(with: Data(json.utf8), options: [.fragmentsAllowed]))
  }

  private init(foundation object: Any) throws {
    switch object {
    case is NSNull: kind = .null
    case let number as NSNumber:
      kind = CFGetTypeID(number) == CFBooleanGetTypeID() ? .bool(number.boolValue) : .number(number)
    case let text as String: kind = .string(text)
    case let items as [Any]: kind = .array(try items.map { try Node(foundation: $0) })
    case let fields as [String: Any]:
      kind = .object(try fields.map { (key: $0.key, node: try Node(foundation: $0.value)) }.sorted { $0.key < $1.key })
    default: throw Unlanded()
    }
  }

  var json: String {
    get throws {
      let data = try JSONSerialization.data(withJSONObject: foundation, options: [.fragmentsAllowed])
      return String(decoding: data, as: UTF8.self)
    }
  }

  private var foundation: Any {
    switch kind {
    case .null: NSNull()
    case .bool(let value): value
    case .number(let value): value
    case .string(let value): value
    case .array(let items): items.map(\.foundation)
    case .object(let fields): Dictionary(uniqueKeysWithValues: fields.map { ($0.key, $0.node.foundation) })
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
          guard case .array(var held) = node?.kind, Int(at) + Int(cut) <= held.count else { throw Unlanded() }
          held.replaceSubrange(Int(at)..<Int(at) + Int(cut), with: put)
          return Node(.array(held))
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
    case .object(var fields):
      let at = Node.index(fields, key)
      let found = at < fields.count && fields[at].key == key
      let changed: Node?
      if last {
        changed = try change(found ? fields[at].node : nil)
      } else {
        guard found else { throw Unlanded() }
        changed = try fields[at].node.edited(rest, whole: whole, change)
      }
      switch (found, changed) {
      case (true, let node?): fields[at].node = node
      case (true, nil): fields.remove(at: at)
      case (false, let node?): fields.insert((key: key, node: node), at: at)
      case (false, nil): break
      }
      return Node(.object(fields))
    case .array(var items):
      guard let index = Int(key), items.indices.contains(index) else { throw Unlanded() }
      if last {
        guard let changed = try change(items[index]) else { throw Unlanded() }
        items[index] = changed
      } else {
        items[index] = try items[index].edited(rest, whole: whole, change)
      }
      return Node(.array(items))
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
      guard case .number(let number) = node.kind, let decimal = Decimal(string: number.stringValue),
        let value = decimal as? T
      else { throw mismatch(Decimal.self) }
      return value
    }
    switch node.kind {
    case .array, .object:
      if let held = node.decoded as? Decoded<T> { return held.value }
      let made = try T(from: self)
      node.decoded = Decoded(made)
      return made
    default: return try T(from: self)
    }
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
    guard case .number(let number) = node.kind else { throw absent(Double.self) }
    return number.doubleValue
  }

  func float() throws -> Float {
    let wide = try double()
    let value = Float(wide)
    guard value.isFinite || !wide.isFinite else {
      throw DecodingError.dataCorruptedError(
        in: Single(decoder: self), debugDescription: "Parsed JSON number <\(wide)> does not fit in Float.")
    }
    return value
  }

  func integer<T: FixedWidthInteger>(_ type: T.Type) throws -> T {
    guard case .number(let number) = node.kind else { throw absent(T.self) }
    let value: T? =
      if CFNumberIsFloatType(number) {
        T(exactly: number.doubleValue)
      } else if number.int64Value < 0 {
        T(exactly: number.int64Value)
      } else {
        T(exactly: number.uint64Value)
      }
    guard let value else {
      throw DecodingError.dataCorruptedError(
        in: Single(decoder: self), debugDescription: "Parsed JSON number <\(number)> does not fit in \(T.self).")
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
