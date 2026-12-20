import Foundation

/// docs/spec/queries/watches.yaml, Shared; docs/spec/runtime/swift.yaml, Followed
final class Publication {
  let answer: Wire.CoreAnswer?
  let edits: [Wire.WatchEdit]?
  private let puts: [UInt8]?
  private let parse: ([UInt8]) throws -> Node
  private var parsed: Node?
  private var landed: [ObjectIdentifier: (held: Node, node: Node?)] = [:]
  private var whole: Node?
  /// docs/spec/runtime/swift.yaml, Copied
  private(set) var landings = Applied()
  private(set) var lands = 0

  init(
    _ answer: Wire.CoreAnswer?, _ edits: [Wire.WatchEdit]?, _ puts: [UInt8]?,
    parse: @escaping ([UInt8]) throws -> Node = Node.read
  ) {
    self.answer = answer
    self.edits = edits
    self.puts = puts
    self.parse = parse
  }

  /// docs/spec/runtime/swift.yaml, Copied
  func landing(_ held: Node) -> Node? {
    if let done = landed[ObjectIdentifier(held)] { return done.node }
    lands += 1
    let node = try? land(held)
    landed[ObjectIdentifier(held)] = (held, node)
    return node
  }

  private func land(_ held: Node) throws -> Node {
    guard let edits, let puts else { throw Node.Unlanded() }
    let values = try parsed ?? parse(puts)
    parsed = values
    return try held.landing(edits, values, in: &landings)
  }

  /// docs/spec/runtime/swift.yaml, Tree
  func read(_ value: [UInt8]) throws -> Node {
    if let whole { return whole }
    let node = try Node.read(value)
    whole = node
    return node
  }
}
