import Foundation

/// docs/spec/mutations/optimistic.yaml, Plain; docs/spec/runtime/swift.yaml, Optimistic
@MainActor
public final class OptimisticLocalStore {
  private let entries: [Optimism.Key: Optimism.Entry]
  fileprivate var set: [Optimism.Key: Optimism.Laid] = [:]

  fileprivate init(_ entries: [Optimism.Key: Optimism.Entry]) {
    self.entries = entries
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  public func getQuery<T: Decodable>(
    _ name: String, with args: [String: ConvexEncodable?]? = nil, yielding output: T.Type? = nil
  ) -> T? {
    guard let key = try? Optimism.Key(name, QueryArgs(args)) else { return nil }
    if let laid = set[key] { return laid.raw.decode(T.self) }
    return entries[key]?.settled?.decode(T.self)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  public func getAllQueries<T: Decodable>(_ name: String, yielding output: T.Type? = nil) -> [OptimisticQuery<T>] {
    var all: [Optimism.Key: OptimisticQuery<T>] = [:]
    for (key, entry) in entries where key.name == name {
      all[key] = OptimisticQuery(args: entry.args, value: entry.settled?.decode(T.self))
    }
    for (key, laid) in set where key.name == name {
      all[key] = OptimisticQuery(args: laid.args, value: laid.raw.decode(T.self))
    }
    return Array(all.values)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  public func setQuery<T: Encodable>(_ name: String, with args: [String: ConvexEncodable?]? = nil, to value: T) {
    guard let args = try? QueryArgs(args) else { return }
    setQuery(name, args: args, to: value)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  public func setQuery<T: Encodable>(_ name: String, args: QueryArgs, to value: T) {
    guard let encoded = try? JSONEncoder().encode(value) else { return }
    set[Optimism.Key(name, args)] = Optimism.Laid(args: args, raw: .laid(encoded))
  }
}

/// docs/spec/mutations/optimistic.yaml, Plain
public struct OptimisticQuery<Value> {
  public let args: QueryArgs
  public let value: Value?
}

/// docs/spec/mutations/optimistic.yaml, Plain
public struct QueryArgs: Hashable, Sendable {
  let encoded: [String: String]

  init(_ args: [String: ConvexEncodable?]?) throws {
    encoded = try args?.mapValues { try $0?.convexEncode() ?? "null" } ?? [:]
  }

  init(encoded: [String: String]) {
    self.encoded = encoded
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  public func decode<T: Decodable>(_ key: String, as type: T.Type = T.self) -> T? {
    guard let text = encoded[key] else { return nil }
    return try? JSONDecoder().decode(T.self, from: Data(text.utf8))
  }
}

/// docs/spec/mutations/optimistic.yaml, Plain
protocol OptimisticSink: AnyObject {
  /// docs/spec/mutations/optimistic.yaml, Native
  @MainActor var answered: Bool { get }
  @MainActor func show(_ laid: Data)
  @MainActor func restore()
}

/// docs/spec/runtime/swift.yaml, Published; docs/spec/mutations/optimistic.yaml, Plain
@MainActor
final class Optimism {
  struct Key: Hashable {
    let name: String
    /// docs/spec/mutations/optimistic.yaml, Native
    let args: [String: String]

    init(_ name: String, _ args: QueryArgs) {
      self.name = name
      self.args = args.encoded.mapValues(Self.canonical)
    }

    private static func canonical(_ text: String) -> String {
      guard
        let value = try? JSONSerialization.jsonObject(with: Data(text.utf8), options: .fragmentsAllowed),
        let data = try? JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed, .sortedKeys])
      else { return text }
      return String(decoding: data, as: UTF8.self)
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  enum Raw {
    case node(Node)
    case json(String)
    case laid(Data)

    func decode<T: Decodable>(_ type: T.Type) -> T? {
      switch self {
      case .node(let node): try? node.decode(T.self)
      case .json(let text): try? JSONDecoder().decode(T.self, from: Data(text.utf8))
      case .laid(let data): try? JSONDecoder().decode(T.self, from: data)
      }
    }
  }

  struct Laid {
    let args: QueryArgs
    let raw: Raw
  }

  final class Entry {
    let args: QueryArgs
    var settled: Raw?
    var sinks: [ObjectIdentifier: Weak] = [:]

    init(_ args: QueryArgs) {
      self.args = args
    }
  }

  struct Weak {
    weak var sink: (any OptimisticSink)?
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  struct Settled {
    let update: Update
    let answered: Bool
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  @MainActor
  final class Update {
    enum Phase {
      case laid
      case due(after: UInt64)
    }

    let run: @MainActor (OptimisticLocalStore) -> Void
    var phase = Phase.laid

    init(_ run: @escaping @MainActor (OptimisticLocalStore) -> Void) {
      self.run = run
    }
  }

  private var entries: [Key: Entry] = [:]
  private var updates: [Update] = []
  private var overlay: [Key: Laid] = [:]
  /// docs/spec/mutations/optimistic.yaml, Native
  private var landed: Set<Key> = []

  nonisolated init() {}

  func subscribe(_ key: Key, _ args: QueryArgs, _ sink: any OptimisticSink) {
    let entry = entries[key] ?? Entry(args)
    entries[key] = entry
    entry.sinks[ObjectIdentifier(sink)] = Weak(sink: sink)
    if sink.answered, let laid = overlay[key], case .laid(let data) = laid.raw { sink.show(data) }
  }

  func unsubscribe(_ key: Key, _ sink: any OptimisticSink) {
    guard let entry = entries[key] else { return }
    entry.sinks[ObjectIdentifier(sink)] = nil
    if entry.sinks.isEmpty { entries[key] = nil }
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func arrived(_ key: Key, _ raw: Raw, show: () -> Void) {
    entries[key]?.settled = raw
    if updates.isEmpty && overlay.isEmpty { return show() }
    landed.insert(key)
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func apply(_ update: Update) -> Bool {
    updates.append(update)
    return lay()
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func drop(_ update: Update) -> Bool {
    updates.removeAll { $0 === update }
    return lay()
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func land(_ settled: [Settled], releases: UInt64, holding: Bool) -> Bool {
    let before = updates.count
    for each in settled {
      if each.answered, holding {
        each.update.phase = .due(after: releases)
      } else {
        updates.removeAll { $0 === each.update }
      }
    }
    updates.removeAll { update in
      if case .due(let after) = update.phase { releases > after } else { false }
    }
    guard updates.count != before || !landed.isEmpty else { return false }
    return lay()
  }

  private func lay() -> Bool {
    let store = OptimisticLocalStore(entries)
    for update in updates { update.run(store) }
    let before = overlay
    overlay = store.set
    var moved = landed
    landed = []
    for (key, laid) in overlay {
      guard case .laid(let data) = laid.raw else { continue }
      if case .laid(let was)? = before[key]?.raw, was == data { continue }
      moved.insert(key)
    }
    for key in before.keys where overlay[key] == nil { moved.insert(key) }
    var handed = false
    for key in moved {
      guard let entry = entries[key] else { continue }
      for weak in entry.sinks.values {
        guard let sink = weak.sink else { continue }
        handed = true
        if sink.answered, case .laid(let data)? = overlay[key]?.raw { sink.show(data) } else { sink.restore() }
      }
    }
    return handed
  }
}
