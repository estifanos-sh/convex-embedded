// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-swift/blob/main/Sources/ConvexMobile/ConvexMobile.swift:
// the module is ConvexEmbedded, the client takes an EmbeddedStore and runs over the device's core,
// and it gains flush, clear, close, the watch streams, the peers stream and optimistic updates. See NOTICE.

import Combine
import Foundation

/// docs/spec/runtime/swift.yaml, Shape, Routed, Started
// docs/spec/runtime/swift.yaml, Authed
public class ConvexClient: @unchecked Sendable {
  let opening: Opener
  /// docs/spec/fields/base.yaml, Device
  let taken: Taken
  fileprivate let webSocketStateAdapter: WebSocketStateAdapter

  /// docs/spec/runtime/swift.yaml, Shape, Routed, Located
  public init(deploymentUrl: String, store: EmbeddedStore = .default, exporter: (any SpanExporter)? = nil) {
    let adapter = WebSocketStateAdapter()
    let taken = Taken()
    webSocketStateAdapter = adapter
    self.taken = taken
    opening = Opener(
      deployment: deploymentUrl.isEmpty
        ? nil : Deployment(url: deploymentUrl, clientId: "swift-\(convexMobileVersion)"),
      subscriber: adapter, store: store, taken: taken, exporter: exporter)
  }

  /// docs/spec/runtime/swift.yaml, Published, Thrown
  public func subscribe<T: Decodable>(
    to name: String, with args: [String: ConvexEncodable?]? = nil, yielding output: T.Type? = nil
  ) -> AnyPublisher<T, ClientError> {
    Updates<T>(client: self, name: name, args: args).eraseToAnyPublisher()
  }

  /// docs/spec/runtime/swift.yaml, Routed, Thrown
  nonisolated(nonsending) public func mutation<T: Decodable>(
    _ name: String, with args: [String: ConvexEncodable?]? = nil
  )
    async throws -> T
  {
    try await run(.mutation, name, Self.encoded(args)).decode(T.self)
  }

  /// docs/spec/runtime/swift.yaml, Routed, Thrown
  nonisolated(nonsending) public func mutation(_ name: String, with args: [String: ConvexEncodable?]? = nil)
    async throws
  {
    let _: String? = try await mutation(name, with: args)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain; docs/spec/runtime/swift.yaml, Optimistic
  @MainActor
  public func mutation<T: Decodable>(
    _ name: String, with args: [String: ConvexEncodable?]? = nil,
    optimisticUpdate: @escaping @MainActor (OptimisticLocalStore) -> Void
  ) async throws -> T {
    let encoded = try Self.encoded(args)
    let update = Optimism.Update(optimisticUpdate)
    apply(update)
    return try await run(.mutation, name, encoded, laid: update).decode(T.self)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain; docs/spec/runtime/swift.yaml, Optimistic
  @MainActor
  public func mutation(
    _ name: String, with args: [String: ConvexEncodable?]? = nil,
    optimisticUpdate: @escaping @MainActor (OptimisticLocalStore) -> Void
  ) async throws {
    let _: String? = try await mutation(name, with: args, optimisticUpdate: optimisticUpdate)
  }

  /// docs/spec/runtime/swift.yaml, Routed, Thrown
  nonisolated(nonsending) public func action<T: Decodable>(
    _ name: String, with args: [String: ConvexEncodable?]? = nil
  )
    async throws -> T
  {
    try await run(.action, name, Self.encoded(args)).decode(T.self)
  }

  /// docs/spec/runtime/swift.yaml, Routed, Thrown
  nonisolated(nonsending) public func action(_ name: String, with args: [String: ConvexEncodable?]? = nil)
    async throws
  {
    let _: String? = try await action(name, with: args)
  }

  /// docs/spec/runtime/swift.yaml, Shape
  static func encoded(_ args: [String: ConvexEncodable?]?) throws -> [String: String] {
    try args?.mapValues { try $0?.convexEncode() ?? "null" } ?? [:]
  }

  /// docs/spec/runtime/swift.yaml, Flushed, Started
  public func flush() async throws {
    try await hosted { try await $0.flush() }
  }

  /// docs/spec/runtime/swift.yaml, Cleared, Started
  public func clear() async throws {
    try await hosted { try await $0.clear() }
  }

  /// docs/spec/runtime/swift.yaml, Uploaded
  public func upload(_ data: Data, to url: String, contentType: String) async throws -> String {
    try await hosted { try await $0.upload(data, to: url, contentType: contentType) }
  }

  /// docs/spec/runtime/swift.yaml, Closed
  public func close() async throws {
    do {
      try await opening.close()
    } catch {
      throw Self.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Connection
  public func watchWebSocketState() -> AnyPublisher<WebSocketState, Never> {
    return webSocketStateAdapter.newPublisher()
  }

  /// docs/spec/sync/status.yaml, Hosts; docs/spec/runtime/swift.yaml, Connection
  public func watchConnectionState() -> AnyPublisher<ConnectionState, Never> {
    return webSocketStateAdapter.connection.eraseToAnyPublisher()
  }

  /// docs/spec/sync/status.yaml, Protocol; docs/spec/runtime/swift.yaml, Connection
  public func watchProtocol() -> AnyPublisher<ProtocolState, Never> {
    return webSocketStateAdapter.protocolState.eraseToAnyPublisher()
  }

  /// docs/spec/sync/status.yaml, Paused
  public func watchPaused() -> AnyPublisher<Paused?, Never> {
    return webSocketStateAdapter.paused.eraseToAnyPublisher()
  }

  /// docs/spec/sync/status.yaml, Failed; docs/spec/runtime/swift.yaml, Connection
  public func watchFailure() -> AnyPublisher<ClientError?, Never> {
    return webSocketStateAdapter.failure.eraseToAnyPublisher()
  }

  /// docs/spec/runtime/client.yaml, Persisted; docs/spec/patterns.yaml, Readable;
  /// docs/spec/sync/status.yaml, Hosts
  public func watchLocalState() -> AnyPublisher<LocalState, Never> {
    return webSocketStateAdapter.local.eraseToAnyPublisher()
  }

  /// docs/spec/sync/peers.yaml, Observed; docs/spec/runtime/swift.yaml, Rooms
  public func watchPeers() -> AnyPublisher<PeersState, Never> {
    return peers()
  }

  /// docs/spec/runtime/swift.yaml, Handed
  public func watchTransitions() -> AnyPublisher<Void, Never> {
    return taken.transitions.eraseToAnyPublisher()
  }
}

/// docs/spec/runtime/swift.yaml, Shape
public enum AuthState<T> {
  /// docs/spec/runtime/swift.yaml, Shape
  case authenticated(T)
  case unauthenticated
  case loading
}

/// docs/spec/runtime/swift.yaml, Shape
public protocol AuthProvider<T>: Sendable {
  associatedtype T: Sendable

  /// docs/spec/runtime/swift.yaml, Shape
  func login(onIdToken: @Sendable @escaping (String?) -> Void) async throws -> T

  /// docs/spec/runtime/swift.yaml, Shape
  func logout() async throws

  /// docs/spec/runtime/swift.yaml, Shape
  func loginFromCache(onIdToken: @Sendable @escaping (String?) -> Void)
    async throws -> T

  /// docs/spec/runtime/swift.yaml, Shape
  func extractIdToken(from authResult: T) -> String
}

/// docs/spec/runtime/swift.yaml, Authed
private final class AuthTokenProviderBridge: AuthTokenProvider, @unchecked Sendable {
  let token: String?
  let getValidToken: () async throws -> String?

  init(token: String?, getValidToken: @escaping () async throws -> String?) {
    self.token = token
    self.getValidToken = getValidToken
  }

  func fetchToken(forceRefresh: Bool) async throws -> String? {
    guard forceRefresh, let fresh = try? await getValidToken() else { return token }
    return fresh
  }
}

/// docs/spec/runtime/swift.yaml, Authed
private final class AuthSession<T>: @unchecked Sendable {
  final class Login: Sendable {}

  private enum Settled {
    case signedOut
    case signedIn(Login, AuthTokenProviderBridge, T)
  }

  /// docs/spec/sync/auth/switch.yaml, InPlace
  private enum Auth {
    case settled(Settled)
    case asked(Login, previous: Settled)

    var previous: Settled {
      switch self {
      case .settled(let settled), .asked(_, let settled): return settled
      }
    }

    var shown: AuthState<T> {
      switch self {
      case .settled(.signedOut): return .unauthenticated
      case .asked: return .loading
      case .settled(.signedIn(_, _, let data)): return .authenticated(data)
      }
    }

    func moved(from now: Auth) -> Bool {
      switch (self, now) {
      case (.settled(.signedOut), .settled(.signedOut)), (.asked, .asked): return false
      case (.settled(.signedIn(let next, _, _)), .settled(.signedIn(let was, _, _))): return next !== was
      default: return true
      }
    }
  }

  private typealias Operation = @Sendable (Auth) async -> (Auth, @Sendable () -> Void)

  private let operations: AsyncStream<Operation>.Continuation
  private let authPublisher = CurrentValueSubject<AuthState<T>, Never>(AuthState.unauthenticated)

  /// docs/spec/runtime/swift.yaml, Authed
  let authState: AnyPublisher<AuthState<T>, Never>

  init() {
    let (stream, operations) = AsyncStream.makeStream(of: Operation.self)
    self.operations = operations
    self.authState = authPublisher.eraseToAnyPublisher()
    Task { [authPublisher] in
      var auth = Auth.settled(.signedOut)
      for await operation in stream {
        let (next, after) = await operation(auth)
        if next.moved(from: auth) { authPublisher.send(next.shown) }
        auth = next
        after()
      }
    }
  }

  deinit {
    operations.finish()
  }

  func beginLogin(_ login: Login) {
    operations.yield { now in (.asked(login, previous: now.previous), {}) }
  }

  func loginFailed(_ login: Login, on opening: Opener) async {
    try? await perform { now in
      guard case .asked(let asked, let previous) = now, asked === login else { return (now, .success(())) }
      if case .signedIn = previous {
        do {
          try await opening.authorize(nil)
        } catch {
          Host.fault("auth.clear", error)
        }
      }
      return (.settled(.signedOut), .success(()))
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  func install(
    _ bridge: AuthTokenProviderBridge, authData: T, for login: Login, on opening: Opener
  ) async throws {
    try await perform { now in
      guard case .asked(let asked, let previous) = now, asked === login else { return (now, .failure(CancellationError())) }
      do {
        try await opening.authorize(bridge)
        return (.settled(.signedIn(login, bridge, authData)), .success(()))
      } catch {
        return (.settled(previous), .failure(error))
      }
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  func clear(on opening: Opener) async throws {
    try await perform { now in
      do {
        try await opening.authorize(nil)
        return (.settled(.signedOut), .success(()))
      } catch {
        return (now, .failure(error))
      }
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  func pushToken(_ token: String?, on opening: Opener) {
    operations.yield { now in
      do {
        if let token {
          guard case .settled(.signedIn(let login, let current, let data)) = now else { return (now, {}) }
          let next = AuthTokenProviderBridge(token: token, getValidToken: current.getValidToken)
          try await opening.authorize(next)
          return (.settled(.signedIn(login, next, data)), {})
        }
        try await opening.authorize(nil)
      } catch {
        Host.fault("auth.token", error)
      }
      return (.settled(.signedOut), {})
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  private func perform(_ body: @escaping @Sendable (Auth) async -> (Auth, Result<Void, Error>)) async throws {
    try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
      let result = operations.yield { now in
        let (next, outcome) = await body(now)
        return (next, { continuation.resume(with: outcome) })
      }
      if case .terminated = result {
        continuation.resume(throwing: CancellationError())
      }
    }
  }
}

/// docs/spec/runtime/swift.yaml, Shape
// docs/spec/runtime/swift.yaml, Authed
public class ConvexClientWithAuth<T: Sendable>: ConvexClient, @unchecked Sendable {
  private let authProvider: any AuthProvider<T>
  private let authSession = AuthSession<T>()
  private let refresh = Refresh<T>()

  /// docs/spec/runtime/swift.yaml, Shape
  public let authState: AnyPublisher<AuthState<T>, Never>

  /// docs/spec/runtime/swift.yaml, Shape, Authed, Located
  public init(
    deploymentUrl: String, authProvider: any AuthProvider<T>, store: EmbeddedStore = .default,
    exporter: (any SpanExporter)? = nil
  ) {
    self.authProvider = authProvider
    self.authState = authSession.authState
    super.init(deploymentUrl: deploymentUrl, store: store, exporter: exporter)
  }

  /// docs/spec/runtime/swift.yaml, Shape
  public func login() async -> Result<T, Error> {
    await login(strategy: authProvider.login)
  }

  /// docs/spec/runtime/swift.yaml, Shape
  public func loginFromCache() async -> Result<T, Error> {
    await login(strategy: { [authProvider, refresh] onIdToken in
      try await refresh.run { try await authProvider.loginFromCache(onIdToken: onIdToken) }
    })
  }

  /// docs/spec/runtime/swift.yaml, Shape
  public func logout() async {
    do {
      try await authProvider.logout()
      try await authSession.clear(on: opening)
    } catch {
      Host.fault("auth.logout", error)
    }
  }

  private func login(strategy: LoginStrategy) async -> Result<T, Error> {
    let login = AuthSession<T>.Login()
    authSession.beginLogin(login)
    let idTokenHandler = onIdTokenHandler()
    let authData: T
    do {
      authData = try await strategy(idTokenHandler)
    } catch {
      Host.fault("auth.login", error)
      await authSession.loginFailed(login, on: opening)
      return Result.failure(error)
    }
    let token = authProvider.extractIdToken(from: authData)
    let bridge = AuthTokenProviderBridge(
      token: token,
      getValidToken: {
        [authProvider, refresh, idTokenHandler] in
        let refreshData = try await refresh.run {
          try await authProvider.loginFromCache(onIdToken: idTokenHandler)
        }
        return authProvider.extractIdToken(from: refreshData)
      }
    )
    do {
      try await authSession.install(bridge, authData: authData, for: login, on: opening)
      return Result.success(authData)
    } catch {
      Host.fault("auth.install", error)
      return Result.failure(error)
    }
  }

  /// docs/spec/runtime/swift.yaml, Authed
  private func onIdTokenHandler() -> @Sendable (String?) -> Void {
    // docs/spec/runtime/swift.yaml, Authed
    { [opening, weak authSession] token in
      authSession?.pushToken(token, on: opening)
    }
  }

  private typealias LoginStrategy = (@Sendable @escaping (String?) -> Void) async throws -> T
}

/// docs/spec/runtime/swift.yaml, Authed
private final class Refresh<T: Sendable>: @unchecked Sendable {
  private let lock = NSLock()
  private var flight: Task<T, Error>?

  func run(_ body: @Sendable @escaping () async throws -> T) async throws -> T {
    let task = lock.withLock {
      if let flight { return flight }
      let task = Task { try await body() }
      flight = task
      return task
    }
    defer { lock.withLock { if flight == task { flight = nil } } }
    return try await task.value
  }
}

private struct Updates<T: Decodable>: Publisher {
  typealias Output = T
  typealias Failure = ClientError

  let client: ConvexClient
  let name: String
  let args: [String: ConvexEncodable?]?

  /// docs/spec/runtime/swift.yaml, Published, Closed
  func receive<S: Subscriber>(subscriber: S) where S.Input == T, S.Failure == ClientError {
    let (client, name, args) = (client, name, args)
    let lifetime = client.taken.lifetime
    let optimism = client.optimism
    let query = (try? QueryArgs(args)).map { (Optimism.Key(name, $0), $0) }
    let subscription = lifetime.admit(query) { id in
      Subscribed(subscriber, id: id, lifetime: lifetime, optimism: optimism, key: query?.0)
    }
    subscriber.receive(subscription: subscription)
    Task {
      do {
        subscription.hold(
          try await client.subscribe(name: name, args: ConvexClient.encoded(args), subscriber: subscription))
      } catch {
        let failure = error as? ClientError ?? ClientError.InternalError(msg: error.localizedDescription)
        client.taken.fail { subscription.finish(failure) }
      }
    }
  }
}

/// docs/spec/runtime/swift.yaml, Published, Closed
final class Subscribed<S: Subscriber>: Subscription, TypedSubscriber, Member, @unchecked Sendable
where S.Input: Decodable, S.Failure == ClientError {
  /// docs/spec/runtime/swift.yaml, Published, Closed
  private enum Opened {
    case asked
    case held(SubscriptionHandle)
  }

  /// docs/spec/queries/watches.yaml, Transition
  private enum Flow {
    case due(Subscribers.Demand)
    case owed(S.Input, Subscribers.Demand)
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  private final class Live {
    let subscriber: S
    var opened = Opened.asked
    var flow = Flow.due(.none)
    /// docs/spec/mutations/optimistic.yaml, Plain
    var last: S.Input?

    init(_ subscriber: S) {
      self.subscriber = subscriber
    }
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  private enum Watch {
    case live(Live)
    case gone
  }

  private let id: UInt64
  /// docs/spec/runtime/swift.yaml, Published, Closed
  private let lifetime: Lifetime
  private var watch: Watch
  /// docs/spec/mutations/optimistic.yaml, Plain
  private let optimism: Optimism
  private let key: Optimism.Key?

  init(_ subscriber: S, id: UInt64, lifetime: Lifetime, optimism: Optimism, key: Optimism.Key?) {
    self.watch = .live(Live(subscriber))
    self.id = id
    self.lifetime = lifetime
    self.optimism = optimism
    self.key = key
  }

  private var live: Live? {
    guard case .live(let live) = watch else { return nil }
    return live
  }

  func request(_ more: Subscribers.Demand) {
    guard more > 0 else { return }
    let owed = lifetime.locked { () -> Bool in
      guard let live else { return false }
      switch live.flow {
      case .due(let demand):
        live.flow = .due(demand + more)
        return false
      case .owed(let value, let demand):
        live.flow = .owed(value, demand + more)
        return demand == .none
      }
    }
    if owed { DispatchQueue.main.async { self.release() } }
  }

  /// docs/spec/queries/watches.yaml, Transition
  private func release() {
    let owed = lifetime.marked(id) { () -> (S.Input, S)? in
      guard let live, case .owed(let value, let demand) = live.flow, demand > 0 else { return nil }
      live.flow = .due(demand - 1)
      return (value, live.subscriber)
    }
    if let (value, current) = owed.flatMap({ $0 }) { deliver(value, to: current) }
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  private func dropped() -> Live? {
    defer { watch = .gone }
    return live
  }

  func cancel() {
    if case .held(let handle)? = lifetime.taken(id, dropped).flatMap({ $0 })?.opened { handle.cancel() }
  }

  /// docs/spec/runtime/swift.yaml, Closed
  func stop() {
    if case .held(let handle)? = lifetime.locked(dropped)?.opened { handle.cancel() }
  }

  func hold(_ opened: SubscriptionHandle) {
    let held = lifetime.marked(id) { () -> Bool in
      guard let live, case .asked = live.opened else { return false }
      live.opened = .held(opened)
      return true
    }
    if held != true { opened.cancel() }
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  func finish(_ error: ClientError) -> Bool {
    guard let was = lifetime.taken(id, dropped).flatMap({ $0 }) else { return false }
    was.subscriber.receive(completion: .failure(error))
    if case .held(let handle) = was.opened { handle.cancel() }
    return true
  }

  /// docs/spec/runtime/swift.yaml, Published, Closed
  private func send(_ value: S.Input) -> Bool {
    let marked = lifetime.marked(id) { () -> (due: S?, displaced: Flow)? in
      guard let live else { return nil }
      let was = live.flow
      switch was {
      case .due(let demand) where demand > 0:
        live.flow = .due(demand - 1)
        return (live.subscriber, was)
      case .due(let demand), .owed(_, let demand):
        live.flow = .owed(value, demand)
        return (nil, was)
      }
    }
    guard let marked = marked.flatMap({ $0 }) else { return false }
    if let current = marked.due { deliver(value, to: current) }
    return true
  }

  private func deliver(_ value: S.Input, to current: S) {
    let more = current.receive(value)
    guard more > 0 else { return }
    request(more)
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  var answered: Bool { lifetime.marked(id) { live?.last != nil } ?? false }

  /// docs/spec/mutations/optimistic.yaml, Plain
  func show(_ laid: Data) -> Bool {
    guard let output = try? JSONDecoder().decode(S.Input.self, from: laid) else { return false }
    return send(output)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  func restore() -> Bool {
    guard let last = lifetime.marked(id, { live?.last }).flatMap({ $0 }) else { return false }
    return send(last)
  }

  func onError(_ error: ClientError) -> Bool {
    finish(error)
  }

  func decoded(node: Node) -> () -> Bool {
    decoded(.node(node)) { try node.decode(S.Input.self) }
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  private func decoded(_ raw: Optimism.Raw, _ decode: () throws -> S.Input) -> () -> Bool {
    do {
      let output = try decode()
      guard let key else { return { self.send(output) } }
      return {
        MainActor.assumeIsolated {
          let answered = self.lifetime.marked(self.id) { () -> (held: Bool, displaced: S.Input?) in
            guard let live = self.live else { return (false, nil) }
            defer { live.last = output }
            return (true, live.last)
          }
          guard answered?.held == true else { return false }
          return self.optimism.arrived(key, raw) { self.send(output) }
        }
      }
    } catch {
      let failure = ClientError.InternalError(msg: error.localizedDescription)
      return { self.finish(failure) }
    }
  }
}

private class WebSocketStateAdapter: ConnectionStateSubscriber {
  private let subject = PassthroughSubject<WebSocketState, Never>()
  let connection = CurrentValueSubject<ConnectionState, Never>(
    ConnectionState(
      hasInflightRequests: false, isWebSocketConnected: false, timeOfOldestInflightRequest: nil,
      hasEverConnected: false, connectionCount: 0, connectionRetries: 0, inflightMutations: 0,
      inflightActions: 0))
  let protocolState = CurrentValueSubject<ProtocolState, Never>(.current)
  let paused = CurrentValueSubject<Paused?, Never>(nil)
  let failure = CurrentValueSubject<ClientError?, Never>(nil)
  let local = CurrentValueSubject<LocalState, Never>(.idle)

  init() { }

  func onStateChange(state: WebSocketState) {
    subject.send(state)
    let connected = state == .connected
    let held = connection.value
    guard held.isWebSocketConnected != connected else { return }
    connection.send(
      ConnectionState(
        hasInflightRequests: held.hasInflightRequests, isWebSocketConnected: connected,
        timeOfOldestInflightRequest: held.timeOfOldestInflightRequest,
        hasEverConnected: held.hasEverConnected || connected,
        connectionCount: held.connectionCount + (connected ? 1 : 0),
        connectionRetries: held.connectionRetries,
        inflightMutations: held.inflightMutations, inflightActions: held.inflightActions))
  }

  func onConnectionStateChange(state: ConnectionState) {
    connection.send(state)
  }

  func onProtocolChange(state: ProtocolState) {
    protocolState.send(state)
  }

  func onPausedChange(_ paused: Paused?) {
    if self.paused.value != paused { self.paused.send(paused) }
  }

  func onFailureChange(failure: ClientError?) {
    self.failure.send(failure)
  }

  func onLocalChange(state: LocalState) {
    local.send(state)
  }
  
  func newPublisher() -> AnyPublisher<WebSocketState, Never> {
    return subject.eraseToAnyPublisher()
  }
}
