import Combine
import Foundation

/// The client ``ConvexClient`` marshals to, over this device's store: queries, mutations and
/// actions run in the core on the device against its durable store, and replicate with the
/// deployment `deploymentUrl` names. An empty `deploymentUrl` is a device with no deployment, which
/// runs only its device-only functions.
///
/// The store opens on the first call, as the deployment's client connects on its first.
public final class MobileConvexClient: MobileConvexClientProtocol, @unchecked Sendable {
  private let opening: Opener
  /// The landing this client was last handed, which its mutations name
  /// (docs/spec/fields/base.yaml, Device).
  private let handed = Handed()

  /// A client of the store `store` names, replicating with `deploymentUrl`.
  ///
  /// - Parameters:
  ///   - clientId: The `Convex-Client` header the replication socket sends.
  ///   - webSocketStateSubscriber: Told of each change of the replication socket's state, from the
  ///     first call on.
  public init(
    deploymentUrl: String, clientId: String, webSocketStateSubscriber: WebSocketStateSubscriber?,
    store: EmbeddedStore = .default, exporter: (any SpanExporter)? = nil
  ) {
    opening = Opener(
      deployment: deploymentUrl.isEmpty ? nil : Deployment(url: deploymentUrl, clientId: clientId),
      subscriber: webSocketStateSubscriber, store: store, handed: handed, exporter: exporter)
  }

  /// Runs the query `name` once, on the device or the deployment where it is placed.
  public func query(name: String, args: [String: String]) async throws -> String {
    try await run(.query, name, args).json(capacity: 256)
  }

  /// Runs the mutation `name`: a replicated or device-only one answers once committed to the
  /// store's file, online or offline; a plain Convex one once the deployment answers.
  public func mutation(name: String, args: [String: String]) async throws -> String {
    try await run(.mutation, name, args).json(capacity: 256)
  }

  /// Runs the action `name`: a device-only one on the device, a Convex one on the deployment, once,
  /// failing `EMBEDDED_OFFLINE` when it cannot be reached.
  public func action(name: String, args: [String: String]) async throws -> String {
    try await run(.action, name, args).json(capacity: 256)
  }

  /// Holds the query `name` for `subscriber`: online, its first result is the deployment's copy, and
  /// nothing is delivered until it lands; offline, results come from the store.
  public func subscribe(name: String, args: [String: String], subscriber: QuerySubscriber)
    async throws -> SubscriptionHandle
  {
    let device = try await opening.device()
    let encoded = try Self.encode(args)
    do {
      return try await device.on {
        let watch = try device.watch(Watcher(subscriber)) {
          .watch(
            watch: $0, provider: device.provider,
            request: device.request(.query, name, encoded, landed: nil),
            hosted: device.deployment != nil)
        }
        return SubscriptionHandle { device.run { device.unwatch(watch) } }
      }
    } catch {
      throw Self.failure(error)
    }
  }

  /// Authenticates every call made after it with `token`, or as no one when it is nil; the device
  /// keeps each identity's rows and writes apart.
  public func setAuth(token: String?) async throws {
    try await install(token.map { held in { _ in held } })
  }

  /// Authenticates every call made after it with the tokens `provider` fetches, asked again with
  /// `forceRefresh` when the deployment needs a fresh one, or as no one when it is nil.
  public func setAuthCallback(provider: AuthTokenProvider?) async throws {
    try await install(provider.map { held in { refresh in try await held.fetchToken(forceRefresh: refresh) } })
  }

  /// Returns once every write committed before it is durable on the device, surviving a power cut.
  public func flush() async throws {
    let device = try await opening.device()
    do {
      try await device.flush()
    } catch {
      throw Self.failure(error)
    }
  }

  /// Drops the stored rows of the signed-in user, or of the signed-out partition when no one is
  /// signed in: their tables, field copies and ids. Writes not yet sent stay in the outbox and sync
  /// when the deployment is reachable; nothing is lost. Other users' partitions are untouched.
  public func clear() async throws {
    let device = try await opening.device()
    do {
      try await device.clear()
    } catch {
      throw Self.failure(error)
    }
  }

  /// Closes the store once every write is durable and ends replication; the store settles every
  /// call in flight as it closes, and a later call fails `EMBEDDED_CLOSED`.
  public func close() async throws {
    do {
      try await opening.close()
    } catch {
      throw Self.failure(error)
    }
  }

  /// Opens one handle of the store's session, or closes one, returned once the core took it with
  /// the device the store runs on (docs/spec/sync/peers.yaml, Members).
  func share(_ open: Bool) async throws -> Host {
    let device = try await opening.device()
    do {
      _ = try await device.ask { .session(call: $0, open: open) }
    } catch {
      throw Self.failure(error)
    }
    return device
  }

  /// The rooms of the core's `peers` report, each one it sends while subscribed: the core walks
  /// the report only while a subscriber observes it (docs/spec/sync/peers.yaml, Observed).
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

  /// The tree of what the call `name` returned, which ``ConvexClient`` decodes as it decodes a
  /// subscription's, with no JSON written or parsed between.
  func run(_ kind: Wire.CallKind, _ name: String, _ args: [String: String]) async throws -> Node {
    let landed = kind == .mutation ? handed.make() : nil
    let device: Host
    let request: Wire.CallRequest
    do {
      device = try await opening.device()
      request = device.request(kind, name, try Self.encode(args), landed: landed)
    } catch {
      if kind == .mutation { handed.unmake() }
      throw error
    }
    do {
      return try Self.value(try await device.ask { .call(call: $0, request: request) })
    } catch {
      throw Self.failure(error)
    }
  }

  /// The arguments' value encoding: one object of the JSON text of each, read by the core.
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

  /// The Convex JSON of the value `encoded` encodes, as `storage::json::write` spells it.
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

  /// What a handler threw: a `ConvexError` with its data, or a typed error with its message.
  fileprivate static func thrown(_ failure: Wire.Failure) throws -> ClientError {
    guard let data = failure.data else {
      if let code = failure.code { return coded(code, failure.message, failure.refusal) }
      return .ServerError(msg: failure.message)
    }
    let node = try Node.read(data.encoded)
    return .ConvexError(data: json(node, data.encoded))
  }

  /// The message and data a subscriber's `onError` takes for what a handler threw.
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

  /// What a subscriber hears for a watch's failed answer: Convex's server error, or a typed error
  /// with its code and refusal.
  fileprivate static func serverError(_ failure: Wire.Failure) -> ClientError {
    failure.code.map { coded($0, failure.message, failure.refusal) } ?? .ServerError(msg: failure.message)
  }

  fileprivate static func internalError(_ failure: Wire.Failure) -> ClientError {
    failure.code.map { coded($0, failure.message, failure.refusal) } ?? .InternalError(msg: failure.message)
  }

  fileprivate static func failure(_ error: Error) -> ClientError {
    switch error {
    case let error as ClientError: return error
    case let error as Wire.Refused: return internalError(error.failure)
    case let error as Wire.Malformed: return coded("EMBEDDED_INVALID_ARGUMENT", error.message)
    default: return .InternalError(msg: error.localizedDescription)
    }
  }
}

/// The client's device, opened once by its first call and let go of by `close`.
private actor Opener {
  private let deployment: Deployment?
  private let subscriber: WebSocketStateSubscriber?
  private let store: EmbeddedStore
  private let handed: Handed
  private let exporter: (any SpanExporter)?
  private var phase = Phase.idle

  /// Where the client's device stands, on this actor: not opened yet, its open asked, open, or
  /// fenced by the close that `done` ends, which every later close awaits
  /// (docs/spec/storage/close.md, Settled).
  private enum Phase {
    case idle
    case asked(Task<Host, Error>)
    case open(Host)
    case fenced(Task<Void, Error>)
  }

  init(
    deployment: Deployment?, subscriber: WebSocketStateSubscriber?, store: EmbeddedStore,
    handed: Handed, exporter: (any SpanExporter)?
  ) {
    self.deployment = deployment
    self.subscriber = subscriber
    self.store = store
    self.handed = handed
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
    let (deployment, subscriber, store, handed, exporter) = (deployment, subscriber, store, handed, exporter)
    let opening = Task {
      let device: Host
      do {
        device = try await Host.open(store: store, deployment: deployment, handed: handed, exporter: exporter)
      } catch {
        throw MobileConvexClient.failure(error)
      }
      if let subscriber {
        var connected = false
        var state: ConnectionState?
        var protocolState = ProtocolState.current
        var failure: ClientError?
        let connection = subscriber as? ConnectionStateSubscriber
        device.run {
          device.onStatus = { status in
            if let connection {
              let next = ConnectionState(status)
              if next != state {
                state = next
                connection.onConnectionStateChange(state: next)
              }
              let protocolNext: ProtocolState = status.mismatched ? .mismatched : .current
              if protocolNext != protocolState {
                protocolState = protocolNext
                connection.onProtocolChange(state: protocolNext)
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

  /// Closes the device once, whether it is open or its open is still asked; a second close awaits
  /// the first and answers as it did.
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

/// A subscriber that hears a typed failure whole, rather than as the message and data
/// `QuerySubscriber.onError` takes, which drop its code.
protocol TypedSubscriber: QuerySubscriber {
  func onError(_ error: ClientError)
  /// Decodes `node` now, off the main thread, reusing what its held parts decoded to, and answers
  /// what sends it.
  func decoded(node: Node) -> () -> Void
}

/// A subscription's handler: a typed subscriber decodes the tree, any other reads Convex JSON.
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

extension ConnectionState {
  /// The core's report, less what Convex's `ConnectionState` does not carry.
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
