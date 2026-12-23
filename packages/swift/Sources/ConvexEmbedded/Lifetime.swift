import Foundation

/// docs/spec/runtime/swift.yaml, Published, Closed
protocol Member: OptimisticSink {
  /// docs/spec/runtime/swift.yaml, Closed
  func stop()
}

/// docs/spec/runtime/swift.yaml, Published, Closed; docs/spec/mutations/optimistic.yaml, Native
final class Lifetime: @unchecked Sendable {
  private struct Held {
    let key: Optimism.Key?
    let member: any Member
  }

  private final class Open {
    var held: [UInt64: Held] = [:]
    var entries: [Optimism.Key: Optimism.Entry] = [:]
  }

  private final class Closed {
    var refused: Set<UInt64> = []
  }

  private enum State {
    case open(Open)
    case closed(Closed)
  }

  private let lock = NSLock()
  private var state = State.open(Open())
  private var numbered: UInt64 = 0

  /// docs/spec/runtime/swift.yaml, Published
  func admit<M: Member>(_ query: (Optimism.Key, QueryArgs)?, _ make: (UInt64) -> M) -> M {
    lock.withLock {
      numbered += 1
      let id = numbered
      let member = make(id)
      switch state {
      case .open(let open):
        open.held[id] = Held(key: query?.0, member: member)
        if let query {
          let entry = open.entries[query.0] ?? Optimism.Entry(query.1)
          entry.sinks[id] = member
          open.entries[query.0] = entry
        }
      case .closed(let closed):
        closed.refused.insert(id)
      }
      return member
    }
  }

  /// docs/spec/runtime/swift.yaml, Published
  func locked<R>(_ body: () -> R) -> R {
    lock.withLock(body)
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  func marked<R>(_ id: UInt64, _ body: () -> R) -> R? {
    lock.withLock { holds(id) ? body() : nil }
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  func taken<R>(_ id: UInt64, _ body: () -> R) -> R? {
    lock.withLock {
      guard holds(id) else { return nil }
      switch state {
      case .open(let open):
        if let key = open.held.removeValue(forKey: id)?.key, let entry = open.entries[key] {
          entry.sinks[id] = nil
          if entry.sinks.isEmpty { open.entries[key] = nil }
        }
      case .closed(let closed):
        closed.refused.remove(id)
      }
      return body()
    }
  }

  private func holds(_ id: UInt64) -> Bool {
    switch state {
    case .open(let open): open.held[id] != nil
    case .closed(let closed): closed.refused.contains(id)
    }
  }

  /// docs/spec/runtime/swift.yaml, Closed
  func close() -> [any Member] {
    lock.withLock {
      guard case .open(let open) = state else { return [] }
      state = .closed(Closed())
      return open.held.values.map(\.member)
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func arrived(_ key: Optimism.Key, _ raw: Optimism.Raw) {
    lock.withLock {
      if case .open(let open) = state { open.entries[key]?.settled = raw }
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  func settled(_ key: Optimism.Key) -> Optimism.Raw? {
    lock.withLock {
      guard case .open(let open) = state else { return nil }
      return open.entries[key]?.settled
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  func named(_ name: String) -> [(Optimism.Key, Optimism.Known)] {
    lock.withLock {
      guard case .open(let open) = state else { return [] }
      return open.entries.compactMap { key, entry in
        key.name == name ? (key, Optimism.Known(args: entry.args, settled: entry.settled)) : nil
      }
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  func sinks(_ key: Optimism.Key) -> [any Member] {
    lock.withLock {
      guard case .open(let open) = state, let entry = open.entries[key] else { return [] }
      return Array(entry.sinks.values)
    }
  }
}
