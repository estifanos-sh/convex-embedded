import Combine
import ConvexMobile
import Foundation
import Observation
import os

/// Any Convex value as JSON: what `v.any()` fields (a block's props, a mark's value, a revision's
/// value) hold, decoded and written back unchanged.
enum JSON: Codable, Equatable, ConvexEncodable {
  case null
  case bool(Bool)
  case number(Double)
  case string(String)
  case array([JSON])
  case object([String: JSON])

  init(from decoder: Decoder) throws {
    let container = try decoder.singleValueContainer()
    if container.decodeNil() {
      self = .null
    } else if let value = try? container.decode(Bool.self) {
      self = .bool(value)
    } else if let value = try? container.decode(Double.self) {
      self = .number(value)
    } else if let value = try? container.decode(String.self) {
      self = .string(value)
    } else if let value = try? container.decode([JSON].self) {
      self = .array(value)
    } else {
      self = .object(try container.decode([String: JSON].self))
    }
  }

  func encode(to encoder: Encoder) throws {
    var container = encoder.singleValueContainer()
    switch self {
    case .null: try container.encodeNil()
    case .bool(let value): try container.encode(value)
    case .number(let value): try container.encode(value)
    case .string(let value): try container.encode(value)
    case .array(let value): try container.encode(value)
    case .object(let value): try container.encode(value)
    }
  }

  subscript(key: String) -> JSON? {
    if case .object(let fields) = self { fields[key] } else { nil }
  }

  var number: Double? {
    if case .number(let value) = self { value } else { nil }
  }

  /// The value as a person reads it: text as it is, anything else as its JSON.
  var shown: String {
    switch self {
    case .string(let text): text
    case .null: "—"
    default:
      (try? JSONEncoder().encode(self)).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
  }
}

/// One page of a paginated query.
struct PageResult<Item: Decodable & Equatable>: Decodable, Equatable {
  let page: [Item]
  let isDone: Bool
  let continueCursor: String
}

/// A failure as a screen shows it: what it says to a person, and the typed code it carries, which a
/// screen switches on (a sealed value still waiting for its key, a write the deployment refused).
struct Failure: Equatable, Error {
  let message: String
  let code: EmbeddedErrorCode?

  init(_ error: Error) {
    message = describe(error)
    if case .EmbeddedError(_, let code, _)? = error as? ClientError { self.code = code } else { code = nil }
  }

  init(message: String) {
    self.message = message
    code = nil
  }
}

/// What a failure says to a person, in words: a typed code stays on the `Failure` for the screens
/// that switch on it, never in the sentence.
func describe(_ error: Error) -> String {
  if let failure = error as? Failure { return failure.message }
  guard let failure = error as? ClientError else { return error.localizedDescription }
  switch failure {
  case .EmbeddedError(let message, _, _):
    return message
  case .ConvexError(let data):
    let decoded = try? JSONDecoder().decode(JSON.self, from: Data(data.utf8))
    if case .string(let code)? = decoded?["code"] {
      let said = Revision.explain(code)
      return said.prefix(1).uppercased() + said.dropFirst()
    }
    return decoded?.shown ?? data
  case .ServerError(let message), .InternalError(let message):
    return handlerMessage(message)
  }
}

/// A handler's error message without the `Uncaught Error:` prefix and stack Convex adds to it.
private func handlerMessage(_ message: String) -> String {
  var text = message
  for prefix in ["Uncaught ConvexError: ", "Uncaught Error: "] where text.hasPrefix(prefix) {
    text.removeFirst(prefix.count)
  }
  let line = text.split(separator: "\n", maxSplits: 1).first.map(String.init) ?? text
  return line.trimmingCharacters(in: .whitespaces)
}

/// A query held for as long as this lives: loading until its first answer lands, then each answer
/// the device's store delivers.
@MainActor @Observable
final class Live<Value: Decodable & Equatable> {
  enum State: Equatable {
    case unloaded
    case ready(Value)
    case failed(Failure)
  }

  private(set) var state: State = .unloaded
  /// How many times `state` moved: an equal answer leaves it as it was.
  @ObservationIgnored private(set) var answers = 0
  @ObservationIgnored var changed: (() -> Void)?
  @ObservationIgnored private var subscription: AnyCancellable?
  @ObservationIgnored private let name: String
  @ObservationIgnored private var watched: ContinuousClock.Instant? = .now

  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let args: [String: ConvexEncodable?]

  init(_ client: ConvexClient, _ name: String, _ args: [String: ConvexEncodable?] = [:]) {
    self.name = name
    self.client = client
    self.args = args
    subscribe()
  }

  /// Holds the query again after it failed: a failure ends a Convex subscription, and what made it
  /// fail (a field the device held only as a manifest while offline) may be gone once the link is
  /// back. A query still holding answers is left as it is.
  func reopen() {
    guard failure != nil else { return }
    state = .unloaded
    answers += 1
    watched = .now
    subscribe()
  }

  private func subscribe() {
    subscription = client.subscribe(to: name, with: args, yielding: Value.self)
      .sink(
        receiveCompletion: { [weak self] completion in
          guard case .failure(let error) = completion else { return }
          MainActor.assumeIsolated { self?.settle(.failed(Failure(error))) }
        },
        receiveValue: { [weak self] value in
          MainActor.assumeIsolated { self?.settle(.ready(value)) }
        })
  }

  var value: Value? {
    if case .ready(let value) = state { value } else { nil }
  }

  var failure: String? { failed?.message }

  var failed: Failure? {
    if case .failed(let failure) = state { failure } else { nil }
  }

  func close() {
    subscription = nil
  }

  private func settle(_ next: State) {
    if let watched {
      self.watched = nil
      Perf.watch(name, since: watched)
    }
    // An answer equal to the one held is not news: assigning it would render every view that reads it.
    if next != state {
      state = next
      answers += 1
    }
    changed?()
  }
}

/// A paginated query read as Convex's `usePaginatedQuery` reads one: the first page from the start,
/// each later page from the cursor the one before it continued at, and the results the in-order
/// prefix of the pages that have answered.
@MainActor @Observable
final class Pages<Item: Decodable & Equatable & Identifiable> where Item.ID == String {
  enum Status { case loadingFirstPage, canLoadMore, loadingMore, exhausted }

  /// `first`: the page not answered is the first. A failed page, or one held again after a
  /// failure until every page answered, stops `results` short of rows already taken
  /// (`docs/spec/principles.yaml, Deterministic`).
  private enum State: Equatable {
    case unanswered(first: Bool)
    case failed(Failure, first: Bool)
    case reopened(first: Bool)
    case canLoadMore
    case exhausted
  }

  private(set) var results: [Item] = []
  private var state: State = .unanswered(first: true)
  @ObservationIgnored var changed: (() -> Void)?
  @ObservationIgnored private var pages: [Live<PageResult<Item>>] = []
  @ObservationIgnored private let open: (String?) -> Live<PageResult<Item>>
  @ObservationIgnored private var taken: [(answers: Int, given: Int)] = []
  @ObservationIgnored private var seen = Set<String>()
  @ObservationIgnored private var rewrote = Int.max

  init(
    _ client: ConvexClient, _ name: String, _ args: [String: ConvexEncodable?] = [:],
    numItems: Double
  ) {
    open = { cursor in
      var paged = args
      paged["paginationOpts"] = ["numItems": numItems, "cursor": cursor] as [String: ConvexEncodable?]
      return Live(client, name, paged)
    }
    add(nil)
  }

  var failure: String? { failed?.message }

  var status: Status {
    switch state {
    case .unanswered(let first), .failed(_, let first), .reopened(let first):
      first ? .loadingFirstPage : .loadingMore
    case .canLoadMore: .canLoadMore
    case .exhausted: .exhausted
    }
  }

  var failed: Failure? {
    if case .failed(let failure, _) = state { failure } else { nil }
  }

  var broken: Bool {
    switch state {
    case .failed, .reopened: true
    case .unanswered, .canLoadMore, .exhausted: false
    }
  }

  /// Loads every page, each once the one before it has answered: a reader that needs the whole
  /// list (a space's page tree joins every page row) asks again from its `changed`.
  func loadAll() {
    if status == .canLoadMore { loadMore() }
  }

  /// Asks for the page after the last one, once that one has answered and more remain.
  func loadMore() {
    guard let last = pages.last?.value, !last.isDone else { return }
    add(last.continueCursor)
  }

  func reopen() {
    if case .failed(_, let first) = state { state = .reopened(first: first) }
    for page in pages { page.reopen() }
  }

  func close() {
    for page in pages { page.close() }
    pages = []
  }

  private func add(_ cursor: String?) {
    let page = open(cursor)
    page.changed = { [weak self] in self?.read() }
    pages.append(page)
    read()
  }

  /// When the read under way began: what a reader of the pages times its own work from.
  @ObservationIgnored private(set) var began: ContinuousClock.Instant = .now

  /// The first index of `results` a read rewrote since the last call, then none.
  func take() -> Int {
    defer { rewrote = Int.max }
    return min(rewrote, results.count)
  }

  private func read() {
    began = .now
    var first = 0
    var kept = 0
    while first < taken.count, first < pages.count, pages[first].answers == taken[first].answers {
      kept += taken[first].given
      first += 1
    }
    for item in results[kept...] { seen.remove(item.id) }
    taken.removeSubrange(first...)
    var items: [Item] = []
    var loading = false
    var failed: Failure?
    for page in pages[first...] {
      guard let result = page.value else {
        loading = true
        failed = page.failed
        break
      }
      let before = items.count
      for item in result.page where seen.insert(item.id).inserted { items.append(item) }
      taken.append((page.answers, items.count - before))
    }
    let atStart = pages.first?.value == nil
    let next: State =
      if let failed { .failed(failed, first: atStart) }
      else if loading, case .reopened = state { .reopened(first: atStart) }
      else if loading { .unanswered(first: atStart) }
      else if pages.last?.value?.isDone ?? false { .exhausted }
      else { .canLoadMore }
    if !results[kept...].elementsEqual(items) {
      results.replaceSubrange(kept..., with: items)
      rewrote = min(rewrote, kept)
    }
    if next != state { state = next }
    changed?()
  }
}

/// Where the replication socket stands, never yet open, open, or closed after it was, and whether
/// a write is in flight, as the Expo demo reads Convex's `ConnectionState`. A client with no
/// deployment never connects, and no fact of that state says so: it is offline from the start.
@MainActor @Observable
final class Connection {
  enum Link { case unopened, online, offline }

  private(set) var link: Link
  /// The writes the deployment has not settled, sent or not.
  private(set) var unsent = 0
  /// A write the deployment has not settled, sent or not.
  var pending: Bool { unsent > 0 }
  /// The deployment is of another wire contract, so syncing waits for an update of this app.
  private(set) var outdated = false
  /// What sync stopped by, until the network returns or the app starts again (`watchFailure`).
  private(set) var failure: ClientError?
  /// Told each time the socket opens.
  @ObservationIgnored var opened: (() -> Void)?
  @ObservationIgnored private var subscription: AnyCancellable?
  @ObservationIgnored private var protocolSubscription: AnyCancellable?
  @ObservationIgnored private var failureSubscription: AnyCancellable?

  init(_ client: ConvexClient, deployed: Bool) {
    link = deployed ? .unopened : .offline
    subscription = client.watchConnectionState()
      .receive(on: DispatchQueue.main)
      .sink { [weak self] state in
        MainActor.assumeIsolated {
          guard let self else { return }
          let next: Link =
            state.isWebSocketConnected
            ? .online
            : !deployed || state.hasEverConnected || state.connectionRetries > 0 ? .offline : .unopened
          let opening = next == .online && self.link != .online
          if next != self.link { self.link = next }
          if state.inflightMutations != self.unsent { self.unsent = state.inflightMutations }
          if opening { self.opened?() }
        }
      }
    protocolSubscription = client.watchProtocol()
      .receive(on: DispatchQueue.main)
      .sink { [weak self] state in
        MainActor.assumeIsolated {
          guard let self else { return }
          if (state == .mismatched) != self.outdated { self.outdated = state == .mismatched }
        }
      }
    failureSubscription = client.watchFailure()
      .receive(on: DispatchQueue.main)
      .sink { [weak self] failure in
        MainActor.assumeIsolated {
          guard let self else { return }
          if failure != self.failure { self.failure = failure }
        }
      }
  }
}

/// The latencies the demo shows: each a span between two events the app saw, never a timer.
@MainActor @Observable
final class Perf {
  enum Kind: String, CaseIterable {
    case list = "list"
    case online = "online"
    case open = "open"
    case keystroke = "key→commit"
    case search = "search"
    case update = "write→list"
    case keypress = "key main"
    case rows = "rows main"
  }

  private(set) var samples: [Kind: [Double]] = [:]
  @ObservationIgnored private let log = Logger(subsystem: "dev.convex.embedded.notes", category: "perf")
  @ObservationIgnored let launched = ContinuousClock.now

  func record(_ kind: Kind, since start: ContinuousClock.Instant) {
    let elapsed = start.duration(to: .now)
    let ms = Double(elapsed.components.seconds) * 1000 + Double(elapsed.components.attoseconds) / 1e15
    samples[kind, default: []].append(ms)
    log.notice("perf \(kind.rawValue, privacy: .public) \(ms, format: .fixed(precision: 2), privacy: .public) ms")
  }

  /// The bytes of each intent's arguments, by function.
  private(set) var written: [String: [Int]] = [:]

  func wrote(_ name: String, _ bytes: Int) {
    written[name, default: []].append(bytes)
    log.notice("wrote \(name, privacy: .public) \(bytes) B")
  }

  func last(_ kind: Kind) -> Double? { samples[kind]?.last }

  func percentile(_ kind: Kind, _ fraction: Double) -> Double? {
    guard let values = samples[kind]?.sorted(), !values.isEmpty else { return nil }
    return values[min(values.count - 1, Int((Double(values.count) * fraction).rounded(.down)))]
  }

  func summary() -> String {
    Kind.allCases.compactMap { kind in
      guard let count = samples[kind]?.count, let median = percentile(kind, 0.5),
        let p95 = percentile(kind, 0.95)
      else { return nil }
      return String(format: "%@ n=%d median=%.2f p95=%.2f", kind.rawValue, count, median, p95)
    }.joined(separator: "; ")
  }

  /// A query's first answer, from its watch: logged only, per query name.
  nonisolated static func watch(_ name: String, since start: ContinuousClock.Instant) {
    let elapsed = start.duration(to: .now)
    let ms = Double(elapsed.components.seconds) * 1000 + Double(elapsed.components.attoseconds) / 1e15
    Logger(subsystem: "dev.convex.embedded.notes", category: "perf")
      .notice("watch \(name, privacy: .public) \(ms, format: .fixed(precision: 2), privacy: .public) ms")
  }

  func report() {
    let bytes = written.keys.sorted().map { name in
      let sizes = written[name] ?? []
      return "\(name) n=\(sizes.count) mean=\(sizes.reduce(0, +) / max(sizes.count, 1)) B"
    }.joined(separator: "; ")
    log.notice("perf summary \(self.summary(), privacy: .public); \(bytes, privacy: .public)")
  }
}
