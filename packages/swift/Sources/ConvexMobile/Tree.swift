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

  fileprivate(set) var kind: Kind
  /// What each type decoded it to, which a later decode of that type reaches again while it
  /// stays held; or, on an array until a decode reads it, the decoded node an edit made it for.
  fileprivate var decoded: Decodes?

  init(_ kind: Kind) {
    self.kind = kind
  }

  fileprivate init(_ kind: Kind, replacing old: Node) {
    self.kind = kind
    guard case .array = kind else { return }
    guard let held = old.decoded else { return }
    decoded = held.made.isEmpty ? held : Decodes(replacing: old)
  }

  /// The value `encoded` encodes, read straight from the value encoding into the tree `read(json:)`
  /// builds from its Convex JSON, with no JSON written or parsed between.
  static func read(_ encoded: [UInt8]) throws -> Node {
    try encoded.withUnsafeBufferPointer { bytes in
      var values = Values(bytes)
      return try values.document()
    }
  }

  static func read(json: String) throws -> Node {
    var json = json
    return try json.withUTF8(read(utf8:))
  }

  private static func read(utf8: UnsafeBufferPointer<UInt8>) throws -> Node {
    var reader = Reader(utf8)
    return try reader.document()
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

  /// `self` with `edits` landed over it, `puts` the values they put, copying a container the first
  /// time one of them touches it and writing it in place after (docs/spec/queries/watches.yaml, Shared).
  func landing(_ edits: [Wire.WatchEdit], _ puts: Node, in landing: inout Applied) throws -> Node {
    guard case .array(let puts) = puts.kind else { throw Unlanded() }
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
        root = try root.edited(path[...], &landing) { _, _ in put }
      case .remove(let path):
        root = try root.edited(path[...], &landing) { _, _ in nil }
      case .splice(let path, let at, let cut, let count):
        let put = try take(Int(count))
        root = try root.edited(path[...], &landing, whole: true) { node, landing in
          guard let node, case .array = node.kind else { throw Unlanded() }
          return try landing.splice(node, Int(at), Int(cut), put)
        }
      case .text(let path, let at, let cut, let put):
        root = try root.edited(path[...], &landing, whole: true) { node, landing in
          guard let node, case .string = node.kind else { throw Unlanded() }
          return try landing.text(node, Int(at), Int(cut), put)
        }
      }
    }
    landing.finish()
    return root
  }

  private func edited(
    _ path: ArraySlice<String>, _ landing: inout Applied, whole: Bool = false,
    _ change: (Node?, inout Applied) throws -> Node?
  ) throws -> Node {
    guard let key = path.first else {
      guard whole, let changed = try change(self, &landing) else { throw Unlanded() }
      return changed
    }
    let rest = path.dropFirst()
    let last = rest.isEmpty && !whole
    switch kind {
    case .object:
      let owner = landing.writable(self)
      let (at, held) = owner.field(key)
      let changed: Node?
      if last {
        changed = try change(held, &landing)
      } else {
        guard let held else { throw Unlanded() }
        changed = try held.edited(rest, &landing, whole: whole, change)
      }
      owner.put(at, key, changed, replacing: held != nil)
      return owner
    case .array:
      guard let index = Int(key) else { throw Unlanded() }
      let owner = landing.writable(self, reaching: index)
      guard let held = owner.item(index) else { throw Unlanded() }
      let changed: Node
      if last {
        guard let node = try change(held, &landing) else { throw Unlanded() }
        changed = node
      } else {
        changed = try held.edited(rest, &landing, whole: whole, change)
      }
      owner.put(index, changed)
      return owner
    default:
      throw Unlanded()
    }
  }

  private func field(_ key: String) -> (Int, Node?) {
    guard case .object(let fields) = kind else { return (0, nil) }
    let at = Node.index(fields, key)
    return (at, at < fields.count && fields[at].key == key ? fields[at].node : nil)
  }

  private func item(_ index: Int) -> Node? {
    guard case .array(let items) = kind, items.indices.contains(index) else { return nil }
    return items[index]
  }

  /// Writes through a copy of the buffer only when something else still holds it, so the case's own reference goes first.
  private func put(_ at: Int, _ key: String, _ node: Node?, replacing found: Bool) {
    guard case .object(var fields) = kind else { return }
    kind = .null
    switch (node, found) {
    case (let node?, true): fields[at].node = node
    case (let node?, false): fields.insert((key: key, node: node), at: at)
    case (nil, true): fields.remove(at: at)
    case (nil, false): break
    }
    kind = .object(fields)
  }

  private func put(_ index: Int, _ node: Node) {
    guard case .array(var items) = kind else { return }
    kind = .null
    items[index] = node
    kind = .array(items)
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
    assert(MemoryLayout<TreeDecoder>.size == 24)
    return try TreeDecoder(node: self, path: .keys(Link.root)).decode(type)
  }
}

/// What one landing wrote: a container is copied the first time an edit touches it, keyed by
/// identity, and written in place after; an array it splices is built once, left to right, across
/// every splice the core addresses to it, each in the positions the ones before it leave
/// (docs/spec/queries/watches.yaml, Shared).
struct Applied {
  private final class Text {
    let node: Node
    var units: [UInt16]

    init(_ node: Node, _ units: [UInt16]) {
      self.node = node
      self.units = units
    }
  }

  private final class Cursor {
    let source: [Node]
    var next = 0

    init(_ source: [Node]) {
      self.source = source
    }
  }

  /// Held so a written container's identity stays its own until the landing ends.
  private var written: [ObjectIdentifier: Node] = [:]
  private var cursors: [ObjectIdentifier: Cursor] = [:]
  /// The work counted: containers made, and references placed in them.
  private(set) var containers = 0
  fileprivate(set) var references = 0
  /// UTF-16 units a text edit converted or built, apart from the ones it addresses.
  fileprivate(set) var units = 0
  /// A string a landing edits is held as UTF-16, the core's addressing, and made a `String` once when the landing ends.
  private var texts: [ObjectIdentifier: Text] = [:]

  fileprivate mutating func writable(_ node: Node) -> Node {
    if written[ObjectIdentifier(node)] != nil { return node }
    let copy = Node(node.kind, replacing: node)
    written[ObjectIdentifier(copy)] = copy
    containers += 1
    references += node.width
    return copy
  }

  fileprivate mutating func writable(_ node: Node, reaching index: Int) -> Node {
    guard let cursor = cursors[ObjectIdentifier(node)] else { return writable(node) }
    reach(node, cursor, upTo: index)
    return node
  }

  fileprivate mutating func splice(_ node: Node, _ at: Int, _ cut: Int, _ put: ArraySlice<Node>) throws -> Node {
    let built: Node
    let cursor: Cursor
    if let held = cursors[ObjectIdentifier(node)] {
      (built, cursor) = (node, held)
    } else {
      guard case .array(let source) = node.kind else { throw Node.Unlanded() }
      var items: [Node] = []
      items.reserveCapacity(source.count + put.count)
      built = Node(.array(items), replacing: node)
      cursor = Cursor(source)
      cursors[ObjectIdentifier(built)] = cursor
      written[ObjectIdentifier(built)] = built
      containers += 1
    }
    guard case .array(var items) = built.kind else { throw Node.Unlanded() }
    built.kind = .null
    defer { built.kind = .array(items) }
    var tail: [Node] = []
    var gone = 0
    if at < items.count {
      tail = Array(items[at...])
      items.removeSubrange(at...)
      gone = Swift.min(cut, tail.count)
      tail.removeFirst(gone)
      references += tail.count
    } else {
      references += Applied.place(&items, cursor, upTo: at - 1)
      guard items.count == at else { throw Node.Unlanded() }
    }
    let end = cursor.next + cut - gone
    guard end <= cursor.source.count else { throw Node.Unlanded() }
    cursor.next = end
    items.append(contentsOf: put)
    items.append(contentsOf: tail)
    references += put.count
    return built
  }

  fileprivate mutating func text(_ node: Node, _ at: Int, _ cut: Int, _ put: String) throws -> Node {
    let text: Text
    if let held = texts[ObjectIdentifier(node)] {
      text = held
    } else {
      guard case .string(let held) = node.kind else { throw Node.Unlanded() }
      let copy = Node(.string(held))
      text = Text(copy, Array(held.utf16))
      texts[ObjectIdentifier(copy)] = text
      units += text.units.count
    }
    guard at + cut <= text.units.count else { throw Node.Unlanded() }
    let put = Array(put.utf16)
    text.units.replaceSubrange(at..<(at + cut), with: put)
    units += put.count
    return text.node
  }

  fileprivate mutating func finish() {
    for text in texts.values {
      text.node.kind = .string(String(decoding: text.units, as: UTF16.self))
      units += text.units.count
    }
    texts.removeAll()
    for (id, cursor) in cursors {
      if let node = written[id] { reach(node, cursor, upTo: Int.max) }
    }
    cursors.removeAll()
  }

  private mutating func reach(_ node: Node, _ cursor: Cursor, upTo index: Int) {
    guard case .array(var items) = node.kind else { return }
    node.kind = .null
    references += Applied.place(&items, cursor, upTo: index)
    node.kind = .array(items)
  }

  private static func place(_ items: inout [Node], _ cursor: Cursor, upTo index: Int) -> Int {
    var placed = 0
    while items.count <= index && cursor.next < cursor.source.count {
      items.append(cursor.source[cursor.next])
      cursor.next += 1
      placed += 1
    }
    return placed
  }
}

extension Node {
  fileprivate var width: Int {
    switch kind {
    case .array(let items): items.count
    case .object(let fields): fields.count
    default: 0
    }
  }
}

/// docs/spec/queries/watches.yaml, Shared
private protocol Spliced {
  static func made(_ items: [Node], _ decoder: TreeDecoder) throws -> Any
  static func spliced(_ made: Any, _ prior: [Node], _ items: [Node], _ decoder: TreeDecoder) throws -> Any?
}

extension Array: Spliced where Element: Decodable {
  fileprivate static func made(_ items: [Node], _ decoder: TreeDecoder) throws -> Any {
    try elements(items, items.indices, decoder.path.link, decoder) { _ in nil }
  }

  /// A loop, not `map`: unspecialized, `map`'s throwing closure boxes each item it returns.
  private static func elements(
    _ items: [Node], _ range: Range<Int>, _ link: Link, _ decoder: TreeDecoder, _ held: (Node) -> Element?
  ) throws -> [Element] {
    var made: [Element] = []
    made.reserveCapacity(range.count)
    for at in range {
      made.append(try held(items[at]) ?? decoder.item(items[at], link, at).element(Element.self))
    }
    return made
  }

  fileprivate static func spliced(_ made: Any, _ prior: [Node], _ items: [Node], _ decoder: TreeDecoder) throws
    -> Any?
  {
    guard let list = made as? [Element], list.count == prior.count else { return nil }
    let shorter = Swift.min(prior.count, items.count)
    var head = 0
    while head < shorter && prior[head] === items[head] { head += 1 }
    var tail = 0
    while tail < shorter - head && prior[prior.count - 1 - tail] === items[items.count - 1 - tail] { tail += 1 }
    var moved = [ObjectIdentifier: Element](minimumCapacity: prior.count - tail - head)
    for at in head..<prior.count - tail { moved[ObjectIdentifier(prior[at])] = list[at] }
    let middle = try elements(items, head..<items.count - tail, decoder.path.link, decoder) {
      moved[ObjectIdentifier($0)]
    }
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

/// The value encoding (`Value` in `crates/value`) read straight into nodes, each the node `Reader`
/// reads from the Convex JSON `storage::json::write` spells of it: an `Int64`, bytes, a float JSON
/// has no number for and a pending commit timestamp as their tagged objects, a minted id as the
/// text it spells, and a float an integer wherever that JSON spells it with neither fraction nor
/// exponent within 64 bits. A run of records (`Tag::RECORDS`) is refused, as that JSON refuses it.
private struct Values {
  private enum Tag {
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

  private static let hex = Array("0123456789abcdef".utf8)

  private let bytes: UnsafeBufferPointer<UInt8>
  private var at = 0
  private var items: [Node] = []
  private var fields: [Node.Field] = []

  init(_ bytes: UnsafeBufferPointer<UInt8>) {
    self.bytes = bytes
  }

  /// What `Reader` throws for text it cannot read, so the client reports both alike.
  private static var corrupt: CocoaError { CocoaError(.propertyListReadCorrupt) }

  mutating func document() throws -> Node {
    let node = try value(0)
    guard at == bytes.count else { throw Values.corrupt }
    return node
  }

  private mutating func byte() throws -> UInt8 {
    guard at < bytes.count else { throw Values.corrupt }
    defer { at += 1 }
    return bytes[at]
  }

  private mutating func varint() throws -> UInt64 {
    var value: UInt64 = 0
    var shift: UInt64 = 0
    while true {
      let byte = try byte()
      guard shift < 64 else { throw Values.corrupt }
      value |= UInt64(byte & 0x7f) << shift
      if byte & 0x80 == 0 { return value }
      shift += 7
    }
  }

  /// A length, which counts bytes still to come.
  private mutating func count() throws -> Int {
    let count = try varint()
    guard count <= UInt64(bytes.count - at) else { throw Values.corrupt }
    return Int(count)
  }

  private mutating func take(_ count: Int) throws -> UnsafeBufferPointer<UInt8> {
    guard count <= bytes.count - at else { throw Values.corrupt }
    defer { at += count }
    return UnsafeBufferPointer(rebasing: bytes[at..<(at + count)])
  }

  private mutating func text() throws -> String {
    String(decoding: try take(try count()), as: UTF8.self)
  }

  private mutating func value(_ depth: Int) throws -> Node {
    switch try byte() {
    case Tag.null: return Node(.null)
    case Tag.int64:
      let zigzag = try varint()
      let value = Int64(bitPattern: (zigzag >> 1) ^ (0 &- (zigzag & 1)))
      return withUnsafeBytes(of: value.littleEndian) { Values.tagged("$integer", Data($0)) }
    case Tag.float64:
      let raw = try take(8)
      var bits: UInt64 = 0
      for (index, byte) in raw.enumerated() { bits |= UInt64(byte) << (8 * UInt64(index)) }
      return Values.number(Double(bitPattern: bits), raw)
    case Tag.false: return Node(.bool(false))
    case Tag.true: return Node(.bool(true))
    case Tag.string: return Node(.string(try text()))
    case Tag.id:
      let table = try take(try count())
      return Node(.string(Values.minted(table, try take(16))))
    case Tag.bytes: return Values.tagged("$bytes", Data(try take(try count())))
    case Tag.commitTs: return Node(.object([(key: "$commitTs", node: Node(.null))]))
    case Tag.array:
      guard depth < Wire.Limits.valueNesting else { throw Values.corrupt }
      let count = try count()
      let start = items.count
      for _ in 0..<count { items.append(try value(depth + 1)) }
      let node = Node(.array([].spliced(0, 0, items[start...])))
      items.removeSubrange(start...)
      return node
    case Tag.object:
      guard depth < Wire.Limits.valueNesting else { throw Values.corrupt }
      let count = try count()
      let start = fields.count
      for _ in 0..<count {
        let key = try text()
        if fields.count > start, !(fields[fields.count - 1].key < key) { throw Values.corrupt }
        fields.append((key: key, node: try value(depth + 1)))
      }
      let node = Node(.object([].spliced(0, 0, fields[start...])))
      fields.removeSubrange(start...)
      return node
    default: throw Values.corrupt
    }
  }

  private static func tagged(_ tag: String, _ bytes: Data) -> Node {
    Node(.object([(key: tag, node: Node(.string(bytes.base64EncodedString())))]))
  }

  /// `value` as `Reader` reads the number `storage::json::number` spells, or its `$float` where
  /// JSON has none: an integral double below 2^53 is that integer, and one up to 2^64 the integer
  /// its shortest round-tripping digits spell, as JavaScript writes it and `JSONDecoder` reads it.
  private static func number(_ value: Double, _ raw: UnsafeBufferPointer<UInt8>) -> Node {
    if value == 0, value.sign == .plus { return Node(.integer(0, negative: false)) }
    guard value.isFinite, value != 0 else { return tagged("$float", Data(raw)) }
    let magnitude = value.magnitude
    guard magnitude.rounded(.towardZero) == magnitude, magnitude < 0x1p64 else {
      return Node(.number(value))
    }
    if magnitude < 0x1p53 { return Node(.integer(UInt64(magnitude), negative: value < 0)) }
    var spelled: [UInt8] = []
    Node.number(magnitude, &spelled)
    var whole: UInt64 = 0
    for digit in spelled {
      let (tens, over) = whole.multipliedReportingOverflow(by: 10)
      let (sum, past) = tens.addingReportingOverflow(UInt64(digit - UInt8(ascii: "0")))
      if over || past { return Node(.number(value)) }
      whole = sum
    }
    return Node(.integer(whole, negative: value < 0))
  }

  /// The text of the id of `table` whose sixteen bytes are `bits` (`Minted` in `crates/value`):
  /// the table, `|`, the bytes' digits, then a Fletcher-16 of the table and the bytes, low first.
  private static func minted(_ table: UnsafeBufferPointer<UInt8>, _ bits: UnsafeBufferPointer<UInt8>) -> String {
    var (low, high): (UInt8, UInt8) = (0, 0)
    var text: [UInt8] = []
    text.reserveCapacity(table.count + 37)
    text.append(contentsOf: table)
    text.append(UInt8(ascii: "|"))
    for byte in table {
      low = low &+ byte
      high = high &+ low
    }
    for byte in bits {
      low = low &+ byte
      high = high &+ low
      text.append(hex[Int(byte >> 4)])
      text.append(hex[Int(byte & 0x0f)])
    }
    for byte in [low, high] {
      text.append(hex[Int(byte >> 4)])
      text.append(hex[Int(byte & 0x0f)])
    }
    return String(decoding: text, as: UTF8.self)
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

private final class Decodes {
  var made: [ObjectIdentifier: AnyObject] = [:]
  let prior: Node?

  init(replacing prior: Node? = nil) {
    self.prior = prior
  }
}

private final class Decoded<T> {
  let value: T

  init(_ value: T) {
    self.value = value
  }
}

/// A coding path as parent links, its keys built only when asked for, as `JSONDecoder` keeps its own.
private final class Link {
  static let root = Link(nil, nil)

  let parent: Path?
  let key: CodingKey?

  init(_ parent: Path?, _ key: CodingKey?) {
    self.parent = parent
    self.key = key
  }
}

/// Two words: a `TreeDecoder` fits an existential's inline buffer, so passing it as a `Decoder` boxes nothing.
private enum Path {
  case keys(Link)
  case item(Link, Int)

  var link: Link {
    switch self {
    case .keys(let link): link
    case .item(let link, let at): Link(.keys(link), Index(at))
    }
  }

  func appending(_ key: CodingKey) -> Path { .keys(Link(self, key)) }

  var codingPath: [CodingKey] {
    var keys: [CodingKey] = []
    var next: Path? = self
    while let path = next {
      switch path {
      case .keys(let link):
        if let key = link.key { keys.append(key) }
        next = link.parent
      case .item(let link, let at):
        keys.append(Index(at))
        next = .keys(link)
      }
    }
    return keys.reversed()
  }
}

/// Reads as `JSONDecoder` with its default strategies. Three words, an existential's inline buffer: a
/// fourth boxes every decoder passed as a `Decoder` (asserted in `Node.decode`).
private struct TreeDecoder: Decoder {
  let node: Node
  let path: Path
  var codingPath: [CodingKey] { path.codingPath }
  var userInfo: [CodingUserInfoKey: Any] { [:] }

  func container<Key: CodingKey>(keyedBy type: Key.Type) throws -> KeyedDecodingContainer<Key> {
    guard case .object(let fields) = node.kind else { throw leaf.mismatch([String: Any].self) }
    return KeyedDecodingContainer(Keyed<Key>(fields: fields, decoder: self))
  }

  func unkeyedContainer() throws -> UnkeyedDecodingContainer {
    guard case .array(let items) = node.kind else { throw leaf.mismatch([Any].self) }
    return Unkeyed(items: items, decoder: self)
  }

  func singleValueContainer() throws -> SingleValueDecodingContainer { Single(decoder: self) }

  var leaf: Leaf { Leaf(node: node, path: path, key: nil) }

  func child(_ node: Node, _ key: CodingKey) -> TreeDecoder {
    TreeDecoder(node: node, path: path.appending(key))
  }

  func item(_ node: Node, _ link: Link, _ at: Int) -> TreeDecoder {
    TreeDecoder(node: node, path: .item(link, at))
  }

  func decode<T: Decodable>(_ type: T.Type) throws -> T {
    try decode(type, kept: true)
  }

  func element<T: Decodable>(_ type: T.Type) throws -> T {
    try decode(type, kept: false)
  }

  private func decode<T: Decodable>(_ type: T.Type, kept: Bool) throws -> T {
    if T.self == Data.self {
      guard case .string(let text) = node.kind, let data = Data(base64Encoded: text), let value = data as? T else {
        throw leaf.mismatch(Data.self)
      }
      return value
    }
    if T.self == URL.self {
      guard case .string(let text) = node.kind, let url = URL(string: text), let value = url as? T else {
        throw leaf.mismatch(URL.self)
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
      guard let decimal, let value = decimal as? T else { throw leaf.mismatch(Decimal.self) }
      return value
    }
    switch node.kind {
    case .object where !kept:
      return try (node.decoded?.made[ObjectIdentifier(T.self)] as? Decoded<T>)?.value ?? T(from: self)
    case .array, .object:
      let kind = ObjectIdentifier(T.self)
      if let held = node.decoded?.made[kind] as? Decoded<T> { return held.value }
      let prior = node.decoded?.prior
      let others = node.decoded?.made ?? [:]
      node.decoded = nil
      let made = try spliced(prior, type) ?? listed(type) ?? T(from: self)
      let held = Decodes()
      held.made = others
      held.made[kind] = Decoded(made)
      node.decoded = held
      return made
    default: return try T(from: self)
    }
  }

  private func listed<T: Decodable>(_ type: T.Type) throws -> T? {
    guard case .array(let items) = node.kind, let list = T.self as? Spliced.Type else { return nil }
    return try list.made(items, self) as? T
  }

  private func spliced<T: Decodable>(_ prior: Node?, _ type: T.Type) throws -> T? {
    guard let prior, case .array(let before) = prior.kind, case .array(let items) = node.kind,
      let held = prior.decoded?.made[ObjectIdentifier(T.self)] as? Decoded<T>, let list = T.self as? Spliced.Type
    else { return nil }
    return try list.spliced(held.value, before, items, self) as? T
  }
}

private struct Leaf {
  let node: Node
  let path: Path
  let key: CodingKey?

  var codingPath: [CodingKey] {
    guard let key else { return path.codingPath }
    return path.codingPath + [key]
  }

  var isNull: Bool {
    if case .null = node.kind { return true }
    return false
  }

  func mismatch(_ type: Any.Type) -> DecodingError {
    .typeMismatch(type, .init(codingPath: codingPath, debugDescription: "Expected \(type), found \(node.kind)."))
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
      throw DecodingError.dataCorrupted(
        .init(codingPath: codingPath, debugDescription: "Parsed JSON number <\(wide)> does not fit in Float."))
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
      throw DecodingError.dataCorrupted(
        .init(codingPath: codingPath, debugDescription: "Parsed JSON number <\(spelled)> does not fit in \(T.self)."))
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

  private func node(_ key: Key) throws -> Node {
    guard let node = Node.field(fields, key.stringValue) else {
      throw DecodingError.keyNotFound(
        key,
        .init(codingPath: codingPath, debugDescription: "No value associated with key \(key) (\"\(key.stringValue)\")."))
    }
    return node
  }

  private func at(_ key: Key) throws -> TreeDecoder { decoder.child(try node(key), key) }

  private func leaf(_ key: Key) throws -> Leaf { Leaf(node: try node(key), path: decoder.path, key: key) }

  func decodeNil(forKey key: Key) throws -> Bool { try leaf(key).isNull }
  func decode(_ type: Bool.Type, forKey key: Key) throws -> Bool { try leaf(key).bool() }
  func decode(_ type: String.Type, forKey key: Key) throws -> String { try leaf(key).string() }
  func decode(_ type: Double.Type, forKey key: Key) throws -> Double { try leaf(key).double() }
  func decode(_ type: Float.Type, forKey key: Key) throws -> Float { try leaf(key).float() }
  func decode(_ type: Int.Type, forKey key: Key) throws -> Int { try leaf(key).integer(type) }
  func decode(_ type: Int8.Type, forKey key: Key) throws -> Int8 { try leaf(key).integer(type) }
  func decode(_ type: Int16.Type, forKey key: Key) throws -> Int16 { try leaf(key).integer(type) }
  func decode(_ type: Int32.Type, forKey key: Key) throws -> Int32 { try leaf(key).integer(type) }
  func decode(_ type: Int64.Type, forKey key: Key) throws -> Int64 { try leaf(key).integer(type) }
  func decode(_ type: UInt.Type, forKey key: Key) throws -> UInt { try leaf(key).integer(type) }
  func decode(_ type: UInt8.Type, forKey key: Key) throws -> UInt8 { try leaf(key).integer(type) }
  func decode(_ type: UInt16.Type, forKey key: Key) throws -> UInt16 { try leaf(key).integer(type) }
  func decode(_ type: UInt32.Type, forKey key: Key) throws -> UInt32 { try leaf(key).integer(type) }
  func decode(_ type: UInt64.Type, forKey key: Key) throws -> UInt64 { try leaf(key).integer(type) }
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
  private let link: Link
  var codingPath: [CodingKey] { decoder.codingPath }
  var count: Int? { items.count }
  var isAtEnd: Bool { currentIndex >= items.count }
  private(set) var currentIndex = 0

  init(items: [Node], decoder: TreeDecoder) {
    self.items = items
    self.decoder = decoder
    link = decoder.path.link
  }

  private func end(_ type: Any.Type) throws {
    guard isAtEnd else { return }
    throw DecodingError.valueNotFound(
      type, .init(codingPath: codingPath + [Index(currentIndex)], debugDescription: "Unkeyed container is at end."))
  }

  private mutating func next(_ type: Any.Type) throws -> TreeDecoder {
    try end(type)
    defer { currentIndex += 1 }
    return decoder.item(items[currentIndex], link, currentIndex)
  }

  private mutating func leaf(_ type: Any.Type) throws -> Leaf {
    try end(type)
    defer { currentIndex += 1 }
    return Leaf(node: items[currentIndex], path: .item(link, currentIndex), key: nil)
  }

  mutating func decodeNil() throws -> Bool {
    guard !isAtEnd, case .null = items[currentIndex].kind else { return false }
    currentIndex += 1
    return true
  }

  mutating func decode(_ type: Bool.Type) throws -> Bool { try leaf(type).bool() }
  mutating func decode(_ type: String.Type) throws -> String { try leaf(type).string() }
  mutating func decode(_ type: Double.Type) throws -> Double { try leaf(type).double() }
  mutating func decode(_ type: Float.Type) throws -> Float { try leaf(type).float() }
  mutating func decode(_ type: Int.Type) throws -> Int { try leaf(type).integer(type) }
  mutating func decode(_ type: Int8.Type) throws -> Int8 { try leaf(type).integer(type) }
  mutating func decode(_ type: Int16.Type) throws -> Int16 { try leaf(type).integer(type) }
  mutating func decode(_ type: Int32.Type) throws -> Int32 { try leaf(type).integer(type) }
  mutating func decode(_ type: Int64.Type) throws -> Int64 { try leaf(type).integer(type) }
  mutating func decode(_ type: UInt.Type) throws -> UInt { try leaf(type).integer(type) }
  mutating func decode(_ type: UInt8.Type) throws -> UInt8 { try leaf(type).integer(type) }
  mutating func decode(_ type: UInt16.Type) throws -> UInt16 { try leaf(type).integer(type) }
  mutating func decode(_ type: UInt32.Type) throws -> UInt32 { try leaf(type).integer(type) }
  mutating func decode(_ type: UInt64.Type) throws -> UInt64 { try leaf(type).integer(type) }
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

  func decodeNil() -> Bool { decoder.leaf.isNull }
  func decode(_ type: Bool.Type) throws -> Bool { try decoder.leaf.bool() }
  func decode(_ type: String.Type) throws -> String { try decoder.leaf.string() }
  func decode(_ type: Double.Type) throws -> Double { try decoder.leaf.double() }
  func decode(_ type: Float.Type) throws -> Float { try decoder.leaf.float() }
  func decode(_ type: Int.Type) throws -> Int { try decoder.leaf.integer(type) }
  func decode(_ type: Int8.Type) throws -> Int8 { try decoder.leaf.integer(type) }
  func decode(_ type: Int16.Type) throws -> Int16 { try decoder.leaf.integer(type) }
  func decode(_ type: Int32.Type) throws -> Int32 { try decoder.leaf.integer(type) }
  func decode(_ type: Int64.Type) throws -> Int64 { try decoder.leaf.integer(type) }
  func decode(_ type: UInt.Type) throws -> UInt { try decoder.leaf.integer(type) }
  func decode(_ type: UInt8.Type) throws -> UInt8 { try decoder.leaf.integer(type) }
  func decode(_ type: UInt16.Type) throws -> UInt16 { try decoder.leaf.integer(type) }
  func decode(_ type: UInt32.Type) throws -> UInt32 { try decoder.leaf.integer(type) }
  func decode(_ type: UInt64.Type) throws -> UInt64 { try decoder.leaf.integer(type) }
  func decode<T: Decodable>(_ type: T.Type) throws -> T { try decoder.decode(type) }
}
