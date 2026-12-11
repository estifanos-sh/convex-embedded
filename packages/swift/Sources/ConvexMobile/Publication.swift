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
  private var spelled: (json: String, node: Node)?
  private var written: [ObjectIdentifier: (node: Node, json: String)] = [:]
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

  /// docs/spec/runtime/swift.yaml, Tree
  func spell(_ value: [UInt8]) throws -> (json: String, node: Node) {
    if let spelled { return spelled }
    let node = try read(value)
    let made = (json: node.json(capacity: value.count + value.count / 2), node: node)
    spelled = made
    return made
  }

  /// docs/spec/runtime/swift.yaml, Tree
  func json(_ node: Node, capacity: Int) -> String {
    if let done = written[ObjectIdentifier(node)] { return done.json }
    let text = node.json(capacity: capacity)
    written[ObjectIdentifier(node)] = (node, text)
    return text
  }
}
