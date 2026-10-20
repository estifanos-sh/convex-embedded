import Foundation

/// The client ``ConvexClient`` marshals to, over this device's store: queries, mutations and
/// actions run in the core on the device against its durable store, and replicate with the
/// deployment `deploymentUrl` names. An empty `deploymentUrl` is a device with no deployment, which
/// runs only its device-only functions.
///
/// The store opens on the first call, as the deployment's client connects on its first.
public final class MobileConvexClient: MobileConvexClientProtocol, @unchecked Sendable {
  private let opening: Opening

  public init(
    deploymentUrl: String, clientId: String, webSocketStateSubscriber: WebSocketStateSubscriber?,
    store: EmbeddedStore = .default
  ) {
    opening = Opening(
      deployment: deploymentUrl.isEmpty ? nil : Deployment(url: deploymentUrl, clientId: clientId),
      subscriber: webSocketStateSubscriber, store: store)
  }

  public func query(name: String, args: [String: String]) async throws -> String {
    try await run(.query, name, args)
  }

  public func mutation(name: String, args: [String: String]) async throws -> String {
    try await run(.mutation, name, args)
  }

  public func action(name: String, args: [String: String]) async throws -> String {
    try await run(.action, name, args)
  }

  public func subscribe(name: String, args: [String: String], subscriber: QuerySubscriber)
    async throws -> SubscriptionHandle
  {
    let device = try await opening.device()
    let encoded = try Self.encode(args)
    return try await device.on {
      try Self.callable(device, name, .query)
      let watch = device.watching(Watcher(subscriber))
      device.give(
        .watch(
          watch: watch, provider: device.provider,
          request: device.request(.query, name, encoded), hosted: device.deployment != nil))
      return SubscriptionHandle { device.run { device.unwatch(watch) } }
    }
  }

  public func setAuth(token: String?) async throws {
    try await install(token.map { held in { _ in held } })
  }

  public func setAuthCallback(provider: AuthTokenProvider?) async throws {
    try await install(provider.map { held in { refresh in try await held.fetchToken(forceRefresh: refresh) } })
  }

  public func flush() async throws {
    let device = try await opening.device()
    do {
      try await device.flush()
    } catch {
      throw Self.failure(error)
    }
  }

  public func close() async throws {
    await opening.close()
  }

  private func install(_ source: TokenSource?) async throws {
    let device = try await opening.device()
    device.run { device.install(source) }
  }

  private func run(_ kind: Wire.CallKind, _ name: String, _ args: [String: String]) async throws
    -> String
  {
    let device = try await opening.device()
    let encoded = try Self.encode(args)
    let request = try await device.on {
      try Self.callable(device, name, kind)
      let replicated = kind == .mutation && device.described(name)?.local == false
      return device.request(kind, name, encoded, mutation: replicated ? device.mutationId() : nil)
    }
    do {
      return try Self.value(try await device.ask { .call(call: $0, request: request) })
    } catch {
      throw Self.failure(error)
    }
  }

  /// A call names a function the pack registers, of the kind it is made as, which is public; an
  /// action the pack does not register is the deployment's, which the core runs on its session.
  private static func callable(_ device: Device, _ name: String, _ kind: Wire.CallKind) throws {
    guard let described = device.described(name) else {
      if kind == .action { return }
      throw coded("EMBEDDED_INVALID_ARGUMENT", "not a registered function: \(name)")
    }
    guard described.kind == kind.rawValue else {
      throw coded("EMBEDDED_INVALID_ARGUMENT", "\(name) is not a \(kind.rawValue)")
    }
    if described.internal == true {
      throw coded(
        "EMBEDDED_INVALID_ARGUMENT", "\(name) is internal and cannot be called from the public client.")
    }
  }

  /// The arguments' value encoding: one object of the JSON text of each, read by the core.
  private static func encode(_ args: [String: String]) throws -> [UInt8] {
    var text = "{"
    for (name, json) in args {
      if text.count > 1 { text += "," }
      text += try String(decoding: JSONEncoder().encode(name), as: UTF8.self) + ":" + json
    }
    do {
      return try Core.value(json: text + "}")
    } catch {
      throw failure(error)
    }
  }

  fileprivate static func json(_ encoded: [UInt8]) throws -> String {
    try Core.json(encoded)
  }

  private static func value(_ answer: Wire.CoreAnswer) throws -> String {
    switch answer {
    case .returned(let value): return try json(value)
    case .threw(let failure): throw try thrown(failure)
    case .rejected(let mutationId, let error, let data):
      if let data { throw ClientError.ConvexError(data: try json(data.encoded)) }
      throw coded("EMBEDDED_REJECTED", error ?? "the mutation \(mutationId) was rejected")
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
    return .ConvexError(data: try json(data.encoded))
  }

  /// The message and data a subscriber's `onError` takes for what a handler threw.
  fileprivate static func held(_ failure: Wire.Failure) throws -> (String, String?) {
    guard let data = failure.data else { return (failure.message, nil) }
    let json = try json(data.encoded)
    return ((try? JSONDecoder().decode(String.self, from: Data(json.utf8))) ?? json, json)
  }

  private static func coded(_ code: String, _ message: String, _ refusal: String? = nil) -> ClientError {
    .EmbeddedError(msg: message, code: code, refusal: refusal)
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
private actor Opening {
  private let deployment: Deployment?
  private let subscriber: WebSocketStateSubscriber?
  private let store: EmbeddedStore
  private var opened: Task<Device, Error>?

  init(deployment: Deployment?, subscriber: WebSocketStateSubscriber?, store: EmbeddedStore) {
    self.deployment = deployment
    self.subscriber = subscriber
    self.store = store
  }

  func device() async throws -> Device {
    if let opened { return try await opened.value }
    let (deployment, subscriber, store) = (deployment, subscriber, store)
    let opening = Task {
      let device: Device
      do {
        device = try await Device.open(store: store, deployment: deployment)
      } catch {
        throw MobileConvexClient.failure(error)
      }
      if let subscriber {
        var connected = false
        device.run {
          device.onStatus = { status in
            guard status.isWebSocketConnected != connected else { return }
            connected = status.isWebSocketConnected
            subscriber.onStateChange(state: connected ? .connected : .connecting)
          }
        }
      }
      return device
    }
    opened = opening
    do {
      return try await opening.value
    } catch {
      opened = nil
      throw error
    }
  }

  func close() async {
    guard let opening = opened else { return }
    opened = nil
    guard let device = try? await opening.value else { return }
    await device.close()
  }
}

/// A subscription's handler: each answer the core releases reaches the subscriber as Convex JSON.
private final class Watcher: Watching {
  private let subscriber: QuerySubscriber

  init(_ subscriber: QuerySubscriber) {
    self.subscriber = subscriber
  }

  func publish(_ answer: Wire.CoreAnswer?) {
    do {
      switch answer {
      case .returned(let value)?: subscriber.onUpdate(value: try MobileConvexClient.json(value))
      case .threw(let failure)?:
        let (message, data) = try MobileConvexClient.held(failure)
        subscriber.onError(message: message, value: data)
      case .failed(let failure)?: subscriber.onError(message: failure.message, value: nil)
      default: return
      }
    } catch {
      subscriber.onError(message: MobileConvexClient.failure(error).localizedDescription, value: nil)
    }
  }
}
