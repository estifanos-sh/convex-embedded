import Foundation

/// The gate rows of how a landing writes (docs/spec/queries/watches.yaml, Shared): references a
/// landing of k edits places in the containers it writes, and landings a publish runs for S
/// subscribers. Counted work, no clock.
@main
struct AppliedBench {
  static func main() throws {
    var red = false
    for rows in [1_000, 10_000] {
      let (sets, setCount) = try sets(rows)
      let (inserts, insertCount) = try inserts(rows)
      print("rows=\(rows) set edits=\(setCount) refs=\(sets.references) containers=\(sets.containers) refs/(R+k)=\(ratio(sets.references, rows + setCount))")
      print("rows=\(rows) splice edits=\(insertCount) refs=\(inserts.references) containers=\(inserts.containers) refs/(R+k)=\(ratio(inserts.references, rows + insertCount))")
      if Double(sets.references) > 2.0 * Double(rows + setCount) { red = true }
      if Double(inserts.references) > 2.0 * Double(rows + insertCount) { red = true }
    }
    for length in [10_000, 100_000] {
      let (typed, count) = try typing(length)
      print("text L=\(length) edits=\(count) units=\(typed.units) units/(L+k)=\(ratio(typed.units, length + count))")
      if Double(typed.units) > 2.0 * Double(length + count) { red = true }
    }
    for subscribers in [10, 100, 1_000] {
      let (lands, reads) = try shared(subscribers)
      print("subscribers=\(subscribers) landings=\(lands) reads=\(reads)")
      if lands != 1 || reads != 1 { red = true }
    }
    for subscribers in [10, 100, 1_000] {
      let made = try typed(subscribers)
      print("typed subscribers=\(subscribers) types=2 rows=1000 item decodes=\(made)")
      if made != 2_000 { red = true }
    }
    if red { exit(1) }
  }

  static func ratio(_ work: Int, _ base: Int) -> String {
    String(format: "%.2f", Double(work) / Double(base))
  }

  static func list(_ rows: Int) throws -> Node {
    try Input.object([("rows", .array((0..<rows).map { .object([("id", .number(Double($0))), ("title", .string("t\($0)"))]) }))]).node()
  }

  /// One `set` per hundred rows, each at its own row's title.
  static func sets(_ rows: Int) throws -> (Applied, Int) {
    let count = rows / 100
    let edits = (0..<count).map { Wire.WatchEdit.set(path: ["rows", String($0 * 100), "title"]) }
    let puts = try Input.array((0..<count).map { .string("u\($0)") }).node()
    var landing = Applied()
    let landed = try list(rows).landing(edits, puts, in: &landing)
    let expected = (0..<rows).map { "{\"id\":\($0),\"title\":\"" + ($0 % 100 == 0 && $0 / 100 < count ? "u\($0 / 100)" : "t\($0)") + "\"}" }
    try require(landed.json(capacity: 16) == "{\"rows\":[" + expected.joined(separator: ",") + "]}")
    return (landing, count)
  }

  static func require(_ held: Bool) throws {
    struct Wrong: Error {}
    if !held { throw Wrong() }
  }

  /// One inserted row per hundred, each addressed in the positions the ones before it leave.
  static func inserts(_ rows: Int) throws -> (Applied, Int) {
    let count = rows / 100
    let edits = (0..<count).map { Wire.WatchEdit.splice(path: ["rows"], at: UInt32($0 * 101), cut: 0, put: 1) }
    let puts = try Input.array((0..<count).map { .object([("id", .number(Double($0 + rows))), ("title", .string("n"))]) }).node()
    var landing = Applied()
    let landed = try list(rows).landing(edits, puts, in: &landing)
    var expected: [String] = []
    var original = 0
    while expected.count < rows + count {
      if expected.count % 101 == 0 {
        expected.append("{\"id\":\(rows + expected.count / 101),\"title\":\"n\"}")
      } else {
        expected.append("{\"id\":\(original),\"title\":\"t\(original)\"}")
        original += 1
      }
    }
    try require(landed.json(capacity: 16) == "{\"rows\":[" + expected.joined(separator: ",") + "]}")
    return (landing, count)
  }

  /// One hundred one-character edits to one string, each inserting at the middle of the string as the earlier ones leave it.
  static func typing(_ length: Int) throws -> (Applied, Int) {
    let count = 100
    let edits = (0..<count).map { Wire.WatchEdit.text(path: ["note"], at: UInt32(length / 2 + $0), cut: 0, put: "x") }
    let base = String(repeating: "a", count: length)
    var landing = Applied()
    let landed = try Input.object([("note", .string(base))]).node().landing(edits, try Input.array([]).node(), in: &landing)
    let middle = length / 2
    let expected = String(base.prefix(middle)) + String(repeating: "x", count: count) + String(base.dropFirst(middle))
    try require(landed.json(capacity: 16) == "{\"note\":\"\(expected)\"}")
    return (landing, count)
  }

  /// Subscribers of two types over one held tree, decoding in turn: each type decodes the tree once.
  static func typed(_ subscribers: Int) throws -> Int {
    let held = try list(1_000)
    Counted.made = 0
    for subscriber in 0..<subscribers {
      if subscriber % 2 == 0 { _ = try held.decode(Row.self) } else { _ = try held.decode(Other.self) }
    }
    return Counted.made
  }

  /// One publish of one edit to `subscribers` subscribers that all hold the same node.
  static func shared(_ subscribers: Int) throws -> (Int, Int) {
    let held = try list(1_000)
    var reads = 0
    let publication = Publication(nil, [.set(path: ["rows", "0", "title"])], [0]) { _ in
      reads += 1
      return try Input.array([.string("u")]).node()
    }
    for _ in 0..<subscribers { _ = publication.landing(held) }
    return (publication.lands, reads)
  }
}

/// An input in the value encoding (`Value` in `crates/value`) the core answers in, each object's
/// keys ascending.
indirect enum Input {
  case number(Double)
  case string(String)
  case array([Input])
  case object([(String, Input)])

  func node() throws -> Node {
    var out: [UInt8] = []
    write(&out)
    return try Node.read(out)
  }

  private func write(_ out: inout [UInt8]) {
    switch self {
    case .number(let value):
      out.append(2)
      withUnsafeBytes(of: value.bitPattern.littleEndian) { out.append(contentsOf: $0) }
    case .string(let value):
      out.append(5)
      Input.text(value, &out)
    case .array(let items):
      out.append(7)
      Input.varint(items.count, &out)
      for item in items { item.write(&out) }
    case .object(let fields):
      out.append(8)
      Input.varint(fields.count, &out)
      for (key, value) in fields {
        Input.text(key, &out)
        value.write(&out)
      }
    }
  }

  private static func text(_ text: String, _ out: inout [UInt8]) {
    varint(text.utf8.count, &out)
    out.append(contentsOf: text.utf8)
  }

  private static func varint(_ value: Int, _ out: inout [UInt8]) {
    var rest = UInt64(value)
    while rest >= 0x80 {
      out.append(UInt8(rest & 0x7f) | 0x80)
      rest >>= 7
    }
    out.append(UInt8(rest))
  }
}

enum Counted {
  nonisolated(unsafe) static var made = 0
}

struct Row: Decodable {
  struct Item: Decodable {
    let id: Int
    let title: String

    init(from decoder: Decoder) throws {
      Counted.made += 1
      let fields = try decoder.container(keyedBy: Key.self)
      (id, title) = (try fields.decode(Int.self, forKey: .id), try fields.decode(String.self, forKey: .title))
    }

    enum Key: String, CodingKey { case id, title }
  }
  let rows: [Item]

  init(from decoder: Decoder) throws {
    rows = try decoder.container(keyedBy: Key.self).decode([Item].self, forKey: .rows)
  }

  enum Key: String, CodingKey { case rows }
}

struct Other: Decodable {
  struct Item: Decodable {
    let id: Int

    init(from decoder: Decoder) throws {
      Counted.made += 1
      id = try decoder.container(keyedBy: Key.self).decode(Int.self, forKey: .id)
    }

    enum Key: String, CodingKey { case id }
  }
  let rows: [Item]

  init(from decoder: Decoder) throws {
    rows = try decoder.container(keyedBy: Key.self).decode([Item].self, forKey: .rows)
  }

  enum Key: String, CodingKey { case rows }
}
