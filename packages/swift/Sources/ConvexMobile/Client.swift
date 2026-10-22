import Foundation

// The types convex-swift takes from its UniFFI module (`Sources/UniFFI/convexmobile.swift`),
// declared here with the same names and shapes, so code written against convex-swift compiles
// against this package unchanged.

/// The error a client call or subscription fails with.
public enum ClientError {
  /// A failure of the client itself, such as a subscription that could not start or a value that
  /// could not be decoded.
  case InternalError(msg: String)
  /// A `ConvexError` a function's handler threw, on the device or the deployment; `data` is the
  /// JSON text of its data.
  case ConvexError(data: String)
  /// Any other error a function's handler threw, with its message. A subscription reports a coded
  /// failure as this too, its message alone.
  case ServerError(msg: String)
  /// A failure that carries one of Convex Embedded's error codes, and the refusal it names when
  /// it names one. Not in convex-swift; branch on `code`, never on `msg`.
  case EmbeddedError(msg: String, code: String, refusal: String?)
}

extension ClientError: Equatable, Hashable {}

extension ClientError: Foundation.LocalizedError {
  public var errorDescription: String? {
    String(reflecting: self)
  }
}

/// The state of the WebSocket connection to the deployment.
public enum WebSocketState {
  /// The replication session's socket is open.
  case connected
  /// The socket is not open: connecting, waiting on the reconnect backoff, or offline.
  case connecting
}

extension WebSocketState: Equatable, Hashable {}

/// A source of ID tokens, asked whenever the client needs one (and again with `forceRefresh`).
public protocol AuthTokenProvider: AnyObject {
  /// The current ID token, or nil for none; a fresh one when `forceRefresh` is true.
  func fetchToken(forceRefresh: Bool) async throws -> String?
}

/// What ``MobileConvexClientProtocol/subscribe(name:args:subscriber:)`` delivers a query's results to.
public protocol QuerySubscriber: AnyObject {
  /// The query failed: `value` is the JSON text of a `ConvexError`'s data, nil for any other error.
  func onError(message: String, value: String?)

  /// The query's result, as Convex JSON text.
  func onUpdate(value: String)
}

/// The shape of ``SubscriptionHandle``.
public protocol SubscriptionHandleProtocol: AnyObject {
  /// Ends the subscription.
  func cancel()
}

/// A subscription's handle: `cancel` ends it, after which its subscriber hears nothing more.
open class SubscriptionHandle: SubscriptionHandleProtocol {
  private let canceled: () -> Void

  init(canceled: @escaping () -> Void) {
    self.canceled = canceled
  }

  /// Ends the subscription; its query is no longer held for it.
  open func cancel() {
    canceled()
  }
}

/// What ``MobileConvexClient`` reports the replication socket's state to.
public protocol WebSocketStateSubscriber: AnyObject {
  /// The socket's state changed; called only on a change.
  func onStateChange(state: WebSocketState)
}

/// The client ``ConvexClient`` marshals its calls to: JSON text in, JSON text out.
///
/// Each `args` value is the Convex JSON text of one argument.
public protocol MobileConvexClientProtocol: AnyObject {
  /// Runs the action `name` and answers its result's Convex JSON text.
  func action(name: String, args: [String: String]) async throws -> String

  /// Runs the mutation `name` and answers its result's Convex JSON text.
  func mutation(name: String, args: [String: String]) async throws -> String

  /// Runs the query `name` once and answers its result's Convex JSON text.
  func query(name: String, args: [String: String]) async throws -> String

  /// Authenticates later calls with `token`, or as no one when it is nil.
  func setAuth(token: String?) async throws

  /// Authenticates later calls with the tokens `provider` fetches, or as no one when it is nil.
  func setAuthCallback(provider: AuthTokenProvider?) async throws

  /// Delivers the query `name`'s results to `subscriber` until the handle is cancelled.
  func subscribe(name: String, args: [String: String], subscriber: QuerySubscriber) async throws
    -> SubscriptionHandle

  /// Returns once every write committed before it is durable on the device.
  func flush() async throws

  /// Closes the client's store and ends its replication.
  func close() async throws
}

extension MobileConvexClientProtocol {
  /// Does nothing: a client with no store of its own has nothing to make durable.
  public func flush() async throws {}

  /// Does nothing: a client with no store of its own has nothing to close.
  public func close() async throws {}
}
