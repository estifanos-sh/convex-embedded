import Foundation

/// One publish of a watch the core shares among its subscribers, read and landed once for every
/// subscriber it reaches (docs/spec/queries/watches.yaml, Shared): each subscriber that holds the
/// same node gets the same landed node.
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
  /// The work counted: landings run, and the containers and references they made.
  private(set) var landings = Landing()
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

  /// `held` with the edits landed over it, nil where they do not land.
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

  /// The whole answer `value` encodes, read once.
  func read(_ value: [UInt8]) throws -> Node {
    if let whole { return whole }
    let node = try Node.read(value)
    whole = node
    return node
  }

  /// The Convex JSON of the whole answer `value` encodes, and its tree, read once.
  func spell(_ value: [UInt8], _ json: ([UInt8]) throws -> String) throws -> (json: String, node: Node) {
    if let spelled { return spelled }
    let text = try json(value)
    let made = (json: text, node: try Node.read(json: text))
    spelled = made
    return made
  }

  /// The JSON of a landed `node`, written once.
  func json(_ node: Node, capacity: Int) -> String {
    if let done = written[ObjectIdentifier(node)] { return done.json }
    let text = node.json(capacity: capacity)
    written[ObjectIdentifier(node)] = (node, text)
    return text
  }
}
