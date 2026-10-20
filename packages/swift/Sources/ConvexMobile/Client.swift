import Foundation

// The types convex-swift takes from its UniFFI module (`Sources/UniFFI/convexmobile.swift`),
// declared here with the same names and shapes, so code written against convex-swift compiles
// against this package unchanged.

/// The error a client call or subscription fails with.
public enum ClientError {
  case InternalError(msg: String)
  case ConvexError(data: String)
  case ServerError(msg: String)
  /// A failure that carries one of Convex Embedded's error codes, and the refusal it names when
  /// it names one.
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
  case connected
  case connecting
}

extension WebSocketState: Equatable, Hashable {}

/// A source of ID tokens, asked whenever the client needs one (and again with `forceRefresh`).
public protocol AuthTokenProvider: AnyObject {
  func fetchToken(forceRefresh: Bool) async throws -> String?
}

public protocol QuerySubscriber: AnyObject {
  func onError(message: String, value: String?)

  func onUpdate(value: String)
}

public protocol SubscriptionHandleProtocol: AnyObject {
  func cancel()
}

/// A subscription's handle: `cancel` ends it, after which its subscriber hears nothing more.
open class SubscriptionHandle: SubscriptionHandleProtocol {
  private let canceled: () -> Void

  init(canceled: @escaping () -> Void) {
    self.canceled = canceled
  }

  open func cancel() {
    canceled()
  }
}

public protocol WebSocketStateSubscriber: AnyObject {
  func onStateChange(state: WebSocketState)
}

/// The client ``ConvexClient`` marshals its calls to: JSON text in, JSON text out.
public protocol MobileConvexClientProtocol: AnyObject {
  func action(name: String, args: [String: String]) async throws -> String

  func mutation(name: String, args: [String: String]) async throws -> String

  func query(name: String, args: [String: String]) async throws -> String

  func setAuth(token: String?) async throws

  func setAuthCallback(provider: AuthTokenProvider?) async throws

  func subscribe(name: String, args: [String: String], subscriber: QuerySubscriber) async throws
    -> SubscriptionHandle

  func flush() async throws

  func close() async throws
}

extension MobileConvexClientProtocol {
  public func flush() async throws {}

  public func close() async throws {}
}
