import Combine
import ConvexEmbedded
import Foundation
import Observation
import os

/// Any Convex value as JSON: what `v.any()` fields (a block's props, a mark's value, a revision's
/// value) hold, decoded and written back unchanged.
enum JSON: Codable, Equatable, Sendable, ConvexEncodable {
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

/// A failure as a screen shows it: the sentence `Sentences.failed` has for its code (`said`), or,
/// for any other, `Sentences.unsaid` with its typed code under Details (`unsaid`). A library's message
/// is never shown; `describe` keeps it for the drill's log.
enum Failure: Equatable, Error {
  case said(String, code: String?)
  case unsaid(code: String?)

  init(_ error: Error) {
    if let failure = error as? Failure {
      self = failure
      return
    }
    switch error as? ClientError {
    case .ConvexError(let data)?:
      let decoded = try? JSONDecoder().decode(JSON.self, from: Data(data.utf8))
      if case .string(let code)? = decoded?["code"] {
        self = Failure.refused(code)
      } else if case .string(let message)? = decoded {
        self = .said(message, code: nil)
      } else {
        self = .unsaid(code: nil)
      }
    case .ServerError?, .InternalError?, nil:
      self = .unsaid(code: nil)
    }
  }

  init(message: String) {
    self = .said(message, code: nil)
  }

  /// A failure to remove a member: a device that joined by link verifies who invited it first.
  static func removing(_ error: Error) -> Failure {
    let failure = Failure(error)
    return failure.code == .unheld ? .said("This device can’t remove them yet. If you joined by a link, verify the person who invited you first. If you’re offline, try again once you’re online.", code: failure.code?.rawValue) : failure
  }

  /// A typed code as its failure: said where the demo has copy for it, unsaid otherwise.
  static func refused(_ code: String) -> Failure {
    Sentences.failed[code].map { .said($0, code: code) } ?? .unsaid(code: code)
  }

  /// The line a screen shows.
  var message: String {
    switch self {
    case .said(let message, _): message
    case .unsaid: Sentences.unsaid
    }
  }

  /// The code an unsaid failure shows under Details; nil for a said one.
  var detail: String? {
    if case .unsaid(let code) = self { code ?? "No code" } else { nil }
  }

  /// The store's typed code, which a screen switches on.
  var code: EmbeddedErrorCode? {
    switch self {
    case .said(_, let code), .unsaid(let code): code.flatMap(EmbeddedErrorCode.init(rawValue:))
    }
  }

  /// The application's own `ConvexError` code, which a screen switches on.
  var thrown: String? {
    switch self {
    case .said(_, let code), .unsaid(let code): code.flatMap { EmbeddedErrorCode(rawValue: $0) == nil ? $0 : nil }
    }
  }
}

/// A failure as the drill's log and the developer read it, the library's message included; a
/// screen shows `Failure` instead.
func describe(_ error: Error) -> String {
  if let failure = error as? Failure { return failure.message }
  guard let failure = error as? ClientError else { return error.localizedDescription }
  switch failure {
  case .ConvexError(let data):
    let decoded = try? JSONDecoder().decode(JSON.self, from: Data(data.utf8))
    if EmbeddedErrorCode(data: data) != nil, case .string(let message)? = decoded?["message"] {
      return message
    }
    if case .string(let code)? = decoded?["code"] {
      return Revision.explain(code)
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

/// Returns once `condition` holds, rechecked each time an observed value it read changes.
@MainActor
func until(_ condition: @escaping @MainActor @Sendable () -> Bool) async {
  for await held in Observations(condition) where held { return }
}

/// Runs `react` once now and again after each change to an observed value `read` reads, until the
/// task it answers is cancelled: how an owner follows another's state.
@MainActor
func observing(
  _ read: @escaping @MainActor @Sendable () -> Void,
  _ react: @escaping @MainActor () -> Void
) -> Task<Void, Never> {
  Task { @MainActor in
    for await _ in Observations(read) { react() }
  }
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
  /// Marks its `Pages` to read at the next transition; it reads nothing itself.
  @ObservationIgnored fileprivate var marked: (() -> Void)?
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

  /// Holds the query again after it failed: a failure ends a Convex subscription
  /// (docs/spec/runtime/swift.yaml, Shape), and what made it
  /// fail (a field the device held only as a manifest while offline) may be gone once the link is
  /// back. A query still holding answers is left as it is.
  func reopen() {
    guard failed != nil else { return }
    state = .unloaded
    answers += 1
    watched = .now
    subscribe()
    marked?()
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
    guard next != state else { return }
    state = next
    answers += 1
    marked?()
  }
}

/// A paginated query read as Convex's `usePaginatedQuery` reads one: the first page from the start,
/// each later page from the cursor the one before it continued at, and the results the in-order
/// prefix of the pages that have answered. The results are read from several subscriptions, its
/// pages, so they are read at each transition, once every page holds that turn's answer
/// (docs/spec/runtime/swift.yaml, Handed).
@MainActor @Observable
final class Pages<Item: Decodable & Equatable & Identifiable> {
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
  /// How many times the results or the status moved: a reader compares it with the last it read,
  /// and observes the list by it without reading the results.
  private(set) var answers = 0
  @ObservationIgnored private var pages: [Live<PageResult<Item>>] = []
  @ObservationIgnored private let open: (String?) -> Live<PageResult<Item>>
  @ObservationIgnored private var taken: [(answers: Int, given: Int)] = []
  /// The first index of `results` a read rewrote since the last `take()`, nil while none did.
  @ObservationIgnored private var rewrote: Int?
  @ObservationIgnored private var transitions: AnyCancellable?
  /// Whether a page moved since the last read.
  @ObservationIgnored private var dirty = false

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
    transitions = client.watchTransitions().sink { [weak self] in
      MainActor.assumeIsolated { self?.transitioned() }
    }
  }

  var status: Status {
    switch state {
    case .unanswered(let first), .failed(_, let first), .reopened(let first):
      first ? .loadingFirstPage : .loadingMore
    case .canLoadMore: .canLoadMore
    case .exhausted: .exhausted
    }
  }

  /// Whether a page after the first is still to read, or reading; a failed one is neither.
  var more: Bool { failed == nil && (status == .canLoadMore || status == .loadingMore) }

  var failed: Failure? {
    if case .failed(let failure, _) = state { failure } else { nil }
  }

  var broken: Bool {
    switch state {
    case .failed, .reopened: true
    case .unanswered, .canLoadMore, .exhausted: false
    }
  }

  /// Asks for the page after the last one, once that one has answered and more remain.
  func loadMore() {
    guard let last = pages.last?.value, !last.isDone else { return }
    add(last.continueCursor)
  }

  func reopen() {
    if case .failed(_, let first) = state { state = .reopened(first: first) }
    for page in pages { page.reopen() }
    read()
  }

  func close() {
    transitions = nil
    for page in pages { page.close() }
    pages = []
  }

  private func add(_ cursor: String?) {
    let page = open(cursor)
    page.marked = { [weak self] in self?.dirty = true }
    pages.append(page)
    read()
  }

  /// Reads the pages at a transition, only where one moved since the last read.
  func transitioned() {
    if dirty { read() }
  }

  /// The first index of `results` a read rewrote since the last call, then none.
  func take() -> Int {
    defer { rewrote = nil }
    return min(rewrote ?? results.count, results.count)
  }

  /// Lays the results and status from each page's answer as it stands; a read that finds every
  /// page as it last read them moves nothing.
  private func read() {
    dirty = false
    var first = 0
    var kept = 0
    while first < taken.count, first < pages.count, pages[first].answers == taken[first].answers {
      kept += taken[first].given
      first += 1
    }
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
      items.append(contentsOf: result.page)
      taken.append((page.answers, result.page.count))
    }
    let atStart = pages.first?.value == nil
    let next: State =
      if let failed { .failed(failed, first: atStart) }
      else if loading, case .reopened = state { .reopened(first: atStart) }
      else if loading { .unanswered(first: atStart) }
      else if pages.last?.value?.isDone ?? false { .exhausted }
      else { .canLoadMore }
    let different = !results[kept...].elementsEqual(items)
    guard different || next != state else { return }
    if different {
      results.replaceSubrange(kept..., with: items)
      rewrote = min(rewrote ?? kept, kept)
    }
    if next != state { state = next }
    answers += 1
  }
}

/// Where this device's writes stand, as `demos/notes/lib/stance.ts` says it for the TypeScript
/// apps: each case holds only what it says, the writes the deployment has not settled (`unsent`)
/// wherever they can still wait, and the failure sync stopped by only while it is stopped.
enum Stance: Equatable {
  case synced
  case dialed(unsent: Int)
  case paused(unsent: Int)
  case unsettled(unsent: Int)
  case offline(unsent: Int)
  case outdated(unsent: Int)
  case stopped(unsent: Int, failure: ClientError)

  var phase: Phase {
    switch self {
    case .synced: .synced
    case .dialed: .dialed
    case .paused: .paused
    case .unsettled: .unsettled
    case .offline: .offline
    case .outdated: .outdated
    case .stopped: .stopped
    }
  }

  var unsent: Int {
    switch self {
    case .synced: 0
    case .dialed(let unsent), .paused(let unsent), .unsettled(let unsent), .offline(let unsent),
      .outdated(let unsent), .stopped(let unsent, _):
      unsent
    }
  }
}

/// The device's `Stance`, written only when what it says changes, built over the client's
/// four reports: the link, its wire contract, the sign-in wait and the failure sync stopped by.
/// `link` is the socket alone, for what shows only offline. A client with no deployment never
/// connects, and no fact of that state says so: it is offline from the start.
@MainActor @Observable
final class Connection {
  enum Link { case unopened, online, offline }

  private(set) var stance: Stance
  private(set) var link: Link
  /// The client's latest reports, which the stance is read from.
  @ObservationIgnored private var reported: Reported
  /// One loop over each of the client's reports, while this connection lives.
  @ObservationIgnored private var watches: [Task<Void, Never>] = []

  private struct Reported {
    var link: Link
    var unsent = 0
    var outdated = false
    var paused: Paused?
    var failure: ClientError?

    var stance: Stance {
      if outdated { return .outdated(unsent: unsent) }
      if let failure { return .stopped(unsent: unsent, failure: failure) }
      // Offline, a token cannot refresh: the missing link is the cause, ahead of the sign-in wait.
      if link == .offline { return .offline(unsent: unsent) }
      if paused != nil { return .paused(unsent: unsent) }
      return link == .online ? (unsent == 0 ? .synced : .unsettled(unsent: unsent)) : .dialed(unsent: unsent)
    }
  }

  init(_ client: ConvexClient, deployed: Bool) {
    let first = Reported(link: deployed ? .unopened : .offline)
    reported = first
    link = first.link
    stance = first.stance
    // Each loop holds the client and this connection weakly, ends once it is gone, and is
    // cancelled when it goes.
    watches = [
      Task { [weak self, weak client] in
        guard let states = client?.watchConnectionState().values else { return }
        for await state in states {
          guard let self else { return }
          self.report { reported in
            reported.link =
              state.isWebSocketConnected
              ? .online
              : !deployed || state.hasEverConnected || state.connectionRetries > 0 ? .offline : .unopened
            reported.unsent = state.inflightMutations
          }
        }
      },
      Task { [weak self, weak client] in
        guard let states = client?.watchProtocol().values else { return }
        for await state in states {
          guard let self else { return }
          self.report { $0.outdated = state != .current }
        }
      },
      Task { [weak self, weak client] in
        guard let states = client?.watchPaused().values else { return }
        for await paused in states {
          guard let self else { return }
          self.report { $0.paused = paused }
        }
      },
      Task { [weak self, weak client] in
        guard let states = client?.watchFailure().values else { return }
        for await failure in states {
          guard let self else { return }
          self.report { $0.failure = failure }
        }
      },
    ]
  }

  deinit {
    for watch in watches { watch.cancel() }
  }

  private func report(_ change: (inout Reported) -> Void) {
    change(&reported)
    if reported.link != link { link = reported.link }
    let next = reported.stance
    if next != stance { stance = next }
  }
}

#if DRILL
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

  @ObservationIgnored private(set) var samples: [Kind: [Double]] = [:]
  @ObservationIgnored private let log = Logger(subsystem: "dev.convex.embedded.notes", category: "perf")
  @ObservationIgnored let launched = ContinuousClock.now

  func record(_ kind: Kind, since start: ContinuousClock.Instant) {
    let elapsed = start.duration(to: .now)
    let ms = Double(elapsed.components.seconds) * 1000 + Double(elapsed.components.attoseconds) / 1e15
    samples[kind, default: []].append(ms)
    log.notice("perf \(kind.rawValue, privacy: .public) \(ms, format: .fixed(precision: 2), privacy: .public) ms")
  }

  /// The bytes of each intent's arguments, by function.
  @ObservationIgnored private(set) var written: [String: [Int]] = [:]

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
#else
/// A shipped build logs no latencies: the Bench configuration's `Perf` does.
@MainActor
final class Perf {
  enum Kind { case keystroke, keypress }

  func record(_ kind: Kind, since start: ContinuousClock.Instant) {}

  func wrote(_ name: String, _ bytes: Int) {}

  nonisolated static func watch(_ name: String, since start: ContinuousClock.Instant) {}
}
#endif
