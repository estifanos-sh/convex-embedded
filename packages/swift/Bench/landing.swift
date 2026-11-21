import Foundation

/// The gate rows of how a landing writes (docs/spec/queries/watches.yaml, Shared): references a
/// landing of k edits places in the containers it writes, and landings a publish runs for S
/// subscribers. Counted work, no clock.
@main
struct LandingBench {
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
    for subscribers in [10, 100, 1_000] {
      let (lands, reads) = try shared(subscribers)
      print("subscribers=\(subscribers) landings=\(lands) reads=\(reads)")
      if lands != 1 || reads != 1 { red = true }
    }
    if red { exit(1) }
  }

  static func ratio(_ work: Int, _ base: Int) -> String {
    String(format: "%.2f", Double(work) / Double(base))
  }

  static func list(_ rows: Int) throws -> Node {
    var text = "{\"rows\":["
    for row in 0..<rows { text += (row > 0 ? "," : "") + "{\"id\":\(row),\"title\":\"t\(row)\"}" }
    return try Node.read(json: text + "]}")
  }

  /// One `set` per hundred rows, each at its own row's title.
  static func sets(_ rows: Int) throws -> (Landing, Int) {
    let count = rows / 100
    let edits = (0..<count).map { Wire.WatchEdit.set(path: ["rows", String($0 * 100), "title"]) }
    let puts = try Node.read(json: "[" + (0..<count).map { "\"u\($0)\"" }.joined(separator: ",") + "]")
    var landing = Landing()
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
  static func inserts(_ rows: Int) throws -> (Landing, Int) {
    let count = rows / 100
    let edits = (0..<count).map { Wire.WatchEdit.splice(path: ["rows"], at: UInt32($0 * 101), cut: 0, put: 1) }
    let puts = try Node.read(json: "[" + (0..<count).map { "{\"id\":\($0 + rows),\"title\":\"n\"}" }.joined(separator: ",") + "]")
    var landing = Landing()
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

  /// One publish of one edit to `subscribers` subscribers that all hold the same node.
  static func shared(_ subscribers: Int) throws -> (Int, Int) {
    let held = try list(1_000)
    var reads = 0
    let publication = Publication(nil, [.set(path: ["rows", "0", "title"])], [0]) { _ in
      reads += 1
      return try Node.read(json: "[\"u\"]")
    }
    for _ in 0..<subscribers { _ = publication.landing(held) }
    return (publication.lands, reads)
  }
}
