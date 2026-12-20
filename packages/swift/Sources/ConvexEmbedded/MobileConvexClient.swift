import Combine
import Foundation

/// docs/spec/runtime/swift.yaml, Routed, Started
public final class MobileConvexClient: MobileConvexClientProtocol, @unchecked Sendable {
  private let opening: Opener
  /// docs/spec/fields/base.yaml, Device
  private let taken = Taken()

  /// docs/spec/runtime/swift.yaml, Shape, Connection
  public init(
    deploymentUrl: String, clientId: String, webSocketStateSubscriber: WebSocketStateSubscriber?,
    store: EmbeddedStore = .default, exporter: (any SpanExporter)? = nil
  ) {
    opening = Opener(
      deployment: deploymentUrl.isEmpty ? nil : Deployment(url: deploymentUrl, clientId: clientId),
      subscriber: webSocketStateSubscriber, store: store, taken: taken, exporter: exporter)
  }

  /// docs/spec/runtime/swift.yaml, Routed
  public func query(name: String, args: [String: String]) async throws -> String {
    try await run(.query, name, args).json(capacity: 256)
  }

  /// docs/spec/runtime/swift.yaml, Routed
  public func mutation(name: String, args: [String: String]) async throws -> String {
    try await run(.mutation, name, args).json(capacity: 256)
  }

  /// docs/spec/runtime/swift.yaml, Routed
  public func action(name: String, args: [String: String]) async throws -> String {
    try await run(.action, name, args).json(capacity: 256)
  }

  /// docs/spec/runtime/swift.yaml, Published
  public func subscribe(name: String, args: [String: String], subscriber: QuerySubscriber)
    async throws -> SubscriptionHandle
  {
    let device = try await opening.device()
    let encoded = try Self.encode(args)
    do {
      return try await device.on {
        let watch = try device.watch(Watcher(subscriber)) {
          .watch(
            watch: $0, provider: device.provider ?? 0,
            request: device.request(.query, name, encoded, landed: nil),
            hosted: device.deployment != nil)
        }
        return SubscriptionHandle { device.run { device.unwatch(watch) } }
      }
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  public func setAuth(token: String?) async throws {
    try await install(token.map { held in { _ in held } })
  }

  /// docs/spec/runtime/swift.yaml, Authed
  public func setAuthCallback(provider: AuthTokenProvider?) async throws {
    try await install(provider.map { held in { refresh in try await held.fetchToken(forceRefresh: refresh) } })
  }

  /// docs/spec/runtime/swift.yaml, Flushed
  public func flush() async throws {
    let device = try await opening.device()
    do {
      try await device.flush()
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Cleared
  public func clear() async throws {
    let device = try await opening.device()
    do {
      try await device.clear()
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Closed
  public func close() async throws {
    do {
      try await opening.close()
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/sync/peers.yaml, Members; docs/spec/runtime/swift.yaml, Session
  func share(_ open: Bool) async throws -> Host {
    let device = try await opening.device()
    do {
      _ = try await device.ask { .session(call: $0, open: open) }
    } catch {
      throw Self.failure(error)
    }
    return device
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  var optimism: Optimism { taken.optimism }

  /// docs/spec/mutations/optimistic.yaml, Plain
  @MainActor
  func apply(_ update: Optimism.Update) {
    taken.laid(optimism.apply(update))
  }

  /// docs/spec/runtime/swift.yaml, Handed
  func transitions() -> AnyPublisher<Void, Never> {
    taken.transitions.eraseToAnyPublisher()
  }

  /// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
  func peers() -> AnyPublisher<[PeerRoom], Never> {
    let opening = opening
    return Deferred {
      Future<Host?, Never> { promise in
        Task { promise(.success(try? await opening.device())) }
      }
    }
    .flatMap { device -> AnyPublisher<[PeerRoom], Never> in
      guard let device else { return Empty().eraseToAnyPublisher() }
      return device.rooms
        .compactMap { $0 }
        .handleEvents(
          receiveSubscription: { _ in device.report(true) },
          receiveCancel: { device.report(false) })
        .eraseToAnyPublisher()
    }
    .eraseToAnyPublisher()
  }

  private func install(_ source: TokenSource?) async throws {
    let device = try await opening.device()
    do {
      try await device.install(source)
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Tree, Decoded, Routed
  nonisolated(nonsending) func run(
    _ kind: Wire.CallKind, _ name: String, _ args: [String: String], laid update: Optimism.Update? = nil
  ) async throws -> Node {
    let landed = kind == .mutation ? taken.make() : nil
    let device: Host
    let request: Wire.CallRequest
    do {
      device = try await opening.device()
      request = device.request(kind, name, try Self.encode(args), landed: landed)
    } catch {
      if kind == .mutation { taken.unmake() }
      if let update {
        let taken = taken
        await MainActor.run { taken.settle([Optimism.Settled(update: update, answered: false)]) }
      }
      throw error
    }
    do {
      return try Self.value(try await device.ask(laid: update) { .call(call: $0, request: request) })
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Codec
  private static func encode(_ args: [String: String]) throws -> [UInt8] {
    var text = "{"
    for (name, json) in args {
      if text.utf8.count > 1 { text += "," }
      text += try String(decoding: JSONEncoder().encode(name), as: UTF8.self) + ":" + json
    }
    do {
      return try Core.value(json: text + "}")
    } catch {
      throw failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Tree
  private static func json(_ node: Node, _ encoded: [UInt8]) -> String {
    node.json(capacity: encoded.count + encoded.count / 2)
  }

  private static func value(_ answer: Wire.CoreAnswer) throws -> Node {
    switch answer {
    case .returned(let value): return try Node.read(value)
    case .threw(let failure): throw try thrown(failure)
    case .left:
      throw coded(
        "EMBEDDED_RUNTIME",
        "The store moved to another identity partition while this work ran; it was not applied.")
    default: throw coded("EMBEDDED_INVARIANT", "the core answered another call")
    }
  }

  /// docs/spec/runtime/swift.yaml, Thrown
  fileprivate static func thrown(_ failure: Wire.Failure) throws -> ClientError {
    guard let data = failure.data else {
      if let code = failure.code { return coded(code, failure.message, failure.refusal) }
      return .ServerError(msg: failure.message)
    }
    let node = try Node.read(data.encoded)
    return .ConvexError(data: json(node, data.encoded))
  }

  /// docs/spec/runtime/swift.yaml, Thrown
  fileprivate static func held(_ failure: Wire.Failure) throws -> (String, String?) {
    guard let data = failure.data else { return (failure.message, nil) }
    let node = try Node.read(data.encoded)
    let text = json(node, data.encoded)
    guard case .string(let message) = node.kind else { return (text, text) }
    return (message, text)
  }

  private static func coded(_ code: String, _ message: String, _ refusal: String? = nil) -> ClientError {
    .EmbeddedError(msg: message, code: EmbeddedErrorCode(rawValue: code) ?? .invariant, refusal: refusal)
  }

  /// docs/spec/runtime/swift.yaml, Thrown
  fileprivate static func serverError(_ failure: Wire.Failure) -> ClientError {
    failure.code.map { coded($0, failure.message, failure.refusal) } ?? .ServerError(msg: failure.message)
  }

  /// docs/spec/errors/codes.yaml, Bridged
  fileprivate static func internalError(_ failure: Wire.Failure) -> ClientError {
    coded(failure.code ?? "EMBEDDED_INVARIANT", failure.message, failure.refusal)
  }

  /// docs/spec/errors/codes.yaml, Bridged
  fileprivate static func failure(_ error: Error) -> ClientError {
    switch error {
    case let error as ClientError: return error
    case let error as Wire.Refused: return internalError(error.failure)
    case let error as Wire.Malformed: return coded("EMBEDDED_INVALID_ARGUMENT", error.message)
    case let error as CocoaError where error.isFileError: return coded("EMBEDDED_STORAGE", error.localizedDescription)
    case let error as POSIXError: return coded("EMBEDDED_STORAGE", error.localizedDescription)
    default: return coded("EMBEDDED_INVARIANT", error.localizedDescription)
    }
  }
}

/// docs/spec/runtime/swift.yaml, Started, Closed
private actor Opener {
  private let deployment: Deployment?
  private let subscriber: WebSocketStateSubscriber?
  private let store: EmbeddedStore
  private let taken: Taken
  private let exporter: (any SpanExporter)?
  private var phase = Phase.idle

  /// docs/spec/storage/close.md, Settled; docs/spec/runtime/swift.yaml, Started, Closed
  private enum Phase {
    case idle
    case asked(Task<Host, Error>)
    case open(Host)
    case fenced(Task<Void, Error>)
  }

  init(
    deployment: Deployment?, subscriber: WebSocketStateSubscriber?, store: EmbeddedStore,
    taken: Taken, exporter: (any SpanExporter)?
  ) {
    self.deployment = deployment
    self.subscriber = subscriber
    self.store = store
    self.taken = taken
    self.exporter = exporter
  }

  func device() async throws -> Host {
    switch phase {
    case .fenced:
      throw ClientError.EmbeddedError(
        msg: "method called after shutdown began", code: .closed, refusal: nil)
    case .open(let device):
      return device
    case .asked(let opening):
      return try await opening.value
    case .idle:
      break
    }
    let (deployment, subscriber, store, taken, exporter) = (deployment, subscriber, store, taken, exporter)
    let opening = Task {
      let device: Host
      do {
        device = try await Host.open(store: store, deployment: deployment, taken: taken, exporter: exporter)
      } catch {
        throw MobileConvexClient.failure(error)
      }
      if let subscriber {
        let observed = Observed(subscriber)
        device.run { device.onStatus = { observed.report($0) } }
      }
      return device
    }
    phase = .asked(opening)
    do {
      let device = try await opening.value
      if case .asked(let asked) = phase, asked == opening { phase = .open(device) }
      return device
    } catch {
      if case .asked(let asked) = phase, asked == opening { phase = .idle }
      throw error
    }
  }

  /// docs/spec/runtime/swift.yaml, Closed
  func close() async throws {
    let done: Task<Void, Error>
    switch phase {
    case .fenced(let fenced):
      done = fenced
    case .idle:
      done = Task {}
    case .open(let device):
      done = Task { try await device.close() }
    case .asked(let opening):
      done = Task {
        guard let device = try? await opening.value else { return }
        try await device.close()
      }
    }
    phase = .fenced(done)
    try await done.value
  }
}

/// docs/spec/runtime/swift.yaml, Thrown
protocol TypedSubscriber: QuerySubscriber {
  func onError(_ error: ClientError)
  /// docs/spec/runtime/swift.yaml, Decoded
  func decoded(node: Node) -> () -> Void
}

/// docs/spec/runtime/swift.yaml, Followed
private final class Watcher: Follower {
  /// docs/spec/queries/watches.yaml, Unheld
  private enum Hold {
    case none
    case awaited
    case held(Node)
  }

  private let subscriber: QuerySubscriber
  private var hold = Hold.none
  private var spelled = 16

  init(_ subscriber: QuerySubscriber) {
    self.subscriber = subscriber
  }

  func publish(_ publication: Publication, unheld: () -> Void) -> (() -> Void)? {
    let subscriber = self.subscriber
    let was = hold
    hold = .none
    do {
      if publication.edits != nil {
        guard case .held(let held) = was, let node = publication.landing(held) else {
          if case .awaited = was {} else { unheld() }
          hold = .awaited
          return nil
        }
        return deliver(node, publication)
      }
      switch publication.answer {
      case .returned(let value)?:
        if let typed = subscriber as? TypedSubscriber {
          let node = try publication.read(value)
          hold = .held(node)
          return typed.decoded(node: node)
        }
        let (json, node) = try publication.spell(value)
        hold = .held(node)
        spelled = json.utf8.count
        return { subscriber.onUpdate(value: json) }
      case .threw(let failure)?:
        guard failure.data == nil, let typed = subscriber as? TypedSubscriber else {
          let (message, data) = try MobileConvexClient.held(failure)
          return { subscriber.onError(message: message, value: data) }
        }
        let error = MobileConvexClient.serverError(failure)
        return { typed.onError(error) }
      case .failed(let failure)?:
        guard let typed = subscriber as? TypedSubscriber else {
          return { subscriber.onError(message: failure.message, value: nil) }
        }
        let error = MobileConvexClient.serverError(failure)
        return { typed.onError(error) }
      default: return nil
      }
    } catch {
      let failure = MobileConvexClient.failure(error)
      guard let typed = subscriber as? TypedSubscriber else {
        return { subscriber.onError(message: failure.localizedDescription, value: nil) }
      }
      return { typed.onError(failure) }
    }
  }

  private func deliver(_ node: Node, _ publication: Publication) -> () -> Void {
    hold = .held(node)
    if let typed = subscriber as? TypedSubscriber { return typed.decoded(node: node) }
    let json = publication.json(node, capacity: spelled)
    spelled = json.utf8.count
    return { [subscriber] in subscriber.onUpdate(value: json) }
  }
}

/// docs/spec/sync/status.yaml, Hosts
private final class Observed {
  private let subscriber: WebSocketStateSubscriber
  private let connection: ConnectionStateSubscriber?
  private var connected = false
  private var state: ConnectionState?
  private var protocolState = ProtocolState.current
  private var paused: Paused?
  private var failure: ClientError?

  init(_ subscriber: WebSocketStateSubscriber) {
    self.subscriber = subscriber
    connection = subscriber as? ConnectionStateSubscriber
  }

  /// docs/spec/sync/status.yaml, Hosts
  func report(_ status: Wire.Status) {
    if let connection {
      let next = ConnectionState(status)
      if next != state {
        state = next
        connection.onConnectionStateChange(state: next)
      }
      let protocolNext: ProtocolState =
        switch status.upgrade {
        case .current: .current
        case .update: .update
        case .deploy: .deploy
        case .rebuild: .rebuild
        }
      if protocolNext != protocolState {
        protocolState = protocolNext
        connection.onProtocolChange(state: protocolNext)
      }
      let pausedNext: Paused? =
        switch status.paused {
        case .token: .token
        case .identity: .identity
        case nil: nil
        }
      if pausedNext != paused {
        paused = pausedNext
        connection.onPausedChange(pausedNext)
      }
      let failureNext = status.ended.map(MobileConvexClient.internalError)
      if failureNext != failure {
        failure = failureNext
        connection.onFailureChange(failure: failureNext)
      }
    }
    if status.isWebSocketConnected != connected {
      connected = status.isWebSocketConnected
      subscriber.onStateChange(state: connected ? .connected : .connecting)
    }
  }
}

extension ConnectionState {
  /// docs/spec/runtime/swift.yaml, Connection
  init(_ status: Wire.Status) {
    self.init(
      hasInflightRequests: status.hasInflightRequests,
      isWebSocketConnected: status.isWebSocketConnected,
      timeOfOldestInflightRequest: status.timeOfOldestInflightRequest.map {
        Date(timeIntervalSince1970: $0 / 1000)
      },
      hasEverConnected: status.hasEverConnected,
      connectionCount: Int(status.connectionCount),
      connectionRetries: Int(status.connectionRetries),
      inflightMutations: Int(status.inflightMutations),
      inflightActions: Int(status.inflightActions))
  }
}
