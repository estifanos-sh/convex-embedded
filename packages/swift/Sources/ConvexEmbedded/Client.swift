// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-swift/blob/main/Sources/UniFFI/convexmobile.swift:
// the types the SDK's generated UniFFI bindings declare are written as Swift declarations over the
// device's client. See NOTICE.

import Foundation

// docs/spec/runtime/swift.yaml, Shape

/// docs/spec/runtime/swift.yaml, Thrown
public enum ClientError {
  /// docs/spec/runtime/swift.yaml, Thrown
  case InternalError(msg: String)
  /// docs/spec/runtime/swift.yaml, Thrown
  case ConvexError(data: String)
  /// docs/spec/runtime/swift.yaml, Thrown
  case ServerError(msg: String)
}

/// docs/spec/errors/codes.yaml, Typed; docs/spec/runtime/swift.yaml, Thrown
extension EmbeddedErrorCode {
  /// docs/spec/runtime/swift.yaml, Shape, Thrown
  public init?(data: String) {
    guard
      let object = try? JSONSerialization.jsonObject(with: Data(data.utf8)) as? [String: Any],
      let code = object["code"] as? String
    else { return nil }
    self.init(rawValue: code)
  }
}

extension ClientError: Equatable, Hashable {}

extension ClientError: Foundation.LocalizedError {
  public var errorDescription: String? {
    String(reflecting: self)
  }
}

/// docs/spec/runtime/swift.yaml, Connection
public enum WebSocketState {
  /// docs/spec/runtime/swift.yaml, Connection
  case connected
  /// docs/spec/runtime/swift.yaml, Connection
  // ast-grep-ignore: no-ing-name-swift -- docs/spec/runtime/swift.yaml, Shape
  case connecting
}

extension WebSocketState: Equatable, Hashable {}

/// docs/spec/sync/status.yaml, Hosts; docs/spec/runtime/swift.yaml, Connection
public struct ConnectionState: Equatable, Hashable, Sendable {
  /// docs/spec/runtime/swift.yaml, Connection
  public let hasInflightRequests: Bool
  /// docs/spec/runtime/swift.yaml, Connection
  public let isWebSocketConnected: Bool
  /// docs/spec/runtime/swift.yaml, Connection
  public let timeOfOldestInflightRequest: Date?
  /// docs/spec/runtime/swift.yaml, Connection
  public let hasEverConnected: Bool
  /// docs/spec/runtime/swift.yaml, Connection
  public let connectionCount: Int
  /// docs/spec/runtime/swift.yaml, Connection
  public let connectionRetries: Int
  /// docs/spec/patterns.yaml, Readable; docs/spec/runtime/swift.yaml, Connection
  public let inflightMutations: Int
  /// docs/spec/runtime/swift.yaml, Connection
  public let inflightActions: Int
}

/// docs/spec/sync/status.yaml, Protocol; docs/spec/sync/upgrade.yaml, Behind
public enum ProtocolState: Equatable, Hashable, Sendable {
  case current
  case update
  case deploy
  case rebuild
}

/// docs/spec/sync/status.yaml, Paused
public enum Paused: Equatable, Hashable, Sendable {
  case token
  case identity
}

/// docs/spec/runtime/client.yaml, Persisted; docs/spec/patterns.yaml, Readable;
/// docs/spec/sync/status.yaml, Hosts
public enum LocalState: Equatable, Hashable, Sendable {
  case idle
  case unopened
  case ready(persisted: Bool)
  case failed(ClientError)
  case closed
}

/// docs/spec/runtime/swift.yaml, Authed
public protocol AuthTokenProvider: AnyObject {
  /// docs/spec/runtime/swift.yaml, Authed
  func fetchToken(forceRefresh: Bool) async throws -> String?
}

public protocol SubscriptionHandleProtocol: AnyObject {
  func cancel()
}

/// docs/spec/runtime/swift.yaml, Published
open class SubscriptionHandle: SubscriptionHandleProtocol {
  private let canceled: () -> Void

  init(canceled: @escaping () -> Void) {
    self.canceled = canceled
  }

  /// docs/spec/runtime/swift.yaml, Published
  open func cancel() {
    canceled()
  }
}

/// docs/spec/runtime/swift.yaml, Connection
public protocol WebSocketStateSubscriber: AnyObject {
  /// docs/spec/runtime/swift.yaml, Connection
  func onStateChange(state: WebSocketState)
}

/// docs/spec/runtime/swift.yaml, Connection
protocol ConnectionStateSubscriber: WebSocketStateSubscriber {
  func onConnectionStateChange(state: ConnectionState)
  func onProtocolChange(state: ProtocolState)
  func onPausedChange(_ paused: Paused?)
  func onFailureChange(failure: ClientError?)
  func onLocalChange(state: LocalState)
}
