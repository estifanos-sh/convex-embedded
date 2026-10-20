import Foundation
import Network
import os

/// The deployment a device replicates with, when it has one.
struct Deployment {
  let url: String
  let clientId: String
}

/// One function of the application's pack, as the core describes it.
struct Described: Decodable {
  let name: String
  let kind: String
  let `internal`: Bool?
  let placement: String?

  var local: Bool { placement == "local" }
}

/// The handler of one watch: the answers the core releases to its subscriber, nil while it loads.
protocol Watching: AnyObject {
  func publish(_ answer: Wire.CoreAnswer?)
}

/// A token source: the ID token the application's provider holds, fresh when `refresh` asks.
typealias TokenSource = (_ refresh: Bool) async throws -> String?

/// A store opened on this device: its core, which runs on a thread the library owns and hands this
/// class each turn's effects, and the one serial queue of this class's host code, which performs
/// them and takes every event that reaches it (sockets, transfers, the application's calls). No
/// state of the class is touched off that queue.
final class Device: CorePerformer, @unchecked Sendable {
  enum State {
    case open
    case closed(Error?)
  }

  static let log = Logger(subsystem: "dev.convex.embedded", category: "store")
  /// The terminal failures of a store its owner must reopen.
  private static let reopen: Set<String> = ["EMBEDDED_COMMIT_INDETERMINATE", "EMBEDDED_STORE_ENDED"]
  private static let ended = Wire.Failure(code: "EMBEDDED_STORE_ENDED", message: "the store was closed")
  private static let unauthenticated = "unauthenticated"
  /// The index of the store's `setup` call, as the generated `requestSetup` writes it.
  private static let setup: UInt32 = 0

  let deployment: Deployment?
  let queue = DispatchQueue(label: "dev.convex.embedded.host")
  private var placed: Placed?
  private(set) var core: Core?
  private(set) var state = State.open
  private var answers: [UInt32: (Result<Wire.CoreAnswer, Error>) -> Void] = [:]
  private var issued: UInt32 = 0
  private var watches: [UInt32: Watching] = [:]
  private var watched: UInt32 = 0
  private let ids = UUID().uuidString
  private var mutations = 0
  private(set) var functions: [String: Described] = [:]
  private var sources: [UInt32: TokenSource?] = [:]
  private var providers: UInt32 = 0
  /// The provider calls run as, or 0 before the application installed one.
  private(set) var provider: UInt32 = 0
  private lazy var sockets = Sockets(device: self)
  private lazy var transfers = Transfers(device: self)
  private let reachability = NWPathMonitor()
  /// Where replication stands, each time the core reports it moved.
  var onStatus: ((Wire.Status) -> Void)?

  private init(deployment: Deployment?) {
    self.deployment = deployment
  }

  /// Opens the store `store` names and installs the application's functions in its core, its pack
  /// placed while the store opens.
  static func open(store: EmbeddedStore, deployment: Deployment?) async throws -> Device {
    guard Core.compatible else {
      throw Wire.Refused(
        failure: Wire.Failure(
          code: "EMBEDDED_INVARIANT", message: "the native library was not built from this package"))
    }
    try store.prepare()
    async let placing = Self.place(store)
    let device = Device(deployment: deployment)
    let opening: Result<Void, Error> = await withCheckedContinuation { continuation in
      Core.open(path: store.path, identity: unauthenticated, performer: device) { result in
        device.queue.async {
          switch result {
          case .success(let core):
            device.core = core
            continuation.resume(returning: .success(()))
          case .failure(let error):
            continuation.resume(returning: .failure(error))
          }
        }
      }
    }
    do {
      try opening.get()
    } catch {
      _ = try? await placing
      throw error
    }
    do {
      device.placed = try await placing
      try await device.start()
    } catch {
      await device.close()
      throw error
    }
    return device
  }

  private static func place(_ store: EmbeddedStore) async throws -> Placed {
    try await withCheckedThrowingContinuation { continuation in
      Core.place(origin: store.pack, dir: store.placed) { continuation.resume(with: $0) }
    }
  }

  private func start() async throws {
    guard let core, let placed else { return }
    let out = Wire.Writer()
    out.u32(Self.setup)
    out.raw(placed.store)
    try Wire.Reply.read(try await core.call(out.finish())) { _ in }
    _ = try await ask { .install(call: $0, root: placed.root, files: []) }
    let answers = try await Wire.Calls(transport: core).read(reads: [.functions])
    functions = try Self.describe(answers)
    run { self.give(.jobs(local: self.deployment != nil)) }
    if deployment != nil {
      reachability.pathUpdateHandler = { [weak self] path in
        self?.queue.async { self?.give(.network(online: path.status == .satisfied)) }
      }
      reachability.start(queue: queue)
    }
    await replicate()
  }

  private static func describe(_ answers: [Wire.ReadAnswer]) throws -> [String: Described] {
    guard answers.count == 1, case .value(let value?) = answers[0] else { return [:] }
    let json = try Core.json(value.encoded)
    let described = try JSONDecoder().decode([Described].self, from: Data(json.utf8))
    return Dictionary(described.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
  }

  /// Runs `work` on the queue.
  func run(_ work: @escaping () -> Void) {
    queue.async(execute: work)
  }

  /// Runs `work` on the queue and answers what it returned.
  func on<T>(_ work: @escaping () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
      queue.async { continuation.resume(with: Result(catching: work)) }
    }
  }

  /// Queues `input` for the core's next turn.
  func give(_ input: Wire.CoreInput) {
    guard case .open = state, let core else { return }
    do {
      try core.give([input])
    } catch {
      fail(error)
    }
  }

  /// Makes a call under a fresh id, `answered` settling once.
  @discardableResult
  func open(
    _ build: (UInt32) -> Wire.CoreInput,
    answered: @escaping (Result<Wire.CoreAnswer, Error>) -> Void
  ) -> UInt32 {
    issued &+= 1
    let call = issued
    if case .closed(let error) = state {
      answered(.failure(error ?? Wire.Refused(failure: Self.ended)))
      return call
    }
    answers[call] = answered
    give(build(call))
    return call
  }

  /// The answer to the call `build` makes; a caller that is cancelled abandons it, and a call not
  /// yet granted never runs.
  func ask(_ build: @escaping (UInt32) -> Wire.CoreInput) async throws -> Wire.CoreAnswer {
    let call = Pending()
    return try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { continuation in
        queue.async {
          call.id = self.open(build) { continuation.resume(with: $0) }
        }
      }
    } onCancel: {
      queue.async { if let id = call.id { self.give(.abandon(call: id)) } }
    }
  }

  func watching(_ handler: Watching) -> UInt32 {
    watched &+= 1
    watches[watched] = handler
    return watched
  }

  func unwatch(_ watch: UInt32) {
    watches[watch] = nil
    give(.unwatch(watch: watch))
  }

  func mutationId() -> String {
    defer { mutations += 1 }
    return "\(ids):\(mutations)"
  }

  /// A call's request: its name, its arguments' encoding and what the store must stand as.
  func request(
    _ kind: Wire.CallKind, _ name: String, _ args: [UInt8], mutation: String? = nil
  ) -> Wire.CallRequest {
    Wire.CallRequest(
      kind: kind, name: name, args: args, stand: stand,
      push: mutation.map { Wire.PushCall(mutationId: $0, function: name, seed: "rng:\(UUID().uuidString)") })
  }

  /// What the core describes of a function: absent for one the pack does not register.
  func described(_ name: String) -> Described? {
    functions[name.hasSuffix(":default") ? String(name.dropLast(8)) : name]
  }

  var stand: Wire.Stand { provider == 0 ? .any : .provider(provider: provider) }

  /// Installs the application's token source: the newest provider is the one calls stand as, and a
  /// provider cleared has no source, its identity the unauthenticated one.
  func install(_ source: TokenSource?) {
    providers &+= 1
    let installed = providers
    let replaces = provider == 0 ? nil : provider
    sources[installed] = .some(source)
    provider = installed
    give(.auth(provider: installed, source: source != nil, replaces: replaces, hosted: deployment != nil))
    if let replaces { sources[replaces] = nil }
    Task { await self.replicate() }
  }

  /// Replicates with the deployment as the provider installed now: the core attaches, pulls,
  /// restarts after a failure on its reconnect clock, and starts again under another provider.
  func replicate() async {
    guard let deployment, let placed else { return }
    do {
      _ = try await ask { call in
        .start(
          call: call,
          options: Wire.RemoteOptions(
            url: deployment.url, convexClientHeader: deployment.clientId,
            schemaHash: placed.schema, moduleGraphHash: placed.graph,
            contractId: Wire.Contract.wire,
            provider: self.provider == 0 ? nil : self.provider))
      }
    } catch {
      Self.log.error("\(String(describing: error), privacy: .public)")
    }
  }

  func flush() async throws {
    _ = try await ask { .flush(call: $0) }
  }

  /// The core or this host failed: everything waiting on the core is refused with `error`.
  func fail(_ error: Error) {
    guard case .open = state else { return }
    state = .closed(error)
    let waiting = answers
    answers = [:]
    for answered in waiting.values { answered(.failure(error)) }
  }

  /// Closes the store once every write is durable and releases everything the host holds.
  func close() async {
    let closing: Core? = await withCheckedContinuation { continuation in
      queue.async {
        guard case .open = self.state else { return continuation.resume(returning: nil) }
        self.state = .closed(nil)
        self.reachability.cancel()
        self.transfers.abort()
        self.sockets.closeAll()
        let waiting = self.answers
        self.answers = [:]
        for answered in waiting.values { answered(.failure(Wire.Refused(failure: Self.ended))) }
        continuation.resume(returning: self.core)
      }
    }
    guard let closing else { return }
    await withCheckedContinuation { continuation in
      closing.close { error in
        if let error { Self.log.error("\(String(describing: error), privacy: .public)") }
        continuation.resume()
      }
    }
  }

  // MARK: CorePerformer, called on the core's thread

  func connect(socket: UInt32, url: String, client: String) {
    run { self.sockets.connect(socket: socket, url: url, client: client) }
  }

  func send(socket: UInt32, message: String) {
    run { self.sockets.send(socket: socket, message: message) }
  }

  func close(socket: UInt32) {
    run { self.sockets.close(socket: socket) }
  }

  func auth(op: UInt32, provider: UInt32, refresh: Bool) {
    run { self.token(op: op, provider: provider, refresh: refresh) }
  }

  func upload(op: UInt32, upload: Wire.Upload) {
    run { self.transfers.upload(op: op, upload: upload) }
  }

  func download(op: UInt32, url: String, chunk: UInt32) {
    run { self.transfers.download(op: op, url: url, chunk: chunk) }
  }

  func cancel(op: UInt32) {
    run { self.transfers.cancel(op: op) }
  }

  func fetch(op: UInt32, request: Wire.FetchRequest) {
    run { self.transfers.fetch(op: op, request: request) }
  }

  func app(_ reply: [UInt8]) {
    run {
      do {
        for effect in try Self.effects(reply) { self.perform(effect) }
      } catch {
        self.fail(error)
      }
    }
  }

  /// The effects a turn released, behind the byte that says whether more is owed and the instant
  /// the core next wakes at.
  private static func effects(_ reply: [UInt8]) throws -> [Wire.CoreEffect] {
    try Wire.Reply.read(reply) { input in
      _ = try input.bool()
      if try input.bool() { _ = try input.f64() }
      var effects: [Wire.CoreEffect] = []
      while !input.done { effects.append(try Wire.readEffect(input)) }
      return effects
    }
  }

  private func perform(_ effect: Wire.CoreEffect) {
    switch effect {
    case .settle(let call, let answer):
      guard let answered = answers.removeValue(forKey: call) else { return }
      if case .failed(let failure) = answer {
        answered(.failure(Wire.Refused(failure: failure)))
      } else {
        answered(.success(answer))
      }
    case .status(let status): onStatus?(status)
    case .publish(let watch, _, let answer): watches[watch]?.publish(answer)
    case .ended(let failure):
      Self.log.error("\(failure.message, privacy: .public)")
      if let code = failure.code, Self.reopen.contains(code) { fail(Wire.Refused(failure: failure)) }
    case .connect, .send, .taken, .close, .auth, .upload, .download, .cancel, .fetch, .identity,
      .moved, .trace, .tick:
      return
    }
  }

  private func token(op: UInt32, provider: UInt32, refresh: Bool) {
    guard let source = sources[provider] else {
      return give(
        .token(op: op, failure: Wire.HostFailure(kind: .provider, message: "the token provider was replaced")))
    }
    Task {
      let input: Wire.CoreInput
      do {
        input = .token(op: op, token: try await source?(refresh))
      } catch {
        input = .token(op: op, failure: Wire.HostFailure(kind: .provider, message: error.localizedDescription))
      }
      self.run { self.give(input) }
    }
  }
}

/// A call's id, known once the queue made it, read by its cancellation.
private final class Pending: @unchecked Sendable {
  var id: UInt32?
}
