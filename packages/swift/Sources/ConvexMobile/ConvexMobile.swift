// The Swift Programming Language
// https://docs.swift.org/swift-book

import Combine
import Foundation
import os

/// A client API for interacting with a Convex backend.
///
/// convex-swift's `ConvexClient` calls, over this device's store, plus `flush()`, `close()` and
/// ``watchConnectionState()``, the
/// `store` parameter of `init(deploymentUrl:store:)` (and of ``MobileConvexClient``), ``EmbeddedStore``,
/// and ``ClientError/EmbeddedError(msg:code:refusal:)`` for a coded failure.
///
/// A replicated query or mutation and a device-only function run on the device, online or offline,
/// and every other function runs on the deployment over the one replication socket. The store
/// opens, and replication starts, on the first call.
///
/// Consumers of this client should use Swift's ``Decodable``  protocol for handling data received from the
/// Convex backend.
///
/// ```swift
/// let client = ConvexClient(deploymentUrl: "https://<deployment>.convex.cloud")
///
/// let documents = client.subscribe(to: "documents:list", with: ["paginationOpts": opts], yielding: Page.self)
/// try await client.mutation("meta:updateLikes", with: ["id": id, "delta": 1.0])
/// ```
public class ConvexClient {
  let ffiClient: MobileConvexClient
  fileprivate let webSocketStateAdapter = WebSocketStateAdapter()

  /// Creates a new instance of ``ConvexClient``.
  ///
  /// - Parameters:
  ///   - deploymentUrl: The Convex backend URL to connect to; find it in the [dashboard](https://dashboard.convex.dev) Settings for your project.
  ///     An empty URL is a device with no deployment: only its device-only functions run, and every
  ///     other call fails `EMBEDDED_OFFLINE`.
  ///   - store: Where this device keeps its store, and the application whose functions it runs
  public init(deploymentUrl: String, store: EmbeddedStore = .default, exporter: (any SpanExporter)? = nil) {
    self.ffiClient = MobileConvexClient(
      deploymentUrl: deploymentUrl, clientId: "swift-\(convexMobileVersion)", webSocketStateSubscriber: webSocketStateAdapter,
      store: store, exporter: exporter)
  }

  init(ffiClient: MobileConvexClient) {
    self.ffiClient = ffiClient
  }

  /// Subscribes to the query with the given `name` and converts data from the subscription into an
  /// ``AnyPublisher<T, ClientError>``.
  ///
  /// The upstream Convex subscription will be canceled if whatever is subscribed to returned publisher
  /// stops listening.
  ///
  /// Online, the first value is the deployment's copy of what the query reads, and nothing is
  /// published until it lands on the device; offline, values come from the device's store. A
  /// handler's `ConvexError` fails the publisher with ``ClientError/ConvexError(data:)``, a coded failure
  /// with ``ClientError/EmbeddedError(msg:code:refusal:)``, and any other failure with
  /// ``ClientError/ServerError(msg:)``; a value that is not a `T` is ``ClientError/InternalError(msg:)``.
  ///
  /// Values and failures are published on the main thread, every subscription's value of one
  /// change in one block, as Convex's client lands one transition in every query: work the main
  /// queue runs after a value (a `DispatchQueue.main.async` from its sink) sees every
  /// subscription's value of it, and a sink needs no `receive(on:)` of its own.
  ///
  /// - Parameters:
  ///   - name: A value in "module:query_name"  format that will be used when calling the backend
  ///   - args: An optional ``Dictionary`` of arguments to be sent to the backend query function
  ///   - output: The type of data that will be returned in the Publisher, as a convenience to callers
  ///             where the type can't be easily inferred.
  public func subscribe<T: Decodable>(
    to name: String, with args: [String: ConvexEncodable?]? = nil, yielding output: T.Type? = nil
  ) -> AnyPublisher<T, ClientError> {
    Updates<T>(client: ffiClient, name: name, args: args).eraseToAnyPublisher()
  }

  /// Executes the mutation with the given `name` and `args` and returns the result.
  ///
  /// For mutations that don't return a value, prefer calling the version of this method that doesn't return a value.
  ///
  /// A replicated or device-only mutation returns once its rows are committed to the store's file,
  /// online or offline (it survives a power cut once a later ``flush()`` or ``close()`` returns); the
  /// deployment runs a replicated one again when it syncs. A plain Convex mutation waits in memory
  /// for the deployment's answer and is not kept across a restart.
  ///
  /// - Throws: ``ClientError/ConvexError(data:)`` for a handler's `ConvexError`,
  ///   ``ClientError/EmbeddedError(msg:code:refusal:)`` for a coded failure (such as
  ///   `EMBEDDED_INADMISSIBLE` with refusal `limitExceeded`, `EMBEDDED_UNHELD`,
  ///   `EMBEDDED_OFFLINE` or `EMBEDDED_CLOSED`), ``ClientError/ServerError(msg:)`` for any other
  ///   error a handler threw, and a `DecodingError` when the result is not a `T`.
  ///
  /// - Parameters:
  ///   - name: A value in "module:mutation_name"  format that will be used when calling the backend
  ///   - args: An optional ``Dictionary`` of arguments to be sent to the backend mutation function
  public func mutation<T: Decodable>(_ name: String, with args: [String: ConvexEncodable?]? = nil)
    async throws -> T
  {
    try await callForResult(name: name, args: args, remoteCall: { try await self.ffiClient.run(.mutation, $0, $1) })
  }

  /// Executes the mutation with the given `name` and `args` without returning a result.
  ///
  /// For mutations that return a value, prefer calling the version of this method that returns a ``Decodable`` value.
  ///
  /// Returns and throws as the returning `mutation(_:with:)` does.
  ///
  /// - Parameters:
  ///   - name: A value in "module:mutation_name"  format that will be used when calling the backend
  ///   - args: An optional ``Dictionary`` of arguments to be sent to the backend mutation function
  public func mutation(_ name: String, with args: [String: ConvexEncodable?]? = nil)
    async throws
  {
    let _: String? = try await mutation(name, with: args)
  }

  /// Executes the action with the given `name` and `args` and returns the result.
  ///
  /// For actions that don't return a value, prefer calling the version of this method that doesn't return a value.
  ///
  /// A device-only action runs on the device, online or offline. A Convex action runs on the
  /// deployment once and is never queued: it fails ``ClientError/EmbeddedError(msg:code:refusal:)``
  /// with code `EMBEDDED_OFFLINE` when the deployment cannot be reached. Other failures are thrown
  /// as the returning `mutation(_:with:)` throws them.
  ///
  /// - Parameters:
  ///   - name: A value in "module:mutation_name"  format that will be used when calling the backend
  ///   - args: An optional ``Dictionary`` of arguments to be sent to the backend mutation function
  public func action<T: Decodable>(_ name: String, with args: [String: ConvexEncodable?]? = nil)
    async throws -> T
  {
    return try await callForResult(name: name, args: args, remoteCall: { try await self.ffiClient.run(.action, $0, $1) })
  }

  /// Executes the action with the given `name` and `args` without returning a result.
  ///
  /// For actions that return a value, prefer calling the version of this method that returns a ``Decodable`` value.
  ///
  /// Runs and throws as the returning `action(_:with:)` does.
  ///
  /// - Parameters:
  ///   - name: A value in "module:mutation_name"  format that will be used when calling the backend
  ///   - args: An optional ``Dictionary`` of arguments to be sent to the backend mutation function
  public func action(_ name: String, with args: [String: ConvexEncodable?]? = nil)
    async throws
  {
    let _: String? = try await action(name, with: args)
  }

  /// Common handler for `action` and `mutation` calls.
  ///
  /// To the client code, both work in a very similar fashion where remote code is invoked and a result is returned. This handler takes care of
  /// encoding the arguments and decoding the result, whether the call is an `action` or `mutation`.
  func callForResult<T: Decodable>(
    name: String, args: [String: ConvexEncodable?]? = nil, remoteCall: RemoteCall
  )
    async throws -> T
  {
    let result = try await remoteCall(
      name,
      args?.mapValues({ v in
        try v?.convexEncode() ?? "null"
      }) ?? [:])
    return try result.decode(T.self)
  }

  typealias RemoteCall = (String, [String: String]) async throws -> Node

  /// Returns once every write committed before the call is durable on the device, surviving a
  /// power cut.
  ///
  /// Not in convex-swift. Opens the store if no call has yet.
  public func flush() async throws {
    try await ffiClient.flush()
  }

  /// Drops the signed-in user's stored rows, as a sign-out flow does before ``logout()``: call it
  /// once ``watchConnectionState()`` shows no mutation in flight to leave nothing of the user on the
  /// device. Writes not yet sent stay in the outbox and sync when the deployment is reachable;
  /// nothing is lost. Other users' rows are untouched, and watches reread the emptied partition. The
  /// TypeScript client's `reset()`, which erases the whole store and its outbox, has no counterpart
  /// here.
  ///
  /// Not in convex-swift. Opens the store if no call has yet.
  public func clear() async throws {
    try await ffiClient.clear()
  }

  /// Closes the device's store once every write is durable, and ends its replication.
  ///
  /// Not in convex-swift. The store settles every call in flight as it closes (a hosted call a
  /// socket already took fails `EMBEDDED_HOSTED_INDETERMINATE`), and every subscription stops
  /// publishing, without completing. A call made after `close` fails `EMBEDDED_CLOSED`.
  ///
  /// - Throws: ``ClientError/EmbeddedError(msg:code:refusal:)`` when the store's last sync failed;
  ///   the store is closed all the same.
  public func close() async throws {
    try await ffiClient.close()
  }

  /// Publishes the state of the replication session's WebSocket each time it changes.
  ///
  /// Nothing is published until the store opens on the client's first call, and a new subscriber
  /// hears only the changes after it subscribes. A client with no deployment never connects.
  public func watchWebSocketState() -> AnyPublisher<WebSocketState, Never> {
    return webSocketStateAdapter.newPublisher()
  }

  /// Publishes Convex's ``ConnectionState`` of this client: the current one first, then each one
  /// whose facts moved.
  ///
  /// Unlike ``watchWebSocketState()``, it replays the current value to each new subscriber, as a
  /// Kotlin `StateFlow` does. Not in convex-swift; convex-js's `connectionState()` and
  /// `subscribeToConnectionState()`. The socket facts follow every client's
  /// ``WebSocketStateSubscriber/onStateChange(state:)``; the in-flight facts and the oldest
  /// request's time come from the store's own client alone. Every
  /// write the device committed and the deployment has not yet settled counts in
  /// ``ConnectionState/inflightMutations`` from its commit, so a client is synced only while its
  /// socket is open and nothing is in flight. The state holds nothing connected and nothing in
  /// flight until the store opens on the client's first call.
  public func watchConnectionState() -> AnyPublisher<ConnectionState, Never> {
    return webSocketStateAdapter.connection.eraseToAnyPublisher()
  }

  /// Publishes the deployment's ``ProtocolState``, the current value first.
  public func watchProtocol() -> AnyPublisher<ProtocolState, Never> {
    return webSocketStateAdapter.protocolState.eraseToAnyPublisher()
  }

  /// Publishes the failure replication ended by, nil while none holds, the current value first.
  ///
  /// The failure is a ``ClientError/EmbeddedError(msg:code:refusal:)`` whose `code` is
  /// ``EmbeddedErrorCode/invariant`` for a fault of the driver's own and
  /// ``EmbeddedErrorCode/replication`` for an answer of the deployment's the device cannot take.
  /// It holds until the network comes back up or replication starts again, never on a clock
  /// (`docs/spec/sync/status.yaml, Failed`); ``watchConnectionState()`` keeps Convex's shape, and
  /// queries still answer from the store meanwhile.
  public func watchFailure() -> AnyPublisher<ClientError?, Never> {
    return webSocketStateAdapter.failure.eraseToAnyPublisher()
  }

  /// Publishes the rooms this device is seated in and how far each member's edits have reached
  /// it, each time the report moves. Not in convex-swift; convex-js's `client.peers()` and
  /// `subscribeToPeers()`. The device reports its rooms only while a subscriber observes them, so
  /// nothing is published before the first report, and a client whose calls reach no store of
  /// this device publishes nothing.
  public func watchPeers() -> AnyPublisher<[PeerRoom], Never> {
    return ffiClient.peers()
  }
}

/// Authentication states that can be experienced when using an ``AuthProvider`` with
/// ``ConvexClientWithAuth``.
public enum AuthState<T> {
  /// Represents an authenticated user.
  ///
  /// Contains authentication data from the associated ``AuthProvider``.
  case authenticated(T)
  case unauthenticated
  case loading
}

/// An authentication provider, used with ``ConvexClientWithAuth``.
///
/// The generic type `T` is the data returned by the provider upon a successful authentication attempt.
public protocol AuthProvider<T> {
  associatedtype T

  /// Trigger a login flow, which might launch a new UI/screen.
  ///
  /// - Parameter onIdToken: A callback to invoke with a fresh JWT ID token. The auth provider should store
  ///   this callback and invoke it whenever a new token is available (e.g., on token refresh).
  ///   Call with `nil` if the session becomes invalid (e.g., token refresh fails).
  func login(onIdToken: @Sendable @escaping (String?) -> Void) async throws -> T

  /// Trigger a logout flow, which might launch a new UI/screen.
  func logout() async throws

  /// Trigger a cached, UI-less re-authentication using stored credentials from a previous ``login()``.
  ///
  /// For OAuth providers, this is a good place to check token validity and perform a refresh if necessary
  /// before returning the auth data as``T``.
  ///
  /// - Parameter onIdToken: A callback to invoke with a fresh JWT ID token. The auth provider should store
  ///   this callback and invoke it whenever a new token is available (e.g., on token refresh).
  ///   Call with `nil` if the session becomes invalid (e.g., token refresh fails).
  func loginFromCache(onIdToken: @Sendable @escaping (String?) -> Void)
    async throws -> T

  /// Extracts a [JWT ID token](https://openid.net/specs/openid-connect-core-1_0.html#IDToken)
  /// from the `authResult`.
  func extractIdToken(from authResult: T) -> String
}

/// A bridge that adapts the push-based `onIdToken` model to the pull-based `AuthTokenProvider`
/// callback model: the token last pushed, or a fresh one when the core forces a refresh. The core
/// holds the token it last read and decides when to read another, so the bridge keeps none; a
/// pushed token installs a new bridge. Immutable, so `@unchecked Sendable` holds.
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

/// Owns the auth state of a ``ConvexClientWithAuth``: the active ``AuthTokenProviderBridge``, the
/// provider registered with the Rust client, and the published ``AuthState``.
///
/// Login, logout and token pushes from the ``AuthProvider`` can all happen concurrently. Operations are
/// queued synchronously, in call order, and a single loop runs them one at a time (including the FFI
/// call), so the current bridge, the provider registered with the Rust client and the published
/// ``AuthState`` can't get out of sync.
///
/// `ffiClient` is passed to each operation rather than stored because ``ConvexClientWithAuth`` must
/// create its session before `super.init` has created the client.
///
/// `@unchecked Sendable` because Combine's `CurrentValueSubject` and `AnyPublisher` aren't annotated as
/// `Sendable`, though `send` and subscribing are thread-safe; the remaining stored property is `Sendable`.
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

  /// Publishes the current ``AuthState``.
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

  func loginFailed(_ login: Login, on ffiClient: MobileConvexClientProtocol) async {
    try? await perform { now in
      guard case .asked(let asked, let previous) = now, asked === login else { return (now, .success(())) }
      if case .signedIn = previous {
        do {
          try await ffiClient.setAuthCallback(provider: nil)
        } catch {
          dump(error)
        }
      }
      return (.settled(.signedOut), .success(()))
    }
  }

  /// Makes `bridge` the active auth provider and publishes ``AuthState/authenticated(_:)`` with
  /// `authData` once the Rust client has it.
  func install(
    _ bridge: AuthTokenProviderBridge, authData: T, for login: Login, on ffiClient: MobileConvexClientProtocol
  ) async throws {
    try await perform { now in
      guard case .asked(let asked, let previous) = now, asked === login else { return (now, .failure(CancellationError())) }
      do {
        try await ffiClient.setAuthCallback(provider: bridge)
        return (.settled(.signedIn(login, bridge, authData)), .success(()))
      } catch {
        return (.settled(previous), .failure(error))
      }
    }
  }

  /// Clears the active auth provider, logging out the Rust client, and publishes
  /// ``AuthState/unauthenticated``.
  func clear(on ffiClient: MobileConvexClientProtocol) async throws {
    try await perform { now in
      do {
        try await ffiClient.setAuthCallback(provider: nil)
        return (.settled(.signedOut), .success(()))
      } catch {
        return (now, .failure(error))
      }
    }
  }

  /// Queues a token pushed by the ``AuthProvider`` and returns without waiting for it to be applied.
  func pushToken(_ token: String?, on ffiClient: MobileConvexClientProtocol) {
    operations.yield { now in
      do {
        if let token {
          guard case .settled(.signedIn(let login, let current, let data)) = now else { return (now, {}) }
          let next = AuthTokenProviderBridge(token: token, getValidToken: current.getValidToken)
          try await ffiClient.setAuthCallback(provider: next)
          return (.settled(.signedIn(login, next, data)), {})
        }
        try await ffiClient.setAuthCallback(provider: nil)
      } catch {
        dump(error)
      }
      return (.settled(.signedOut), {})
    }
  }

  /// Queues `body` and waits for the state it answers to be published.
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

/// Like ``ConvexClient``, but supports integration with an authentication provider via ``AuthProvider``.
///
/// The generic parameter `T` matches the type of data returned by the ``AuthProvider`` upon successful
/// authentication.
public class ConvexClientWithAuth<T>: ConvexClient {
  private let authProvider: any AuthProvider<T>
  private let authSession = AuthSession<T>()

  /// A publisher that updates with the current ``AuthState`` of this client instance.
  public let authState: AnyPublisher<AuthState<T>, Never>

  /// Creates a new instance of ``ConvexClientWithAuth``.
  ///
  /// - Parameters:
  ///   - deploymentUrl: The Convex backend URL to connect to; find it in the [dashboard](https://dashboard.convex.dev) Settings for your project
  ///   - authProvider: An instance that will handle the actual authentication duties.
  ///     The device keeps each user's rows and writes apart: a call runs as the identity set before it.
  ///   - store: Where this device keeps its store, and the application whose functions it runs
  public init(
    deploymentUrl: String, authProvider: any AuthProvider<T>, store: EmbeddedStore = .default,
    exporter: (any SpanExporter)? = nil
  ) {
    self.authProvider = authProvider
    self.authState = authSession.authState
    super.init(deploymentUrl: deploymentUrl, store: store, exporter: exporter)
  }

  init(ffiClient: MobileConvexClient, authProvider: any AuthProvider<T>) {
    self.authProvider = authProvider
    self.authState = authSession.authState
    super.init(ffiClient: ffiClient)
  }

  /// Triggers a UI driven login flow and updates the ``authState``.
  ///
  /// The ``authState`` is set to ``AuthState.loading`` once any pending auth changes have been applied
  /// and will change to either ``AuthState.authenticated`` or ``AuthState.unauthenticated``
  /// depending on the result.
  public func login() async -> Result<T, Error> {
    await login(strategy: authProvider.login)
  }

  /// Triggers a cached, UI-less re-authentication flow using previously stored credentials and updates the
  /// ``authState``.
  ///
  /// If no credentials were previously stored, or if there is an error reusing stored credentials, the resulting
  /// ``authState`` willl be ``AuthState.unauthenticated``. If supported by the ``AuthProvider``,
  /// a call to ``login()`` should store another set of credentials upon successful authentication.
  ///
  /// The ``authState`` is set to ``AuthState.loading`` once any pending auth changes have been applied
  /// and will change to either ``AuthState.authenticated`` or ``AuthState.unauthenticated``
  /// depending on the result.
  public func loginFromCache() async -> Result<T, Error> {
    await login(strategy: authProvider.loginFromCache)
  }

  /// Triggers a logout flow and updates the ``authState``.
  ///
  /// The ``authState`` will change to ``AuthState.unauthenticated`` if logout is successful.
  public func logout() async {
    do {
      try await authProvider.logout()
      try await authSession.clear(on: ffiClient)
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
      await authSession.loginFailed(login, on: ffiClient)
      return Result.failure(error)
    }
    let token = authProvider.extractIdToken(from: authData)
    let bridge = AuthTokenProviderBridge(
      token: token,
      getValidToken: {
        [authProvider, idTokenHandler] in
        let refreshData = try await authProvider.loginFromCache(
          onIdToken: idTokenHandler
        )
        return authProvider.extractIdToken(from: refreshData)
      }
    )
    do {
      try await authSession.install(bridge, authData: authData, for: login, on: ffiClient)
      return Result.success(authData)
    } catch {
      dump(error)
      return Result.failure(error)
    }
  }

  /// Creates a sendable handler for token updates from the auth provider.
  ///
  /// This handler is passed to the auth provider during login and should be called
  /// whenever a fresh token is available or when the session becomes invalid.
  private func onIdTokenHandler() -> @Sendable (String?) -> Void {
    // `authSession` is captured weakly: the bridge holds this handler (via `getValidToken`) and is in
    // turn held by the session's operation loop, so a strong capture would keep the session, its loop
    // and the bridge alive forever.
    { [ffiClient, weak authSession] token in
      authSession?.pushToken(token, on: ffiClient)
    }
  }

  private typealias LoginStrategy = (@Sendable @escaping (String?) -> Void) async throws -> T
}

private struct Updates<T: Decodable>: Publisher {
  typealias Output = T
  typealias Failure = ClientError

  let client: MobileConvexClientProtocol
  let name: String
  let args: [String: ConvexEncodable?]?

  func receive<S: Subscriber>(subscriber: S) where S.Input == T, S.Failure == ClientError {
    let subscription = Subscribed(subscriber)
    subscriber.receive(subscription: subscription)
    let (client, name, args) = (client, name, args)
    Task {
      do {
        subscription.hold(
          try await client.subscribe(
            name: name, args: args?.mapValues({ v in try v?.convexEncode() ?? "null" }) ?? [:],
            subscriber: subscription))
      } catch {
        let failure = error as? ClientError ?? ClientError.InternalError(msg: error.localizedDescription)
        DispatchQueue.main.async { subscription.finish(failure) }
      }
    }
  }
}

private final class Subscribed<S: Subscriber>: Subscription, TypedSubscriber, @unchecked Sendable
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

  init(_ subscriber: S) {
    self.phase = .asked(subscriber)
    lock.initialize(to: os_unfair_lock())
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

  func onError(message: String, value: String?) {
    finish(value.map { ClientError.ConvexError(data: $0) } ?? ClientError.ServerError(msg: message))
  }

  func onError(_ error: ClientError) {
    finish(error)
  }

  func onUpdate(value: String) {
    decoded { try JSONDecoder().decode(S.Input.self, from: Data(value.utf8)) }()
  }

  func decoded(node: Node) -> () -> Void {
    decoded { try node.decode(S.Input.self) }
  }

  private func decoded(_ decode: () throws -> S.Input) -> () -> Void {
    do {
      let output = try decode()
      return { self.send(output) }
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
  let failure = CurrentValueSubject<ClientError?, Never>(nil)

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

  func onFailureChange(failure: ClientError?) {
    self.failure.send(failure)
  }
  
  func newPublisher() -> AnyPublisher<WebSocketState, Never> {
    return subject.eraseToAnyPublisher()
  }
}
