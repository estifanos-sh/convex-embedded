import Combine
import Foundation

extension ConvexClient {
  /// docs/spec/errors/codes.yaml, Bridged
  func hosted<T>(_ work: (Host) async throws -> T) async throws -> T {
    let device = try await opening.device()
    do {
      return try await work(device)
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Published
  func subscribe(name: String, args: [String: String], subscriber: TypedSubscriber) async throws
    -> SubscriptionHandle
  {
    let encoded = try Self.encode(args)
    return try await hosted { device in
      try await device.on {
        let watch = try device.watch(Watcher(subscriber)) {
          .watch(
            watch: $0, provider: device.provider ?? 0,
            request: device.request(.query, name, encoded, landed: nil),
            hosted: device.deployment != nil)
        }
        return SubscriptionHandle { device.run { device.unwatch(watch) } }
      }
    }
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  var optimism: Optimism { taken.optimism }

  /// docs/spec/mutations/optimistic.yaml, Plain
  @MainActor
  func apply(_ update: Optimism.Update) {
    taken.laid(optimism.apply(update))
  }

  /// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
  func peers() -> AnyPublisher<PeersState, Never> {
    let opening = opening
    return Deferred {
      Future<Host?, Never> { promise in
        Task { promise(.success(try? await opening.device())) }
      }
    }
    .flatMap { device -> AnyPublisher<PeersState, Never> in
      guard let device else { return Empty().eraseToAnyPublisher() }
      return device.peers
        .compactMap { $0 }
        .handleEvents(
          receiveSubscription: { _ in device.report(true) },
          receiveCancel: { device.report(false) })
        .eraseToAnyPublisher()
    }
    .eraseToAnyPublisher()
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
    do {
      var text = "{"
      for (name, json) in args {
        if text.utf8.count > 1 { text += "," }
        text += try String(decoding: JSONEncoder().encode(name), as: UTF8.self) + ":" + json
      }
      return try Core.value(json: text + "}")
    } catch {
      throw failure(error)
    }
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
    let kept = try failure.data.map { data in
      try Node.read(data.encoded).json(capacity: data.encoded.count + data.encoded.count / 2)
    }
    if let code = failure.code { return coded(code, failure.message, failure.refusal, kept: kept) }
    guard let kept else { return .ServerError(msg: failure.message) }
    return .ConvexError(data: kept)
  }

  /// docs/spec/errors/codes.yaml, Typed; docs/spec/runtime/swift.yaml, Thrown
  static func coded(_ code: String, _ message: String, _ refusal: String? = nil, kept: String? = nil) -> ClientError {
    var fields = ["code": code, "message": message]
    if let refusal { fields["refusal"] = refusal }
    let text = (try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys]))
      .flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
    guard let kept else { return .ConvexError(data: text) }
    return .ConvexError(data: String(text.dropLast()) + ",\"data\":" + kept + "}")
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
  static func failure(_ error: Error) -> ClientError {
    switch error {
    case let error as ClientError: return error
    case let error as Wire.Refused: return internalError(error.failure)
    case let error as Wire.Malformed: return coded("EMBEDDED_INVALID_ARGUMENT", error.message)
    case let error as CocoaError where error.isFileError: return coded("EMBEDDED_STORAGE", error.localizedDescription)
    default: return coded("EMBEDDED_INVARIANT", error.localizedDescription)
    }
  }
}

/// docs/spec/runtime/swift.yaml, Started, Closed
actor Opener {
  private let deployment: Deployment?
  private let subscriber: WebSocketStateSubscriber?
  private let store: EmbeddedStore
  private let taken: Taken
  private let exporter: (any SpanExporter)?
  /// docs/spec/runtime/client.yaml, Persisted; docs/spec/patterns.yaml, Readable
  private let local: ConnectionStateSubscriber?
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
    local = subscriber as? ConnectionStateSubscriber
    self.store = store
    self.taken = taken
    self.exporter = exporter
  }

  func device() async throws -> Host {
    switch phase {
    case .fenced:
      throw ConvexClient.coded("EMBEDDED_CLOSED", "method called after shutdown began")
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
        throw ConvexClient.failure(error)
      }
      if let subscriber {
        let observed = Observed(subscriber)
        device.run { device.onStatus = { observed.report($0) } }
      }
      return device
    }
    phase = .asked(opening)
    report(.unopened)
    do {
      let device = try await opening.value
      if case .asked(let asked) = phase, asked == opening {
        phase = .open(device)
        report(.ready(persisted: true))
        let onEnded: (Wire.Refused) -> Void = { [weak self, weak device] refused in
          guard let self, let device else { return }
          let error = ConvexClient.failure(refused)
          Task { await self.ended(device, error) }
        }
        device.run { device.onEnded = onEnded }
      }
      return device
    } catch {
      if case .asked(let asked) = phase, asked == opening {
        phase = .idle
        report(.failed(ConvexClient.failure(error)))
      }
      throw error
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  nonisolated func authorize(_ provider: AuthTokenProvider?) async throws {
    let source: TokenSource? = provider.map { held in { refresh in try await held.fetchToken(forceRefresh: refresh) } }
    let device = try await device()
    do {
      try await device.install(source)
    } catch {
      throw ConvexClient.failure(error)
    }
  }

  /// docs/spec/patterns.yaml, Readable; docs/spec/runtime/swift.yaml, Failed
  private func ended(_ device: Host, _ error: ClientError) {
    guard case .open(let held) = phase, held === device else { return }
    report(.failed(error))
  }

  /// docs/spec/runtime/client.yaml, Persisted; docs/spec/patterns.yaml, Readable
  private func report(_ state: LocalState) {
    local?.onLocalChange(state: state)
  }

  /// docs/spec/runtime/swift.yaml, Closed
  func close() async throws {
    let done: Task<Void, Error>
    switch phase {
    case .fenced(let fenced):
      return try await fenced.value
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
    for member in taken.lifetime.close() { member.stop() }
    report(.closed)
    try await done.value
  }
}

/// docs/spec/runtime/swift.yaml, Thrown
protocol TypedSubscriber: AnyObject {
  func onError(_ error: ClientError) -> Bool
  /// docs/spec/runtime/swift.yaml, Decoded
  func decoded(node: Node) -> () -> Bool
}

/// docs/spec/runtime/swift.yaml, Followed
private final class Watcher: Follower {
  /// docs/spec/queries/watches.yaml, Unheld
  private enum Hold {
    case none
    case awaited
    case held(Node)
  }

  private let subscriber: TypedSubscriber
  private var hold = Hold.none

  init(_ subscriber: TypedSubscriber) {
    self.subscriber = subscriber
  }

  func publish(_ publication: Publication, unheld: () -> Void) -> (() -> Bool)? {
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
        hold = .held(node)
        return subscriber.decoded(node: node)
      }
      switch publication.answer {
      case .returned(let value)?:
        let node = try publication.read(value)
        hold = .held(node)
        return subscriber.decoded(node: node)
      case .threw(let failure)?:
        let error = try ConvexClient.thrown(failure)
        return { subscriber.onError(error) }
      case .failed(let failure)?:
        let error = ConvexClient.serverError(failure)
        return { subscriber.onError(error) }
      case nil, .done?, .fenced?, .canceled?, .committed?, .left?, .provider?, .attached?, .transfer?, .written?:
        return nil
      }
    } catch {
      let failure = ConvexClient.failure(error)
      return { subscriber.onError(failure) }
    }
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
      let failureNext = status.ended.map(ConvexClient.internalError)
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
