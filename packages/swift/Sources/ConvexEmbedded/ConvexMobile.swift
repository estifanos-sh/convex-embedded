// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-swift/blob/main/Sources/ConvexMobile/ConvexMobile.swift:
// the module is ConvexEmbedded, the client takes an EmbeddedStore and runs over the device's core,
// and it gains flush, clear, close, the watch streams, the peers stream and optimistic updates. See NOTICE.

import Combine
import Foundation
import os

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

  /// docs/spec/runtime/client.yaml, Sides, Persisted; docs/spec/sync/status.yaml, Hosts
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
          dump(error)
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
        dump(error)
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
      dump(error)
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
      dump(error)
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
      dump(error)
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

  func receive<S: Subscriber>(subscriber: S) where S.Input == T, S.Failure == ClientError {
    let subscription = Subscribed(
      subscriber, optimism: client.optimism, key: (try? QueryArgs(args)).map { (name, $0) })
    subscriber.receive(subscription: subscription)
    let (client, name, args) = (client, name, args)
    Task {
      do {
        subscription.hold(
          try await client.subscribe(name: name, args: ConvexClient.encoded(args), subscriber: subscription))
      } catch {
        let failure = error as? ClientError ?? ClientError.InternalError(msg: error.localizedDescription)
        DispatchQueue.main.async { subscription.finish(failure) }
      }
    }
  }
}

private final class Subscribed<S: Subscriber>: Subscription, TypedSubscriber, OptimisticSink, @unchecked Sendable
where S.Input: Decodable, S.Failure == ClientError {
  private enum Phase {
    case asked(S)
    case held(S, SubscriptionHandle)
    case ended
  }

  /// docs/spec/queries/watches.yaml, Transition
  private enum Flow {
    case due(Subscribers.Demand)
    case owed(S.Input, Subscribers.Demand)
  }

  private let lock = UnsafeMutablePointer<os_unfair_lock>.allocate(capacity: 1)
  private var phase: Phase
  private var flow = Flow.due(.none)
  /// docs/spec/mutations/optimistic.yaml, Plain
  private let optimism: Optimism
  private let key: Optimism.Key?
  /// docs/spec/mutations/optimistic.yaml, Plain
  private var last: S.Input?

  init(_ subscriber: S, optimism: Optimism, key: (String, QueryArgs)?) {
    self.phase = .asked(subscriber)
    self.optimism = optimism
    self.key = key.map { Optimism.Key($0.0, $0.1) }
    lock.initialize(to: os_unfair_lock())
    guard let key, let held = self.key else { return }
    let args = key.1
    let register = { MainActor.assumeIsolated { optimism.subscribe(held, args, self) } }
    if Thread.isMainThread { register() } else { DispatchQueue.main.async(execute: register) }
  }

  private func unsubscribe() {
    guard let key else { return }
    let optimism = optimism
    let leave = { MainActor.assumeIsolated { optimism.unsubscribe(key, self) } }
    if Thread.isMainThread { leave() } else { DispatchQueue.main.async(execute: leave) }
  }

  deinit {
    lock.deinitialize(count: 1)
    lock.deallocate()
  }

  private var subscriber: S? {
    switch phase {
    case .asked(let subscriber), .held(let subscriber, _): return subscriber
    case .ended: return nil
    }
  }

  func request(_ more: Subscribers.Demand) {
    guard more > 0 else { return }
    os_unfair_lock_lock(lock)
    switch flow {
    case .due(let demand):
      flow = .due(demand + more)
      os_unfair_lock_unlock(lock)
    case .owed(let value, let demand):
      flow = .owed(value, demand + more)
      os_unfair_lock_unlock(lock)
      if demand == .none { DispatchQueue.main.async { self.release() } }
    }
  }

  /// docs/spec/queries/watches.yaml, Transition
  private func release() {
    os_unfair_lock_lock(lock)
    guard let current = subscriber, case .owed(let value, let demand) = flow, demand > 0 else {
      return os_unfair_lock_unlock(lock)
    }
    flow = .due(demand - 1)
    os_unfair_lock_unlock(lock)
    deliver(value, to: current)
  }

  func cancel() {
    os_unfair_lock_lock(lock)
    let was = phase
    phase = .ended
    os_unfair_lock_unlock(lock)
    unsubscribe()
    if case .held(_, let handle) = was { handle.cancel() }
  }

  func hold(_ opened: SubscriptionHandle) {
    os_unfair_lock_lock(lock)
    let was = phase
    if case .asked(let subscriber) = was { phase = .held(subscriber, opened) }
    os_unfair_lock_unlock(lock)
    if case .ended = was { opened.cancel() }
  }

  func finish(_ error: ClientError) {
    os_unfair_lock_lock(lock)
    let was = phase
    phase = .ended
    os_unfair_lock_unlock(lock)
    unsubscribe()
    switch was {
    case .asked(let subscriber):
      subscriber.receive(completion: .failure(error))
    case .held(let subscriber, let handle):
      subscriber.receive(completion: .failure(error))
      handle.cancel()
    case .ended: break
    }
  }

  private func send(_ value: S.Input) {
    os_unfair_lock_lock(lock)
    guard let current = subscriber else { return os_unfair_lock_unlock(lock) }
    switch flow {
    case .due(let demand) where demand > 0:
      flow = .due(demand - 1)
    case .due(let demand), .owed(_, let demand):
      flow = .owed(value, demand)
      return os_unfair_lock_unlock(lock)
    }
    os_unfair_lock_unlock(lock)
    deliver(value, to: current)
  }

  private func deliver(_ value: S.Input, to current: S) {
    let more = current.receive(value)
    guard more > 0 else { return }
    request(more)
  }

  /// docs/spec/mutations/optimistic.yaml, Native
  var answered: Bool { last != nil }

  /// docs/spec/mutations/optimistic.yaml, Plain
  func show(_ laid: Data) {
    guard let output = try? JSONDecoder().decode(S.Input.self, from: laid) else { return }
    send(output)
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  func restore() {
    if let last { send(last) }
  }

  func onError(_ error: ClientError) {
    finish(error)
  }

  func decoded(node: Node) -> () -> Void {
    decoded(.node(node)) { try node.decode(S.Input.self) }
  }

  /// docs/spec/mutations/optimistic.yaml, Plain
  private func decoded(_ raw: Optimism.Raw, _ decode: () throws -> S.Input) -> () -> Void {
    do {
      let output = try decode()
      guard let key else { return { self.send(output) } }
      return {
        MainActor.assumeIsolated {
          self.last = output
          self.optimism.arrived(key, raw) { self.send(output) }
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
